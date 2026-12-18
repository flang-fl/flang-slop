//! Staged semantic analysis.
//!
//! One evaluator type-checks expressions, runs compile-time code, specializes
//! functions on compile-time arguments, and lowers runtime code straight into
//! the DiamondFire IR. Every value is either compile-time-known or a runtime
//! operand (a DF code item or condition); struct values may mix both, so
//! zero-sized and compile-time fields disappear from the generated code.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use indexmap::IndexMap;
use num_bigint::BigInt;

use crate::ast::*;
use crate::df::dump::{check_args, dump};
use crate::df::ir::{Action, Item as DfItem, Line, LineKind, Op, Scope as DfScope};
use crate::parser::parse_file;
use crate::source::{Diag, SourceMap, Span};
use crate::types::*;

mod collections;
mod places;
mod tables;
mod traits;

pub const DF_STDLIB: &str = include_str!("../std/df.fl");

pub enum Ctrl {
    Err(Diag),
    Break(Option<Val>),
    Continue,
    Return(Val),
}

impl From<Diag> for Ctrl {
    fn from(d: Diag) -> Self {
        Ctrl::Err(d)
    }
}

type R<T> = Result<T, Ctrl>;

fn err<T>(span: Span, msg: impl Into<String>) -> R<T> {
    Err(Ctrl::Err(Diag::error(span, msg)))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RetKind {
    Comp,
    EventRoot,
    Function,
    Inline,
}

/// Per-line (or per-compile-time-call) evaluation state.
struct Cx {
    comp: bool,
    ops: Vec<Vec<Op>>,
    names: HashSet<String>,
    temp: usize,
    loop_depth: usize,
    rt_depth: usize,
    ret: RetKind,
    ret_slots: Vec<DfItem>,
    ret_ty: Ty,
    inline_depth: usize,
}

impl Cx {
    fn comp() -> Cx {
        Cx {
            comp: true,
            ops: vec![Vec::new()],
            names: HashSet::new(),
            temp: 0,
            loop_depth: 0,
            rt_depth: 0,
            ret: RetKind::Comp,
            ret_slots: Vec::new(),
            ret_ty: Ty::Unit,
            inline_depth: 0,
        }
    }
    fn rt(ret: RetKind) -> Cx {
        Cx { comp: false, ret, ..Cx::comp() }
    }
    fn mark(&self) -> CxMark {
        CxMark {
            ops: self.ops.len(),
            loop_depth: self.loop_depth,
            rt_depth: self.rt_depth,
            ret: self.ret,
            ret_ty: self.ret_ty,
            inline_depth: self.inline_depth,
        }
    }
    /// Drop blocks opened by a failed statement and restore its context.
    fn reset(&mut self, m: CxMark) {
        self.ops.truncate(m.ops.max(1));
        while self.ops.len() < m.ops {
            self.ops.push(Vec::new());
        }
        self.loop_depth = m.loop_depth;
        self.rt_depth = m.rt_depth;
        self.ret = m.ret;
        self.ret_ty = m.ret_ty;
        self.inline_depth = m.inline_depth;
    }
    fn emit(&mut self, op: Op) {
        self.ops.last_mut().unwrap().push(op);
    }
    fn action(&mut self, action: Action) {
        self.emit(Op::Action(action));
    }
    fn temp(&mut self) -> String {
        self.temp += 1;
        format!("~{}", self.temp)
    }
    fn fresh(&mut self, base: &str) -> String {
        let mut name = base.to_owned();
        let mut n = 1;
        while !self.names.insert(name.clone()) {
            n += 1;
            name = format!("{base}{n}");
        }
        name
    }
    fn push(&mut self) {
        self.ops.push(Vec::new());
    }
    fn pop(&mut self) -> Vec<Op> {
        self.ops.pop().unwrap()
    }
}

pub struct ConstTable {
    /// `Compiler::key` of the table value, to find it again.
    pub key: String,
    pub name: String,
    pub value_ty: Ty,
    /// Each entry's key text and value.
    pub entries: Vec<(String, Val)>,
    pub span: Span,
}

pub struct Handler {
    pub block: String,
    pub event: String,
    pub funcs: Vec<(Rc<FuncVal>, Ty)>,
}

#[derive(Clone)]
struct Spec {
    name: String,
    /// Runs as a DiamondFire process (`df.spawn`, Question 087).
    process: bool,
    func: Rc<FuncVal>,
    comp_args: Vec<Option<Val>>,
    param_tys: Vec<Ty>,
    ret_ty: Ty,
}

pub struct Compiler {
    pub sources: SourceMap,
    pub structs: Vec<StructInfo>,
    pub unions: Vec<UnionInfo>,
    pub traits: Vec<TraitInfo>,
    pub impls: Vec<ImplInfo>,
    pending_impls: VecDeque<PendingImpl>,
    /// The std's `Option` type function, marked `@lang("Option", ...)`.
    lang_option: Option<(usize, usize)>,
    /// The same function, to make `Option(T)` for `T.from` (Question 108).
    lang_option_fn: Option<Rc<FuncVal>>,
    /// The std's type functions that make the method namespaces of
    /// `DfList(T)` and `DfDict(K, V)` (Question 085).
    lang_list: Option<Rc<FuncVal>>,
    lang_dict: Option<Rc<FuncVal>>,
    /// Method namespaces of built-in runtime types such as `DfItem`, marked
    /// `@lang("DfItem", struct { ... })`, and whether the std's `@lang` items
    /// have been looked for yet.
    lang_methods: HashMap<Ty, u32>,
    lang_items_done: bool,
    pub lists: Vec<Ty>,
    pub dicts: Vec<(Ty, Ty)>,
    pub clists: Vec<Ty>,
    /// Enum tables (Question 110): key enum and value type.
    pub tables: Vec<(Ty, Ty)>,
    /// Compile-time tables looked up with a runtime key, stored once at Plot
    /// Startup in `~const/<table>/<key>` game variables (Question 111).
    pub const_tables: Vec<ConstTable>,
    files: HashMap<PathBuf, Ty>,
    prelude: Env,
    type_memo: HashMap<String, Val>,
    pub warnings: Vec<Diag>,
    pub handlers: IndexMap<(String, String), Handler>,
    specs: IndexMap<String, Spec>,
    spec_names: HashSet<String>,
    queue: VecDeque<String>,
    pub lines: Vec<Line>,
    in_progress: HashSet<(u32, String)>,
    build_context: Ty,
    /// In-memory file contents that replace the disk (editor buffers).
    pub overlays: HashMap<PathBuf, String>,
    /// Path to report for the bundled standard library.
    pub std_path: Option<PathBuf>,
    /// Name uses and the spans that declared them.
    pub refs: Vec<(Span, Span)>,
    /// Types of evaluated expressions, and other hover text.
    pub hovers: Vec<(Span, String)>,
    /// Set when analysis reached the completion sentinel.
    pub completion: Option<Vec<Completion>>,
    /// Keep going after an error in a statement of a user file, collecting
    /// it in `recovered` (editor analysis).
    pub recover: bool,
    pub recovered: Vec<Diag>,
    /// Types of `let` bindings written without a type, for inlay hints.
    pub let_types: Vec<(Span, String)>,
    std_file: Option<crate::source::FileId>,
    /// Set by `df.spawn` for the next `call`: start a process instead of calling.
    spawning: bool,
    /// Hidden types of `impl Trait` parameters (Question 113), and their
    /// keys: function, parameter and concrete type.
    pub opaques: Vec<OpaqueInfo>,
    opaque_ids: HashMap<String, u32>,
    /// Set for the next `call` when it is a trait member called through an
    /// `impl Trait` value: arguments of that hidden type are given to the
    /// witness as their concrete values, and, when the trait's signature
    /// returns `Self`, the result is hidden again.
    reveal: Option<Reveal>,
    /// Types made by a generic constructor (`df.Option(DfNum)`): the
    /// constructor and its arguments, to name specializations (Question 125).
    generic_types: HashMap<Ty, (Rc<FuncVal>, Vec<Val>)>,
}

#[derive(Clone, Copy)]
struct Reveal {
    opaque: Ty,
    concrete: Ty,
    hide_result: bool,
}

/// Message of the error a poisoned name produces; never shown.
pub(crate) const POISON: &str = "\u{0}poison";

fn poison() -> Val {
    Val::Builtin("poison", Box::new(Val::Unit))
}

fn is_poison(v: &Val) -> bool {
    matches!(v, Val::Builtin("poison", _))
}

/// The result of a runtime `match` being lowered.
struct RtMatch {
    slots: Option<(Val, Ty)>,
    unit: bool,
    valued: bool,
}

/// Saved evaluation state to roll back to after a recovered error.
struct CxMark {
    ops: usize,
    loop_depth: usize,
    rt_depth: usize,
    ret: RetKind,
    ret_ty: Ty,
    inline_depth: usize,
}

/// Identifier the language server inserts at the cursor to request completions.
pub const COMPLETION_SENTINEL: &str = "__flang_complete__";

/// Like [`COMPLETION_SENTINEL`], but `Type.<this>` completes the members of a
/// *value* of that type (fields and methods). Used when the editor only knows
/// a local's declared type.
pub const INSTANCE_COMPLETION_SENTINEL: &str = "__flang_complete_instance__";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    Field,
    /// A field still to set in a struct literal: inserted as `name = `.
    FieldInit,
    Method,
    Function,
    Type,
    Value,
    Variant,
    Module,
}

#[derive(Clone, Debug)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: String,
    pub def: Option<Span>,
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new()
    }
}

impl Compiler {
    pub fn new() -> Compiler {
        let prelude = Env::root();
        let mut c = Compiler {
            sources: SourceMap::default(),
            structs: Vec::new(),
            unions: Vec::new(),
            traits: Vec::new(),
            impls: Vec::new(),
            pending_impls: VecDeque::new(),
            lang_option: None,
            lang_option_fn: None,
            lang_list: None,
            lang_dict: None,
            lang_methods: HashMap::new(),
            lang_items_done: false,
            lists: Vec::new(),
            dicts: Vec::new(),
            clists: Vec::new(),
            tables: Vec::new(),
            const_tables: Vec::new(),
            files: HashMap::new(),
            prelude: prelude.clone(),
            type_memo: HashMap::new(),
            warnings: Vec::new(),
            handlers: IndexMap::new(),
            specs: IndexMap::new(),
            spec_names: HashSet::new(),
            queue: VecDeque::new(),
            lines: Vec::new(),
            in_progress: HashSet::new(),
            build_context: Ty::Unit,
            overlays: HashMap::new(),
            std_path: None,
            refs: Vec::new(),
            hovers: Vec::new(),
            completion: None,
            recover: false,
            recovered: Vec::new(),
            let_types: Vec::new(),
            std_file: None,
            spawning: false,
            opaques: Vec::new(),
            opaque_ids: HashMap::new(),
            reveal: None,
            generic_types: HashMap::new(),
        };
        c.unions.push(UnionInfo {
            name: "BuildContext".into(),
            named: true,
            option: false,
            file: None,
            variants: vec![("DiamondFire".into(), Some(Ty::DfTarget)), ("Native".into(), Some(Ty::NativeTarget))],
            codes: None,
        });
        c.build_context = Ty::Union(0);
        let types = [
            ("i32", Ty::I32),
            ("f64", Ty::F64),
            ("bool", Ty::Bool),
            ("str", Ty::Str),
            ("type", Ty::Type),
            ("DfNum", Ty::DfNum),
            ("DfString", Ty::DfString),
            ("DfStyled", Ty::DfStyled),
            ("DfLocation", Ty::DfLocation),
            ("DfVector", Ty::DfVector),
            ("DfSound", Ty::DfSound),
            ("DfParticle", Ty::DfParticle),
            ("DfPotion", Ty::DfPotion),
            ("DfItem", Ty::DfItem),
            ("BuildContext", Ty::Union(0)),
            ("DfTarget", Ty::DfTarget),
        ];
        for (name, ty) in types {
            prelude.define(name, Binding::Val(Val::Type(ty)));
        }
        prelude.define("DfList", Binding::Val(Val::Builtin("DfList", Box::new(Val::Unit))));
        prelude.define("DfDict", Binding::Val(Val::Builtin("DfDict", Box::new(Val::Unit))));
        prelude.define("List", Binding::Val(Val::Builtin("List", Box::new(Val::Unit))));
        prelude.define("EnumTable", Binding::Val(Val::Builtin("EnumTable", Box::new(Val::Unit))));
        c
    }

    // ---- files -------------------------------------------------------------

    pub fn load_path(&mut self, path: &Path) -> Result<Ty, Diag> {
        let canonical = path.canonicalize().map_err(|e| Diag::global(format!("cannot read `{}`: {e}", path.display())))?;
        if let Some(ty) = self.files.get(&canonical) {
            return Ok(*ty);
        }
        let text = match self.overlays.get(&canonical) {
            Some(text) => text.clone(),
            None => std::fs::read_to_string(&canonical)
                .map_err(|e| Diag::global(format!("cannot read `{}`: {e}", path.display())))?,
        };
        let ty = self.load_text(path.display().to_string(), Some(canonical.clone()), text)?;
        self.files.insert(canonical, ty);
        Ok(ty)
    }

    pub fn load_text(&mut self, name: String, path: Option<PathBuf>, text: String) -> Result<Ty, Diag> {
        let file_name = path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned());
        let file = self.sources.add(name.clone(), path, text);
        let ast = parse_file(file, &self.sources.get(file).text.clone())?;
        let sid = self.structs.len() as u32;
        let file_env = self.prelude.ns_child(sid);
        for decl in ast.impls {
            self.pending_impls.push_back(PendingImpl { decl, env: file_env.clone(), self_ty: None });
        }
        let mut decls = IndexMap::new();
        for item in ast.items {
            let ident = item.name().clone();
            if decls.contains_key(&ident.name) {
                return Err(Diag::error(ident.span, format!("`{}` is declared twice in this file", ident.name)));
            }
            if let Some(d) = shadows_builtin_type(&ident) {
                return Err(d);
            }
            decls.insert(ident.name, item);
        }
        self.structs.push(StructInfo {
            name: file_name.unwrap_or(name),
            named: true,
            fields: Vec::new(),
            field_spans: Vec::new(),
            field_defaults: Vec::new(),
            decls,
            cache: HashMap::new(),
            env: Some(file_env),
            is_file: true,
            file: Some(file),
        });
        Ok(Ty::Struct(sid))
    }

    fn import(&mut self, path: &str, span: Span) -> R<Val> {
        if path == "df" {
            let key = PathBuf::from("<std>/df.fl");
            if let Some(ty) = self.files.get(&key) {
                return Ok(Val::Type(*ty));
            }
            self.std_file = Some(crate::source::FileId(self.sources.files.len() as u32));
            let ty = self.load_text("std/df.fl".into(), self.std_path.clone(), DF_STDLIB.into())?;
            if let Ty::Struct(sid) = ty {
                self.structs[sid as usize].name = "df".into();
            }
            self.files.insert(key, ty);
            return Ok(Val::Type(ty));
        }
        let base = self.sources.get(span.file).path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf));
        let full = base.unwrap_or_default().join(path);
        // An error inside the imported file stays there; the import is where
        // it was reached from, as for a call into another file.
        Ok(Val::Type(self.load_path(&full).map_err(|mut d| {
            if d.span.is_none() {
                return Diag::error(span, d.message);
            }
            d.call_sites.push(span);
            d
        })?))
    }

    // ---- names -------------------------------------------------------------

    pub fn ty_name(&self, ty: Ty) -> String {
        match ty {
            Ty::Unit => "unit".into(),
            Ty::Never => "never".into(),
            Ty::Bool => "bool".into(),
            Ty::I32 => "i32".into(),
            Ty::F64 => "f64".into(),
            Ty::Str => "str".into(),
            Ty::Type => "type".into(),
            Ty::Fn => "fn".into(),
            Ty::DfNum => "DfNum".into(),
            Ty::DfString => "DfString".into(),
            Ty::DfStyled => "DfStyled".into(),
            Ty::DfLocation => "DfLocation".into(),
            Ty::DfVector => "DfVector".into(),
            Ty::DfSound => "DfSound".into(),
            Ty::DfParticle => "DfParticle".into(),
            Ty::DfPotion => "DfPotion".into(),
            Ty::DfItem => "DfItem".into(),
            Ty::DfList(i) => format!("DfList({})", self.ty_name(self.lists[i as usize])),
            Ty::DfDict(i) => {
                let (k, v) = self.dicts[i as usize];
                format!("DfDict({}, {})", self.ty_name(k), self.ty_name(v))
            }
            Ty::DfAny => "DfAny".into(),
            Ty::List(i) => format!("List({})", self.ty_name(self.clists[i as usize])),
            Ty::EnumTable(i) => {
                let (k, v) = self.tables[i as usize];
                format!("EnumTable({}, {})", self.ty_name(k), self.ty_name(v))
            }
            Ty::Struct(i) => self.structs[i as usize].name.clone(),
            Ty::Union(i) => self.unions[i as usize].name.clone(),
            Ty::DfTarget => "DfTarget".into(),
            Ty::NativeTarget => "NativeTarget".into(),
            Ty::Opaque(i) => self.opaques[i as usize].name.clone(),
        }
    }

    fn list_ty(&mut self, elem: Ty) -> Ty {
        if let Some(i) = self.lists.iter().position(|t| *t == elem) {
            return Ty::DfList(i as u32);
        }
        self.lists.push(elem);
        Ty::DfList(self.lists.len() as u32 - 1)
    }

    fn ty_of(&self, v: &Val) -> Ty {
        match v {
            Val::Unit => Ty::Unit,
            Val::Never => Ty::Never,
            Val::Bool(_) => Ty::Bool,
            Val::Int(_) => Ty::I32,
            Val::Float(_) => Ty::F64,
            Val::Str(_) => Ty::Str,
            Val::Type(_) | Val::Trait(_) => Ty::Type,
            Val::Func(_) | Val::Builtin(..) => Ty::Fn,
            Val::Struct(t, _) | Val::Union(t, _, _) | Val::Rt(t, _) | Val::RtUnion(t, _) | Val::List(t, _) => *t,
            Val::DfTarget => Ty::DfTarget,
            Val::NativeTarget => Ty::NativeTarget,
            Val::Opaque(t, _) => *t,
        }
    }

    /// Canonical text for a compile-time value; keys specializations and memos.
    fn key(&self, v: &Val) -> String {
        match v {
            Val::Unit => "()".into(),
            Val::Never => "!".into(),
            Val::Bool(b) => b.to_string(),
            Val::Int(n) => n.to_string(),
            Val::Float(f) => format!("{f:?}"),
            Val::Str(s) => format!("{s:?}"),
            Val::Type(t) => self.ty_name(*t) + &format!("#{t:?}"),
            Val::Func(f) => format!("fn@{:?}", f.id()),
            Val::Struct(t, fields) => {
                format!("{:?}{{{}}}", t, fields.iter().map(|f| self.key(f)).collect::<Vec<_>>().join(","))
            }
            Val::Union(t, i, p) => format!("{t:?}.{i}({})", p.as_ref().map(|p| self.key(p)).unwrap_or_default()),
            Val::Rt(t, Opd::Item { item, .. }) => format!("rt{t:?}:{item:?}"),
            Val::Rt(t, Opd::Cond(c)) => format!("cond{t:?}:{c:?}"),
            Val::DfTarget => "DfTarget".into(),
            Val::NativeTarget => "NativeTarget".into(),
            Val::Builtin(n, r) => format!("builtin {n} {}", self.key(r)),
            Val::Trait(t) => format!("trait#{t}"),
            Val::RtUnion(t, leaves) => format!("rtunion{t:?}[{}]", leaves.iter().map(|l| self.key(l)).collect::<Vec<_>>().join(",")),
            Val::List(t, items) => format!("list{t:?}[{}]", items.iter().map(|l| self.key(l)).collect::<Vec<_>>().join(",")),
            Val::Opaque(t, v) => format!("opaque{t:?}({})", self.key(v)),
        }
    }

    fn display(&self, v: &Val) -> String {
        match v {
            Val::Str(s) => s.to_string(),
            Val::Int(n) => n.to_string(),
            Val::Float(f) => f.to_string(),
            Val::Bool(b) => b.to_string(),
            Val::Unit => "()".into(),
            Val::Type(t) => self.ty_name(*t),
            Val::Struct(t, fields) => {
                let Ty::Struct(sid) = t else { unreachable!() };
                let info = &self.structs[*sid as usize];
                format!(
                    "{} {{ {} }}",
                    info.name,
                    info.fields.iter().zip(fields.iter()).map(|((n, _), v)| format!("{n} = {}", self.display(v))).collect::<Vec<_>>().join(", ")
                )
            }
            Val::Union(t, i, p) => {
                let Ty::Union(uid) = t else { unreachable!() };
                let name = &self.unions[*uid as usize].variants[*i].0;
                match p {
                    Some(p) => format!(".{name}({})", self.display(p)),
                    None => format!(".{name}"),
                }
            }
            Val::Rt(t, Opd::Item { item, .. }) => format!("<{} {}>", self.ty_name(*t), item.display()),
            Val::Rt(_, Opd::Cond(_)) => "<runtime bool>".into(),
            Val::Func(f) => format!("fn {}", f.name()),
            Val::List(_, items) => format!("[{}]", items.iter().map(|v| self.display(v)).collect::<Vec<_>>().join(", ")),
            Val::Opaque(_, v) => self.display(v),
            other => self.key(other),
        }
    }

    // ---- lookup --------------------------------------------------------------

    fn find_binding(&self, env: &Env, name: &str) -> Option<(Env, Binding)> {
        let mut cur = Some(env.clone());
        while let Some(e) = cur {
            if let Some(b) = e.0.vars.borrow().get(name) {
                return Some((e.clone(), b.clone()));
            }
            cur = e.0.parent.clone();
        }
        None
    }

    fn lookup(&mut self, env: &Env, name: &str, span: Span) -> R<Val> {
        if name == COMPLETION_SENTINEL {
            self.complete_scope(env);
            return err(span, "completion");
        }
        let mut cur = Some(env.clone());
        while let Some(e) = cur {
            let binding = e.0.vars.borrow().get(name).cloned();
            if let Some(b) = binding {
                if let Some(def) = e.0.spans.borrow().get(name) {
                    self.refs.push((span, *def));
                }
                if let Binding::Val(v) = &b
                    && is_poison(v)
                {
                    return err(span, POISON);
                }
                return Ok(match b {
                    Binding::Val(v) | Binding::CompMut { val: v, .. } => v,
                    Binding::RtMut { val, .. } => mark_volatile(val),
                });
            }
            if let Some(sid) = e.0.ns
                && let Some(item) = self.structs[sid as usize].decls.get(name) {
                    self.refs.push((span, item.name().span));
                    return self.struct_decl(sid, name, span);
                }
            cur = e.0.parent.clone();
        }
        let mut names: Vec<String> = Vec::new();
        let mut cur = Some(env.clone());
        while let Some(e) = cur {
            names.extend(e.0.vars.borrow().keys().filter(|k| !k.starts_with('~')).cloned());
            if let Some(sid) = e.0.ns {
                names.extend(self.structs[sid as usize].decls.keys().cloned());
            }
            cur = e.0.parent.clone();
        }
        let best = names
            .iter()
            .filter(|n| crate::df::dump::edit_distance(n, name) <= 2.min(name.len().saturating_sub(1)))
            .min_by_key(|n| crate::df::dump::edit_distance(n, name))
            .cloned();
        let mut d = Diag::error(span, format!("unknown name `{name}`{}", best.as_ref().map(|b| format!(" (did you mean `{b}`?)")).unwrap_or_default()));
        if let Some(b) = best {
            d = d.fix(format!("Change to `{b}`"), span, b);
        }
        Err(Ctrl::Err(d))
    }

    fn struct_decl(&mut self, sid: u32, name: &str, span: Span) -> R<Val> {
        if let Some(v) = self.structs[sid as usize].cache.get(name) {
            return Ok(v.clone());
        }
        let Some(item) = self.structs[sid as usize].decls.get(name).cloned() else {
            let info = &self.structs[sid as usize];
            let mut names: Vec<_> = info.decls.keys().cloned().chain(info.fields.iter().map(|f| f.0.clone())).collect();
            names.sort();
            let best = names
                .iter()
                .min_by_key(|n| crate::df::dump::edit_distance(n, name))
                .filter(|n| crate::df::dump::edit_distance(n, name) <= 2)
                .cloned();
            // A name in a nested namespace (`df.Join` is `df.events.Join`,
            // Question 106): written as `comp ns = struct { ... }`.
            let nested = info.decls.iter().find_map(|(ns, Item::Comp { value, .. })| match &value.kind {
                ExprKind::StructType(decl) if decl.fields.is_empty() && decl.decls.iter().any(|d| d.name().name == name) => Some(ns.clone()),
                _ => None,
            });
            if let Some(ns) = nested {
                let path = format!("{}.{name}", ns);
                let d = Diag::error(span, format!("`{}` has no member `{name}`; it is in `{}.{ns}`", info.name, info.name))
                    .fix(format!("Change to `{path}`"), span, path);
                return Err(Ctrl::Err(d));
            }
            let hint = best.as_ref().map(|n| format!(" (did you mean `{n}`?)")).unwrap_or_default();
            let mut d = Diag::error(span, format!("`{}` has no member `{name}`{hint}", info.name));
            if let Some(b) = best {
                d = d.fix(format!("Change to `{b}`"), span, b);
            }
            return Err(Ctrl::Err(d));
        };
        if !self.in_progress.insert((sid, name.to_owned())) {
            return err(span, format!("`{name}` depends on its own value"));
        }
        let env = self.structs[sid as usize].env.clone().unwrap();
        let Item::Comp { ty, value, .. } = &item;
        let mut cx = Cx::comp();
        let result = (|| -> R<Val> {
            let want = match ty {
                Some(t) => Some(self.eval_type(t, &env)?),
                None => None,
            };
            let v = self.expr(value, &env, &mut cx, want)?;
            match want {
                Some(t) => self.coerce(v, t, value.span),
                None => Ok(v),
            }
        })();
        self.in_progress.remove(&(sid, name.to_owned()));
        let v = result?;
        self.name_type(&v, name);
        self.structs[sid as usize].cache.insert(name.to_owned(), v.clone());
        Ok(v)
    }

    fn name_type(&mut self, v: &Val, name: &str) {
        match v {
            Val::Type(Ty::Struct(sid)) if !self.structs[*sid as usize].named => {
                self.structs[*sid as usize].name = name.to_owned();
                self.structs[*sid as usize].named = true;
            }
            Val::Type(Ty::Union(uid)) if !self.unions[*uid as usize].named => {
                self.unions[*uid as usize].name = name.to_owned();
                self.unions[*uid as usize].named = true;
            }
            Val::Trait(tid) if !self.traits[*tid as usize].named => {
                self.traits[*tid as usize].name = name.to_owned();
                self.traits[*tid as usize].named = true;
            }
            _ => {}
        }
    }

    fn eval_type(&mut self, e: &Expr, env: &Env) -> R<Ty> {
        let mut cx = Cx::comp();
        match self.expr(e, env, &mut cx, Some(Ty::Type))? {
            Val::Type(t) => Ok(t),
            other => err(e.span, format!("expected a type, found {}", self.ty_name(self.ty_of(&other)))),
        }
    }

    // ---- coercion ------------------------------------------------------------

    fn coerce(&mut self, v: Val, ty: Ty, span: Span) -> R<Val> {
        let have = self.ty_of(&v);
        if have == Ty::Never {
            return Ok(v);
        }
        if have == ty {
            if let Val::Int(n) = &v
                && ty == Ty::I32 && (n < &BigInt::from(i32::MIN) || n > &BigInt::from(i32::MAX)) {
                    return err(span, format!("{n} does not fit in i32 (Question 038)"));
                }
            return Ok(v);
        }
        Ok(match (v, ty) {
            // Into an `impl Trait` parameter (Question 113).
            // An `impl Trait` value passed on is unwrapped to its concrete value first.
            (mut v, Ty::Opaque(o)) if self.opaques[o as usize].concrete == self.opaque_root(have) => {
                while let Val::Opaque(_, inner) = v {
                    v = *inner;
                }
                Val::Opaque(ty, Box::new(v))
            }
            (Val::Str(s), Ty::DfString) => Val::rt(Ty::DfString, DfItem::Txt(s.to_string()), false),
            (Val::Str(s), Ty::DfStyled) => Val::rt(Ty::DfStyled, DfItem::Comp(s.to_string()), false),
            (Val::Rt(Ty::DfString, Opd::Item { item: DfItem::Txt(t), volatile }), Ty::DfStyled) => {
                Val::rt(Ty::DfStyled, DfItem::Comp(t), volatile)
            }
            // DiamondFire accepts text values wherever styled text is expected.
            (Val::Rt(Ty::DfString, Opd::Item { item, volatile }), Ty::DfStyled) => Val::rt(Ty::DfStyled, item, volatile),
            (v, ty) => {
                let mut msg = format!("expected `{}`, found `{}`", self.ty_name(ty), self.ty_name(have));
                if ty == Ty::DfNum && matches!(have, Ty::I32 | Ty::F64) {
                    msg.push_str("; convert explicitly with `df.num(...)` (Question 036)");
                }
                if matches!(ty, Ty::Str) && matches!(have, Ty::DfString) {
                    msg.push_str("; `str` is compile-time only on DiamondFire, use `DfString`");
                }
                let _ = v;
                return err(span, msg);
            }
        })
    }

    // ---- runtime representation helpers ------------------------------------

    /// The runtime leaf types of `ty`, in declaration order.
    fn leaf_types(&self, ty: Ty, out: &mut Vec<Ty>) -> Result<(), String> {
        match ty {
            Ty::Opaque(o) => self.leaf_types(self.opaques[o as usize].concrete, out),
            Ty::Struct(sid) => {
                for (_, f) in self.structs[sid as usize].fields.clone() {
                    self.leaf_types(f, out)?;
                }
                Ok(())
            }
            Ty::Unit => Ok(()),
            // A tag (or, when flat, the code of the active alternative), then
            // each alternative's payload leaves (Question 049).
            // An enum stores its option's value (Question 108).
            Ty::Union(uid) if let Some((base, _)) = &self.unions[uid as usize].codes => {
                out.push(*base);
                Ok(())
            }
            Ty::Union(uid) => {
                out.push(Ty::DfNum);
                if self.flat_width(ty).is_none() {
                    for (_, p) in self.unions[uid as usize].variants.clone() {
                        if let Some(p) = p {
                            self.leaf_types(p, out).map_err(|_| self.ty_name(p))?;
                        }
                    }
                }
                Ok(())
            }
            t if t.df_kind().is_some() => {
                out.push(t);
                Ok(())
            }
            // A compile-time list stored at runtime is a DiamondFire list of
            // its elements (Question 111).
            Ty::List(i) => {
                let elem = self.clists[i as usize];
                let pos = self.lists.iter().position(|t| *t == elem).expect("registered by clist_ty");
                out.push(Ty::DfList(pos as u32));
                Ok(())
            }
            t => Err(self.ty_name(t)),
        }
    }

    fn leaf_types_at(&self, ty: Ty, span: Span) -> R<Vec<Ty>> {
        let mut out = Vec::new();
        self.leaf_types(ty, &mut out).map_err(|bad| {
            let inner = if bad == self.ty_name(ty) { String::new() } else { format!(" (it contains `{bad}`)") };
            Ctrl::Err(Diag::error(span, format!("`{}` has no DiamondFire runtime representation{inner}", self.ty_name(ty)))
                .note("use DiamondFire-native types such as DfNum and DfString for runtime values"))
        })?;
        Ok(out)
    }

    /// Rebuild a value of `ty` from runtime leaves.
    fn rebuild(&self, ty: Ty, leaves: &mut impl Iterator<Item = Val>) -> Val {
        match ty {
            Ty::Opaque(o) => Val::Opaque(ty, Box::new(self.rebuild(self.opaques[o as usize].concrete, leaves))),
            Ty::Struct(sid) => {
                let fields = self.structs[sid as usize].fields.clone();
                Val::Struct(ty, Rc::new(fields.into_iter().map(|(_, f)| self.rebuild(f, leaves)).collect()))
            }
            Ty::Unit => Val::Unit,
            Ty::Union(_) => {
                let n = self.leaf_count(ty);
                Val::RtUnion(ty, Rc::new(leaves.take(n).collect()))
            }
            _ => leaves.next().expect("leaf count"),
        }
    }

    fn leaf_count(&self, ty: Ty) -> usize {
        let mut out = Vec::new();
        let _ = self.leaf_types(ty, &mut out);
        out.len()
    }

    // ---- runtime unions (Question 049) -------------------------------------
    //
    // A union whose alternatives carry nothing, or only such "flat" unions, is
    // one number: the code of its active alternative, nested alternatives
    // numbered consecutively (`Option(Ordering)`: None 0, Some(Less) 1, ...).
    // Any other union is a tag number followed by every alternative's payload
    // leaves; inactive payloads hold placeholder values.

    /// How many codes a flat union uses, or `None` if it is not flat.
    fn flat_width(&self, ty: Ty) -> Option<u32> {
        let Ty::Union(uid) = ty else { return None };
        // An enum is one leaf holding its option's value, not a number code,
        // so it never folds into an enclosing union's codes (Question 108).
        if self.unions[uid as usize].codes.is_some() {
            return None;
        }
        let mut n = 0;
        for (_, p) in &self.unions[uid as usize].variants {
            n += match p {
                None => 1,
                Some(p) => self.flat_width(*p)?,
            };
        }
        Some(n)
    }

    /// The first code of alternative `idx` of a flat union, and how many it uses.
    fn flat_range(&self, uid: u32, idx: usize) -> (u32, u32) {
        let width = |p: &Option<Ty>| p.map_or(1, |p| self.flat_width(p).unwrap_or(1));
        let vs = &self.unions[uid as usize].variants;
        (vs[..idx].iter().map(|v| width(&v.1)).sum(), width(&vs[idx].1))
    }

    /// The code item of a flat union value.
    fn flat_code(&mut self, v: Val, cx: &mut Cx, span: Span) -> R<DfItem> {
        match v {
            Val::RtUnion(_, leaves) => Ok(self.item_of(leaves[0].clone(), cx, span)?.0),
            Val::Union(Ty::Union(uid), idx, None) if let Some((_, codes)) = &self.unions[uid as usize].codes => Ok(codes[idx].clone()),
            Val::Union(Ty::Union(uid), idx, payload) => {
                let (start, _) = self.flat_range(uid, idx);
                let Some(p) = payload else { return Ok(DfItem::Num(start.to_string())) };
                match self.flat_code(*p, cx, span)? {
                    DfItem::Num(n) => Ok(DfItem::Num((start + n.parse::<u32>().unwrap_or(0)).to_string())),
                    inner if start == 0 => Ok(inner),
                    inner => {
                        let t = DfItem::line(cx.temp());
                        cx.action(set_var("+", vec![t.clone(), inner, DfItem::Num(start.to_string())]));
                        Ok(t)
                    }
                }
            }
            other => {
                let t = self.ty_of(&other);
                err(span, format!("expected a union value, found `{}`", self.ty_name(t)))
            }
        }
    }

    /// A placeholder for an inactive payload leaf.
    fn placeholder(&self, t: Ty, span: Span) -> R<DfItem> {
        Ok(match t.df_kind() {
            Some("num") => DfItem::Num("0".into()),
            Some("txt") => DfItem::Txt(String::new()),
            Some("comp") => DfItem::Comp(String::new()),
            _ => return err(span, format!("a runtime union whose payload contains `{}` is not supported yet", self.ty_name(t))),
        })
    }

    /// Fresh line variables for each runtime leaf of `ty`.
    fn make_vars(&mut self, ty: Ty, base: &str, cx: &mut Cx, span: Span, named: bool) -> R<Val> {
        let leaves = self.leaf_types_at(ty, span)?;
        let paths = self.leaf_paths(ty, base);
        let vals: Vec<Val> = leaves
            .into_iter()
            .zip(paths)
            .map(|(t, path)| {
                let name = if named { cx.fresh(&path) } else { cx.temp() };
                Val::rt(t, DfItem::line(name), false)
            })
            .collect();
        Ok(self.rebuild(ty, &mut vals.into_iter()))
    }

    fn leaf_paths(&self, ty: Ty, base: &str) -> Vec<String> {
        match ty {
            Ty::Opaque(o) => self.leaf_paths(self.opaques[o as usize].concrete, base),
            Ty::Struct(sid) => self.structs[sid as usize]
                .fields
                .clone()
                .into_iter()
                .flat_map(|(n, f)| self.leaf_paths(f, &format!("{base}.{n}")))
                .collect(),
            Ty::Unit => Vec::new(),
            Ty::Union(uid) if self.unions[uid as usize].codes.is_some() => vec![base.to_owned()],
            Ty::Union(uid) if self.flat_width(ty).is_none() => {
                let mut out = vec![format!("{base}.tag")];
                for (n, p) in self.unions[uid as usize].variants.clone() {
                    if let Some(p) = p {
                        out.extend(self.leaf_paths(p, &format!("{base}.{n}")));
                    }
                }
                out
            }
            _ => vec![base.to_owned()],
        }
    }

    /// Flatten a value of type `ty` into code items (materializing conditions).
    fn flatten(&mut self, v: Val, ty: Ty, out: &mut Vec<DfItem>, cx: &mut Cx, span: Span) -> R<()> {
        match (v, ty) {
            (Val::Opaque(_, v), Ty::Opaque(o)) => self.flatten(*v, self.opaques[o as usize].concrete, out, cx, span),
            (v, Ty::Opaque(o)) => self.flatten(v, self.opaques[o as usize].concrete, out, cx, span),
            (Val::Struct(_, fields), Ty::Struct(sid)) => {
                let tys = self.structs[sid as usize].fields.clone();
                for (f, (_, fty)) in fields.iter().zip(tys) {
                    self.flatten(f.clone(), fty, out, cx, span)?;
                }
                Ok(())
            }
            (Val::Unit, _) | (Val::Never, _) => Ok(()),
            (Val::List(_, items), Ty::List(i)) => {
                let elem = self.clists[i as usize];
                let mut stored = Vec::new();
                for v in items.iter() {
                    let e = self.elem_encode(v.clone(), elem, cx, span)?;
                    stored.push(self.item_of(e, cx, span)?.0);
                }
                let list = DfItem::line(cx.temp());
                if stored.is_empty() {
                    cx.action(set_var("CreateList", vec![list.clone()]));
                }
                for (k, chunk) in stored.chunks(26).enumerate() {
                    let mut args = vec![list.clone()];
                    args.extend(chunk.iter().cloned());
                    cx.action(set_var(if k == 0 { "CreateList" } else { "AppendValue" }, args));
                }
                out.push(list);
                Ok(())
            }
            (Val::RtUnion(_, leaves), Ty::Union(_)) => {
                for l in leaves.iter() {
                    out.push(self.item_of(l.clone(), cx, span)?.0);
                }
                Ok(())
            }
            (v @ Val::Union(..), Ty::Union(uid)) if self.flat_width(ty).is_some() || self.unions[uid as usize].codes.is_some() => {
                out.push(self.flat_code(v, cx, span)?);
                Ok(())
            }
            (Val::Union(_, idx, payload), Ty::Union(uid)) => {
                out.push(DfItem::Num(idx.to_string()));
                let mut payload = payload;
                for (j, (_, p)) in self.unions[uid as usize].variants.clone().into_iter().enumerate() {
                    let Some(p) = p else { continue };
                    if j == idx {
                        self.flatten(*payload.take().unwrap(), p, out, cx, span)?;
                    } else {
                        for t in self.leaf_types_at(p, span)? {
                            out.push(self.placeholder(t, span)?);
                        }
                    }
                }
                Ok(())
            }
            (v, t) => {
                let (item, _, _) = self.item_of(v, cx, span)?;
                if t.df_kind().is_none() && !matches!(t, Ty::List(_)) {
                    return err(span, format!("`{}` has no DiamondFire runtime representation", self.ty_name(t)));
                }
                out.push(item);
                Ok(())
            }
        }
    }

    /// Convert a value into a single code item: (item, kind, is_place).
    fn item_of(&mut self, v: Val, cx: &mut Cx, span: Span) -> R<(DfItem, &'static str, bool)> {
        Ok(match v {
            Val::Int(n) => (DfItem::Num(n.to_string()), "num", false),
            Val::Float(f) => (DfItem::Num(fmt_num(f)), "num", false),
            Val::Str(s) => (DfItem::Txt(s.to_string()), "txt", false),
            Val::Bool(b) => (DfItem::Num(if b { "1" } else { "0" }.into()), "num", false),
            Val::Rt(t, Opd::Item { item, .. }) => {
                let place = item.is_var();
                (item, t.df_kind().unwrap_or("any"), place)
            }
            Val::Rt(_, Opd::Cond(c)) => (self.cond_to_var(*c, cx), "num", false),
            Val::Opaque(_, v) => return self.item_of(*v, cx, span),
            other => {
                let t = self.ty_of(&other);
                return err(span, format!("a value of type `{}` cannot be used as a single DiamondFire item", self.ty_name(t)));
            }
        })
    }

    fn cond_to_var(&mut self, cond: Action, cx: &mut Cx) -> DfItem {
        let t = DfItem::line(cx.temp());
        cx.action(set_var("=", vec![t.clone(), DfItem::Num("0".into())]));
        cx.emit(Op::If { cond, then: vec![Op::Action(set_var("=", vec![t.clone(), DfItem::Num("1".into())]))], otherwise: None });
        t
    }

    fn to_cond(&mut self, v: Val, _cx: &mut Cx, span: Span) -> R<Action> {
        match v {
            Val::Rt(_, Opd::Cond(c)) => Ok(*c),
            Val::Rt(Ty::Bool, Opd::Item { item, .. }) => {
                Ok(Action::new("if_var", "=").with_args(vec![item, DfItem::Num("1".into())]))
            }
            other => {
                let t = self.ty_of(&other);
                err(span, format!("expected a runtime `bool` condition, found `{}`", self.ty_name(t)))
            }
        }
    }

    /// Copy volatile operands so later actions cannot change the value.
    fn stabilize(&mut self, v: Val, cx: &mut Cx) -> Val {
        match v {
            Val::Rt(t, Opd::Item { item, volatile: true }) => {
                let tmp = DfItem::line(cx.temp());
                cx.action(set_var("=", vec![tmp.clone(), item]));
                Val::rt(t, tmp, false)
            }
            Val::Rt(t, Opd::Cond(c)) => Val::rt(t, self.cond_to_var(*c, cx), false),
            Val::Struct(t, fields) => {
                Val::Struct(t, Rc::new(fields.iter().map(|f| self.stabilize(f.clone(), cx)).collect()))
            }
            Val::RtUnion(t, leaves) => Val::RtUnion(t, Rc::new(leaves.iter().map(|f| self.stabilize(f.clone(), cx)).collect())),
            Val::Union(t, i, Some(p)) => Val::Union(t, i, Some(Box::new(self.stabilize(*p, cx)))),
            Val::Opaque(t, v) => Val::Opaque(t, Box::new(self.stabilize(*v, cx))),
            other => other,
        }
    }

    fn assign_leaves(&mut self, place: &Val, v: Val, ty: Ty, cx: &mut Cx, span: Span) -> R<()> {
        let mut targets = Vec::new();
        self.flatten(place.clone(), ty, &mut targets, cx, span)?;
        let mut items = Vec::new();
        self.flatten(v, ty, &mut items, cx, span)?;
        for (t, i) in targets.into_iter().zip(items) {
            if t != i {
                cx.action(set_var("=", vec![t, i]));
            }
        }
        Ok(())
    }

    // ---- expressions -------------------------------------------------------

    fn expr(&mut self, e: &Expr, env: &Env, cx: &mut Cx, want: Option<Ty>) -> R<Val> {
        let v = self.expr_inner(e, env, cx, want)?;
        let at = match &e.kind {
            // Operands passed to an operator's witness (traits.rs).
            ExprKind::Ident(n) if n.starts_with('\u{1}') => None,
            ExprKind::Ident(_) | ExprKind::SelfType | ExprKind::Str(_) | ExprKind::Int(_) | ExprKind::Float(_) => Some(e.span),
            ExprKind::Field(_, f) => Some(f.span),
            ExprKind::Call(callee, _) => match &callee.kind {
                ExprKind::Field(_, f) | ExprKind::QualField(_, _, f) => Some(f.span),
                _ => Some(callee.span),
            },
            _ => None,
        };
        if let Some(at) = at {
            let text = self.hover_text(&v);
            self.hovers.push((at, text));
        }
        Ok(v)
    }

    fn hover_text(&self, v: &Val) -> String {
        let ty = self.ty_of(v);
        match v {
            Val::Type(t) => format!("type `{}`", self.ty_name(*t)),
            Val::Func(_) | Val::Builtin(..) => String::new(),
            v if !v.is_runtime() && !matches!(v, Val::Struct(..)) => {
                format!("`{}` = `{}` (compile-time)", self.ty_name(ty), self.display(v))
            }
            Val::Rt(_, Opd::Item { item, .. }) if v.is_constant_item() => {
                format!("`{}` = `{}`", self.ty_name(ty), item.display())
            }
            _ => format!("`{}`", self.ty_name(ty)),
        }
    }

    fn record_member_ref(&mut self, base: &Val, field: &Ident) {
        let sid = match base {
            Val::Type(Ty::Struct(sid)) | Val::Struct(Ty::Struct(sid), _) => *sid,
            _ => return,
        };
        let info = &self.structs[sid as usize];
        if let Some(i) = info.fields.iter().position(|f| f.0 == field.name) {
            if let Some(def) = info.field_spans.get(i) {
                self.refs.push((field.span, *def));
            }
        } else if let Some(item) = info.decls.get(&field.name) {
            self.refs.push((field.span, item.name().span));
        }
    }

    fn decl_completion(&self, name: &str, item: &Item) -> Completion {
        let Item::Comp { value, .. } = item;
        let (kind, detail) = match &value.kind {
            ExprKind::Fn(decl) => {
                let text = &self.sources.get(decl.span.file).text;
                let header = text[decl.span.lo as usize..decl.body.span.lo as usize].trim().to_owned();
                let is_method = decl.params.first().is_some_and(|p| p.name.name == "self");
                (if is_method { CompletionKind::Method } else { CompletionKind::Function }, header)
            }
            ExprKind::StructType(_) | ExprKind::UnionType(_) | ExprKind::EnumType(_) => (CompletionKind::Type, format!("comp {name}")),
            ExprKind::Builtin(b, _) if b.name == "import" => (CompletionKind::Module, format!("comp {name}")),
            _ if name.starts_with(|c: char| c.is_ascii_uppercase()) => (CompletionKind::Type, format!("comp {name}")),
            _ => (CompletionKind::Value, format!("comp {name}")),
        };
        Completion { label: name.to_owned(), kind, detail, def: Some(item.name().span) }
    }

    fn complete_members(&mut self, base: &Val) {
        let mut out = Vec::new();
        // A list, dictionary or built-in value: its `@lang` methods.
        let rt_methods = match base {
            Val::Rt(..) => {
                let ty = self.ty_of(base);
                match self.has_lang_methods(ty, Span::default()) {
                    Ok(true) => self.collection_methods(ty, Span::default()).ok(),
                    _ => None,
                }
            }
            _ => None,
        };
        let (sid, with_fields, methods_only) = match base {
            Val::Type(Ty::Struct(sid)) => (Some(*sid), false, false),
            Val::Struct(Ty::Struct(sid), _) => (Some(*sid), true, false),
            Val::Rt(..) => (rt_methods, false, true),
            _ => (None, false, false),
        };
        let _ = methods_only;
        if let Some(sid) = sid {
            let info = &self.structs[sid as usize];
            if with_fields {
                for (i, (name, ty)) in info.fields.iter().enumerate() {
                    out.push(Completion {
                        label: name.clone(),
                        kind: CompletionKind::Field,
                        detail: format!("{name}: {}", self.ty_name(*ty)),
                        def: info.field_spans.get(i).copied(),
                    });
                }
            }
            for (name, item) in &info.decls {
                // `df_event`, `df_block`, ...: read by the compiler, not code.
                if name.starts_with("df_") {
                    continue;
                }
                out.push(self.decl_completion(name, item));
            }
            // Methods from the traits it implements, defaults included.
            let _ = self.resolve_impls();
            self.impl_member_completions(Ty::Struct(sid), &mut out);
        }
        if let Val::Type(Ty::Union(uid)) = base {
            for (name, payload) in &self.unions[*uid as usize].variants {
                let detail = match payload {
                    Some(t) => format!("{name}({})", self.ty_name(*t)),
                    None => name.clone(),
                };
                out.push(Completion { label: name.clone(), kind: CompletionKind::Variant, detail, def: None });
            }
        }
        // Through `impl Trait` (Question 113): only the bound traits' members,
        // which the hidden type's copied impls hold.
        if let Val::Opaque(t, _) = base {
            let t = *t;
            let _ = self.resolve_impls();
            self.impl_member_completions(t, &mut out);
        }
        if matches!(base, Val::DfTarget) {
            for (name, detail) in [("handle", "handle(handler: fn(event))"), ("export", "export(function)")] {
                out.push(Completion { label: name.into(), kind: CompletionKind::Method, detail: detail.into(), def: None });
            }
        }
        self.completion = Some(out);
    }

    /// The members of `ty`'s trait implementations, defaults included,
    /// that `out` does not hold yet.
    fn impl_member_completions(&self, ty: Ty, out: &mut Vec<Completion>) {
        for imp in self.impls.iter().filter(|i| i.self_ty == ty) {
            for (name, f) in &imp.members {
                if out.iter().any(|c: &Completion| &c.label == name) {
                    continue;
                }
                let text = &self.sources.get(f.decl.span.file).text;
                let header = text[f.decl.span.lo as usize..f.decl.body.span.lo as usize].trim().to_owned();
                let kind = if f.decl.params.first().is_some_and(|p| p.name.name == "self") { CompletionKind::Method } else { CompletionKind::Function };
                out.push(Completion { label: name.clone(), kind, detail: header, def: Some(f.decl.span) });
            }
        }
    }

    fn complete_scope(&mut self, env: &Env) {
        let mut out: Vec<Completion> = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = Some(env.clone());
        while let Some(e) = cur {
            let vars: Vec<(String, Binding)> = e.0.vars.borrow().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            for (name, b) in vars {
                if name.starts_with('~') || !seen.insert(name.clone()) {
                    continue;
                }
                let v = match b {
                    Binding::Val(v) | Binding::CompMut { val: v, .. } | Binding::RtMut { val: v, .. } => v,
                };
                let kind = match &v {
                    Val::Type(_) => CompletionKind::Type,
                    Val::Func(_) | Val::Builtin(..) => CompletionKind::Function,
                    _ => CompletionKind::Value,
                };
                let detail = match &v {
                    Val::Type(t) => format!("type {}", self.ty_name(*t)),
                    v => format!("{name}: {}", self.ty_name(self.ty_of(v))),
                };
                let def = e.0.spans.borrow().get(&name).copied();
                out.push(Completion { label: name, kind, detail, def });
            }
            if let Some(sid) = e.0.ns {
                let decls: Vec<(String, Item)> =
                    self.structs[sid as usize].decls.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                for (name, item) in decls {
                    if seen.insert(name.clone()) {
                        out.push(self.decl_completion(&name, &item));
                    }
                }
            }
            cur = e.0.parent.clone();
        }
        self.completion = Some(out);
    }

    fn expr_inner(&mut self, e: &Expr, env: &Env, cx: &mut Cx, want: Option<Ty>) -> R<Val> {
        let span = e.span;
        match &e.kind {
            ExprKind::Int(n) => Ok(match want {
                Some(Ty::DfNum) => Val::rt(Ty::DfNum, DfItem::Num(n.to_string()), false),
                _ => Val::Int(n.clone()),
            }),
            ExprKind::Float(f) => Ok(match want {
                Some(Ty::DfNum) => Val::rt(Ty::DfNum, DfItem::Num(fmt_num(*f)), false),
                _ => Val::Float(*f),
            }),
            ExprKind::Bool(b) => Ok(Val::Bool(*b)),
            ExprKind::Str(parts) => self.string(parts, env, cx, want, span),
            ExprKind::Ident(name) => self.lookup(env, name, span),
            ExprKind::SelfType => self.lookup(env, "Self", span),
            ExprKind::Field(base, field) => {
                let b = self.expr(base, env, cx, None)?;
                self.member(b, field)
            }
            ExprKind::Call(callee, args) => self.call_expr(callee, args, env, cx, span, want),
            ExprKind::StructLit(path, fields) => self.struct_lit(path, fields, env, cx, span),
            ExprKind::Variant(name, payload) => {
                let Some(Ty::Union(uid)) = want else {
                    return err(span, format!("cannot infer which union or enum `.{}` belongs to; write `Type.{}`", name.name, name.name));
                };
                let Some(idx) = self.unions[uid as usize].variants.iter().position(|v| v.0 == name.name) else {
                    let what = if self.unions[uid as usize].codes.is_some() { "option" } else { "alternative" };
                    return err(name.span, format!("`{}` has no {what} `{}`", self.unions[uid as usize].name, name.name));
                };
                self.construct_variant(Ty::Union(uid), idx, payload.as_deref(), env, cx, span)
            }
            ExprKind::Unary(op, x) => self.unary(*op, x, env, cx, want, span),
            ExprKind::Binary(op, l, r) => self.binary(*op, l, r, env, cx, want, span),
            ExprKind::If { cond, then, otherwise, comp } => {
                self.if_expr(cond, then, otherwise.as_deref(), *comp, env, cx, want, span)
            }
            ExprKind::While { cond, body } => self.while_expr(cond, body, env, cx, span),
            ExprKind::For { var, iter, body, comp: true } => self.unrolled_for(var, iter, body, env, cx, span),
            ExprKind::For { var, iter, body, comp: false } => self.for_expr(var, iter, body, env, cx, span),
            ExprKind::ListLit(items) => self.list_lit(items, env, cx, want, span),
            ExprKind::TableLit(pairs) => self.table_lit(pairs, env, cx, want, span),
            ExprKind::Match { scrutinee, arms } => self.match_expr(scrutinee, arms, env, cx, want, span),
            ExprKind::Block(b) => self.block(b, env, cx, want),
            ExprKind::Break(value) => {
                if cx.comp {
                    let v = match value {
                        Some(v) => Some(self.expr(v, env, cx, None)?),
                        None => None,
                    };
                    return Err(Ctrl::Break(v));
                }
                if cx.loop_depth == 0 {
                    return err(span, "`break` outside of a loop");
                }
                if value.is_some() {
                    return err(span, "loop values from `break` are not lowered to DiamondFire yet (Question 003)");
                }
                cx.action(Action::new("control", "StopRepeat"));
                Ok(Val::Never)
            }
            ExprKind::Continue => {
                if cx.comp {
                    return Err(Ctrl::Continue);
                }
                if cx.loop_depth == 0 {
                    return err(span, "`continue` outside of a loop");
                }
                cx.action(Action::new("control", "Skip"));
                Ok(Val::Never)
            }
            ExprKind::Return(value) => self.return_expr(value.as_deref(), env, cx, span),
            ExprKind::Fn(decl) => Ok(Val::Func(Rc::new(FuncVal { decl: decl.clone(), env: env.clone() }))),
            ExprKind::StructType(decl) => self.make_struct(decl, env),
            ExprKind::UnionType(decl) => self.make_union(decl, env),
            ExprKind::EnumType(decl) => self.make_enum(decl, env),
            ExprKind::TraitType(decl) => {
                self.traits.push(TraitInfo { name: "<anonymous trait>".into(), named: false, decl: decl.clone(), env: env.clone(), lang: None });
                Ok(Val::Trait(self.traits.len() as u32 - 1))
            }
            ExprKind::Try(x) => self.try_expr(x, env, cx, span),
            ExprKind::Index(base, index) => self.index_expr(base, index, env, cx, span),
            ExprKind::MutArg(_) => err(span, "`mut` marks an argument for a `mut` parameter; it can only appear directly in a call's arguments (Question 098)"),
            ExprKind::QualField(_, _, field) => {
                err(field.span, format!("a trait-qualified member is called: write `value.(Trait).{}(...)`", field.name))
            }
            ExprKind::Builtin(name, args) => self.builtin(name, args, env, cx, span, want),
            ExprKind::Dfir(d) => self.dfir(d, env, cx, span),
            ExprKind::ImplTrait(_) => err(
                span,
                "`impl Trait` can only be a parameter's type here; results (`-> impl Trait`) are decided but not implemented yet, and `let`, fields and collection elements cannot use it (Question 113)",
            ),
        }
    }

    fn block(&mut self, b: &Block, env: &Env, cx: &mut Cx, want: Option<Ty>) -> R<Val> {
        let env = env.child();
        let recover = self.recover && !cx.comp && Some(b.span.file) != self.std_file;
        for stmt in &b.stmts {
            let mark = cx.mark();
            let v = match self.stmt(stmt, &env, cx) {
                Err(Ctrl::Err(d)) if recover && self.completion.is_none() => {
                    cx.reset(mark);
                    self.record(d);
                    if let Stmt::Let { name, .. } = stmt {
                        env.define(&name.name, Binding::Val(poison()));
                    }
                    continue;
                }
                other => other?,
            };
            if matches!(v, Val::Never) && !cx.comp {
                return Ok(Val::Never);
            }
        }
        match &b.tail {
            Some(tail) => {
                let mark = cx.mark();
                let result = self.expr(tail, &env, cx, want).and_then(|v| {
                    // A unit block ending in a value: report it like the same
                    // statement with `;` would be.
                    let t = self.ty_of(&v);
                    if want == Some(Ty::Unit) && !cx.comp && v.is_runtime() && !matches!(t, Ty::Unit | Ty::Never) {
                        let text = &self.sources.get(tail.span.file).text[tail.span.lo as usize..tail.span.hi as usize];
                        return Err(Ctrl::Err(
                            Diag::error(tail.span, format!("unused value of type `{}`", self.ty_name(t)))
                                .note("discard it explicitly with `_ = ...;` (Question 009)")
                                .fix("Discard the value with `_ = ...;`", tail.span, format!("_ = {text};")),
                        ));
                    }
                    Ok(v)
                });
                match result {
                    // Never fits any expected type, so the error does not cascade.
                    Err(Ctrl::Err(d)) if recover && self.completion.is_none() => {
                        cx.reset(mark);
                        self.record(d);
                        Ok(Val::Never)
                    }
                    other => other,
                }
            }
            None => Ok(Val::Unit),
        }
    }

    fn record(&mut self, d: Diag) {
        if d.message != POISON && d.message != "completion" {
            self.recovered.push(d);
        }
    }

    fn stmt(&mut self, s: &Stmt, env: &Env, cx: &mut Cx) -> R<Val> {
        match s {
            Stmt::Let { name, mutable, comp, ty, value, span } => {
                let want = match ty {
                    Some(t) => Some(self.eval_type(t, env)?),
                    None => None,
                };
                let v = if *comp {
                    // `comp` locals evaluate during compilation even in runtime code.
                    let mut ccx = Cx { comp: true, rt_depth: cx.rt_depth, ..Cx::comp() };
                    self.expr(value, env, &mut ccx, want).map_err(|c| stray(c, *span))?
                } else {
                    self.expr(value, env, cx, want)?
                };
                if matches!(v, Val::Never) {
                    return Ok(Val::Never);
                }
                let v = match want {
                    Some(t) => self.coerce(v, t, value.span)?,
                    None => v,
                };
                if ty.is_none() && name.name != "_" {
                    let t = self.ty_of(&v);
                    let text = self.ty_name(t);
                    self.let_types.push((name.span, text));
                }
                if *comp {
                    if v.is_runtime() {
                        return err(value.span, "a `comp` binding needs a value known at compile time");
                    }
                    let binding = if *mutable { Binding::CompMut { val: v, depth: cx.rt_depth } } else { Binding::Val(v) };
                    env.define_at(&name.name, binding, name.span);
                } else if *mutable && !cx.comp {
                    let ty = self.ty_of(&v);
                    let place = self.make_vars(ty, &name.name, cx, value.span, true)?;
                    self.assign_leaves(&place, v, ty, cx, value.span)?;
                    env.define_at(&name.name, Binding::RtMut { val: place, ty }, name.span);
                } else if *mutable {
                    env.define_at(&name.name, Binding::CompMut { val: v, depth: cx.rt_depth }, name.span);
                } else {
                    let v = if cx.comp { v } else { self.stabilize(v, cx) };
                    env.define_at(&name.name, Binding::Val(v), name.span);
                }
                Ok(Val::Unit)
            }
            Stmt::Expr(e) => {
                let v = self.expr(e, env, cx, None)?;
                let t = self.ty_of(&v);
                if !matches!(t, Ty::Unit | Ty::Never) {
                    let at = Span { hi: e.span.lo, ..e.span };
                    return Err(Ctrl::Err(
                        Diag::error(e.span, format!("unused value of type `{}`", self.ty_name(t)))
                            .note("discard it explicitly with `_ = ...;` (Question 009)")
                            .fix("Discard the value with `_ =`", at, "_ = "),
                    ));
                }
                Ok(if t == Ty::Never { Val::Never } else { Val::Unit })
            }
            Stmt::Discard(e) => {
                let v = self.expr(e, env, cx, None)?;
                Ok(if matches!(v, Val::Never) { Val::Never } else { Val::Unit })
            }
            Stmt::Assign { target, op, value, span } => self.assign(target, *op, value, env, cx, *span),
        }
    }

    fn assign(&mut self, target: &Expr, op: Option<BinOp>, value: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        // Storage places: `@var(T, name, scope) = value;`
        if let ExprKind::Builtin(name, _) = &target.kind
            && name.name == "var" {
                let place = self.expr(target, env, cx, None)?;
                let ty = self.ty_of(&place);
                return self.assign_rt(place, ty, op, value, env, cx, span);
            }
        // A stored value (`coins[p] = 5`) or another place a function returns.
        if matches!(target.kind, ExprKind::Index(..) | ExprKind::Call(..) | ExprKind::Field(..))
            && let Some(place) = self.eval_place_unless_local(target, env, cx)?
        {
            let ty = self.ty_of(&place);
            return self.assign_rt(place, ty, op, value, env, cx, span);
        }
        if let ExprKind::Index(base, index) = &target.kind {
            return self.assign_index(base, index, op, value, env, cx, span);
        }
        let mut path = Vec::new();
        let mut root = target;
        while let ExprKind::Field(base, field) = &root.kind {
            path.push(field.clone());
            root = base;
        }
        path.reverse();
        let ExprKind::Ident(root_name) = &root.kind else {
            return err(target.span, "can only assign to a variable or one of its fields");
        };
        let Some((scope_env, binding)) = self.find_binding(env, root_name) else {
            return err(root.span, format!("unknown name `{root_name}`"));
        };
        if let Binding::Val(v) = &binding
            && is_poison(v)
        {
            return err(root.span, POISON);
        }
        match binding {
            Binding::Val(_) => err(
                root.span,
                format!("cannot assign to immutable binding `{root_name}`; declare it with `let mut` (Question 013)"),
            ),
            Binding::CompMut { val, depth } => {
                if cx.rt_depth > depth {
                    return err(span, format!("runtime control flow cannot update `comp mut` `{root_name}` (Question 015)"));
                }
                let old = project(&val, &path, self)?;
                let ty = self.ty_of(&old);
                let mut ccx = Cx { comp: true, ..Cx::comp() };
                let rhs = self.expr(value, env, &mut ccx, Some(ty)).map_err(|c| stray(c, span))?;
                let new = match op {
                    Some(op) => self.binary_vals(op, old, rhs, &mut ccx, span)?,
                    None => rhs,
                };
                let new = self.coerce(new, ty, value.span)?;
                if new.is_runtime() {
                    return err(value.span, "a `comp mut` binding needs a value known at compile time");
                }
                let updated = replace_path(&val, &path, new, self)?;
                scope_env.define(root_name, Binding::CompMut { val: updated, depth });
                Ok(Val::Unit)
            }
            Binding::RtMut { val, .. } => {
                let place = project(&val, &path, self)?;
                let ty = self.ty_of(&place);
                self.assign_rt(place, ty, op, value, env, cx, span)
            }
        }
    }

    fn assign_rt(&mut self, place: Val, ty: Ty, op: Option<BinOp>, value: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let want = if op.is_some() && traits::is_user_ty(ty) && is_num_literal(value) { Ty::DfNum } else { ty };
        let rhs = self.expr(value, env, cx, Some(want))?;
        if let Some(op) = op
            && traits::is_user_ty(ty)
        {
            // `a op= b` is `a = a op b` through the operator's trait (Question 088).
            let new = self.binary_vals(op, place.clone(), rhs, cx, span)?;
            let new = self.coerce(new, ty, span)?;
            self.assign_leaves(&place, new, ty, cx, span)?;
            return Ok(Val::Unit);
        }
        let rhs = self.coerce(rhs, ty, value.span)?;
        let Some(op) = op else {
            self.assign_leaves(&place, rhs, ty, cx, span)?;
            return Ok(Val::Unit);
        };
        if ty != Ty::DfNum {
            return err(span, format!("`{}=` needs a `DfNum` place, found `{}`", op.symbol(), self.ty_name(ty)));
        }
        let (target, _, _) = self.item_of(place, cx, span)?;
        let (amount, _, _) = self.item_of(rhs, cx, span)?;
        let action = match op {
            BinOp::Add => set_var("+=", vec![target, amount]),
            BinOp::Sub => set_var("-=", vec![target, amount]),
            BinOp::Mul => set_var("x", vec![target.clone(), target, amount]),
            BinOp::Div => set_var("/", vec![target.clone(), target, amount]).default_tags(),
            _ => return err(span, "unsupported compound assignment"),
        };
        cx.action(action);
        Ok(Val::Unit)
    }

    fn member(&mut self, base: Val, field: &Ident) -> R<Val> {
        let name = field.name.as_str();
        if name == COMPLETION_SENTINEL {
            self.complete_members(&base);
            return err(field.span, "completion");
        }
        if name == INSTANCE_COMPLETION_SENTINEL {
            let instance = match base {
                Val::Type(t @ Ty::Struct(_)) => Val::Struct(t, Rc::new(Vec::new())),
                other => other,
            };
            self.complete_members(&instance);
            return err(field.span, "completion");
        }
        self.record_member_ref(&base, field);
        if let Val::Opaque(t, _) = &base {
            return err(field.span, format!("`{}` has no field `{name}`: through `impl Trait`, only the traits' members are usable (Question 113)", self.ty_name(*t)));
        }
        match &base {
            Val::Type(Ty::Struct(sid)) => self.struct_decl(*sid, name, field.span),
            // `T.from(value)`: the enum option with that value (Question 108).
            Val::Type(Ty::Union(uid))
                if name == "from"
                    && self.unions[*uid as usize].codes.is_some()
                    && !self.unions[*uid as usize].variants.iter().any(|v| v.0 == "from") =>
            {
                Ok(Val::Builtin("enum_from", Box::new(base.clone())))
            }
            // `e.value()`: the value an enum option stands for.
            Val::Union(ty, _, None) | Val::RtUnion(ty, _) if name == "value" && self.enum_codes(*ty).is_some() => {
                Ok(Val::Builtin("enum_value", Box::new(base.clone())))
            }
            Val::Type(Ty::Union(uid)) => {
                let uid = *uid;
                let Some(idx) = self.unions[uid as usize].variants.iter().position(|v| v.0 == name) else {
                    let what = if self.unions[uid as usize].codes.is_some() { "option" } else { "alternative" };
                    return err(field.span, format!("`{}` has no {what} `{name}`", self.unions[uid as usize].name));
                };
                let ty = Ty::Union(uid);
                Ok(match self.unions[uid as usize].variants[idx].1 {
                    None => Val::Union(ty, idx, None),
                    // Payload alternatives are constructor function values (Question 053).
                    Some(_) => Val::Builtin("variant", Box::new(Val::Union(ty, idx, None))),
                })
            }
            Val::Struct(Ty::Struct(sid), fields) => {
                let sid = *sid;
                if let Some(i) = self.structs[sid as usize].fields.iter().position(|f| f.0 == name) {
                    return Ok(fields[i].clone());
                }
                self.struct_decl(sid, name, field.span)
            }
            Val::DfTarget if matches!(name, "handle" | "export") => {
                Ok(Val::Builtin(if name == "handle" { "handle" } else { "export" }, Box::new(base)))
            }
            other => {
                let t = self.ty_of(other);
                err(field.span, format!("`{}` has no member `{name}`", self.ty_name(t)))
            }
        }
    }

    fn struct_lit(&mut self, path: &Expr, fields: &[(Ident, Expr)], env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let ty = match self.expr(path, env, &mut Cx::comp(), None).map_err(|c| stray(c, span))? {
            Val::Type(t @ Ty::Struct(_)) => t,
            other => {
                let t = self.ty_of(&other);
                return err(path.span, format!("`{}` is not a struct type", self.ty_name(t)));
            }
        };
        let Ty::Struct(sid) = ty else { unreachable!() };
        let decl_fields = self.structs[sid as usize].fields.clone();
        // `Name { a = 1, <cursor> }`: the fields not yet given, required first.
        if fields.iter().any(|(n, _)| n.name == COMPLETION_SENTINEL) {
            let info = &self.structs[sid as usize];
            let mut out = Vec::new();
            for (i, (name, fty)) in decl_fields.iter().enumerate() {
                if fields.iter().any(|(n, _)| n.name == *name) {
                    continue;
                }
                let default = info.field_defaults.get(i).cloned().flatten().map(|d| {
                    let text = &self.sources.get(d.span.file).text;
                    text[d.span.lo as usize..d.span.hi as usize].to_owned()
                });
                let detail = match &default {
                    Some(d) => format!("{name}: {} = {d}", self.ty_name(*fty)),
                    None => format!("{name}: {} (required)", self.ty_name(*fty)),
                };
                out.push((default.is_some(), Completion { label: name.clone(), kind: CompletionKind::FieldInit, detail, def: info.field_spans.get(i).copied() }));
            }
            out.sort_by_key(|(has_default, _)| *has_default);
            self.completion = Some(out.into_iter().map(|(_, c)| c).collect());
            return err(span, "completion");
        }
        let mut values: Vec<Option<Val>> = vec![None; decl_fields.len()];
        for (name, value) in fields {
            let Some(i) = decl_fields.iter().position(|f| f.0 == name.name) else {
                return err(name.span, format!("`{}` has no field `{}`", self.ty_name(ty), name.name));
            };
            if values[i].is_some() {
                return err(name.span, format!("field `{}` is given twice", name.name));
            }
            let v = self.expr(value, env, cx, Some(decl_fields[i].1))?;
            let v = self.coerce(v, decl_fields[i].1, value.span)?;
            let v = if cx.comp { v } else { self.stabilize(v, cx) };
            values[i] = Some(v);
        }
        // Fields left out take their declared defaults (Question 109), which
        // are compile-time values evaluated in the struct's own scope.
        let defaults = self.structs[sid as usize].field_defaults.clone();
        let senv = self.structs[sid as usize].env.clone();
        for (i, slot) in values.iter_mut().enumerate() {
            if let (None, Some(Some(d)), Some(senv)) = (&slot, defaults.get(i), &senv) {
                let v = self.expr(d, senv, &mut Cx::comp(), Some(decl_fields[i].1))?;
                *slot = Some(self.coerce(v, decl_fields[i].1, d.span)?);
            }
        }
        let missing: Vec<_> = decl_fields.iter().zip(&values).filter(|(_, v)| v.is_none()).map(|(f, _)| f.0.clone()).collect();
        if !missing.is_empty() {
            return err(span, format!("missing field(s) {} in `{}`", missing.join(", "), self.ty_name(ty)));
        }
        Ok(Val::Struct(ty, Rc::new(values.into_iter().map(Option::unwrap).collect())))
    }

    fn construct_variant(&mut self, ty: Ty, idx: usize, payload: Option<&Expr>, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let Ty::Union(uid) = ty else { unreachable!() };
        let (name, pty) = self.unions[uid as usize].variants[idx].clone();
        match (pty, payload) {
            (None, None) => Ok(Val::Union(ty, idx, None)),
            (Some(pty), Some(p)) => {
                let v = self.expr(p, env, cx, Some(pty))?;
                let v = self.coerce(v, pty, p.span)?;
                if v.is_runtime() {
                    // Checks that the union has a DiamondFire representation.
                    self.leaf_types_at(ty, p.span)?;
                }
                Ok(Val::Union(ty, idx, Some(Box::new(v))))
            }
            (None, Some(_)) => err(span, format!("alternative `{name}` has no payload")),
            (Some(_), None) => err(span, format!("alternative `{name}` needs a payload")),
        }
    }

    fn make_struct(&mut self, decl: &Rc<StructDecl>, env: &Env) -> R<Val> {
        let sid = self.structs.len() as u32;
        let senv = env.ns_child(sid);
        senv.define("Self", Binding::Val(Val::Type(Ty::Struct(sid))));
        let mut decls = IndexMap::new();
        for item in &decl.decls {
            let ident = item.name().clone();
            if decls.insert(ident.name.clone(), item.clone()).is_some() {
                return err(ident.span, format!("`{}` is declared twice", ident.name));
            }
            if let Some(d) = shadows_builtin_type(&ident) {
                return Err(d.into());
            }
        }
        for d in &decl.impls {
            self.pending_impls.push_back(PendingImpl { decl: d.clone(), env: senv.clone(), self_ty: Some(Ty::Struct(sid)) });
        }
        self.structs.push(StructInfo {
            name: "<anonymous struct>".into(),
            named: false,
            fields: Vec::new(),
            field_spans: decl.fields.iter().map(|f| f.0.span).collect(),
            field_defaults: decl.defaults.clone(),
            decls,
            cache: HashMap::new(),
            env: Some(senv.clone()),
            is_file: false,
            file: Some(decl.span.file),
        });
        let mut fields = Vec::new();
        for (name, ty_expr) in &decl.fields {
            if fields.iter().any(|(n, _): &(String, Ty)| *n == name.name) {
                return err(name.span, format!("field `{}` is declared twice", name.name));
            }
            if self.structs[sid as usize].decls.contains_key(&name.name) {
                return err(name.span, format!("`{}` is both a field and a declaration", name.name));
            }
            let ty = self.eval_type(ty_expr, &senv)?;
            if ty == Ty::Struct(sid) {
                return err(ty_expr.span, "a struct cannot contain itself by value");
            }
            fields.push((name.name.clone(), ty));
        }
        self.structs[sid as usize].fields = fields.clone();
        // A default must be a compile-time value of the field's type.
        for (i, d) in decl.defaults.iter().enumerate() {
            if let Some(d) = d {
                let v = self.expr(d, &senv, &mut Cx::comp(), Some(fields[i].1))?;
                let v = self.coerce(v, fields[i].1, d.span)?;
                if v.is_runtime() && !v.is_constant_item() {
                    return err(d.span, "a field's default must be known at compile time");
                }
            }
        }
        Ok(Val::Type(Ty::Struct(sid)))
    }

    fn make_union(&mut self, decl: &Rc<UnionDecl>, env: &Env) -> R<Val> {
        let mut variants = Vec::new();
        for (name, payload) in &decl.variants {
            if variants.iter().any(|(n, _): &(String, Option<Ty>)| *n == name.name) {
                return err(name.span, format!("alternative `{}` is declared twice", name.name));
            }
            let ty = match payload {
                Some(p) => Some(self.eval_type(p, env)?),
                None => None,
            };
            variants.push((name.name.clone(), ty));
        }
        self.unions.push(UnionInfo { name: "<anonymous union>".into(), named: false, option: false, file: Some(decl.span.file), variants, codes: None });
        Ok(Val::Type(Ty::Union(self.unions.len() as u32 - 1)))
    }

    /// `enum T { ... }`: a union without payloads whose runtime value is the
    /// option's value (Question 108), so it needs a `T` DiamondFire stores.
    fn make_enum(&mut self, decl: &Rc<EnumDecl>, env: &Env) -> R<Val> {
        let base = self.eval_type(&decl.base, env)?;
        if !matches!(base, Ty::DfString | Ty::DfNum) {
            return err(decl.base.span, format!(
                "an enum's values must be `DfString` or `DfNum` for now, not `{}`",
                self.ty_name(base)
            ));
        }
        let mut variants = Vec::new();
        let mut codes: Vec<DfItem> = Vec::new();
        for (name, value) in &decl.options {
            if variants.iter().any(|(n, _): &(String, Option<Ty>)| *n == name.name) {
                return err(name.span, format!("option `{}` is declared twice", name.name));
            }
            let v = self.expr(value, env, &mut Cx::comp(), Some(base))?;
            let code = match (base, v) {
                (Ty::DfString, Val::Str(s)) => DfItem::Txt(s.to_string()),
                (Ty::DfNum, Val::Int(n)) => DfItem::Num(n.to_string()),
                (Ty::DfNum, Val::Float(f)) => DfItem::Num(f.to_string()),
                (_, Val::Rt(t, Opd::Item { item: item @ (DfItem::Txt(_) | DfItem::Num(_)), .. })) if t == base => item,
                (_, other) => {
                    let t = self.ty_of(&other);
                    return err(value.span, format!("an option's value must be a `{}` constant, found `{}`", self.ty_name(base), self.ty_name(t)));
                }
            };
            // Stored values identify options, so they must differ (Question 108).
            if let Some(i) = codes.iter().position(|c| *c == code) {
                return err(value.span, format!("`{}` has the same value as `{}`; an enum's values identify its options, so they must differ", name.name, variants[i].0));
            }
            variants.push((name.name.clone(), None));
            codes.push(code);
        }
        if variants.is_empty() {
            return err(decl.span, "an enum needs at least one option");
        }
        self.unions.push(UnionInfo { name: "<anonymous enum>".into(), named: false, option: false, file: Some(decl.span.file), variants, codes: Some((base, codes)) });
        Ok(Val::Type(Ty::Union(self.unions.len() as u32 - 1)))
    }

    /// An enum type's value type and option values.
    fn enum_codes(&self, ty: Ty) -> Option<(Ty, Vec<DfItem>)> {
        let Ty::Union(uid) = ty else { return None };
        self.unions[uid as usize].codes.clone()
    }

    /// The stored value of an enum value, as a value of its value type.
    fn enum_value(&mut self, v: Val, span: Span) -> R<Val> {
        match v {
            Val::Union(ty, idx, None) if let Some((base, codes)) = self.enum_codes(ty) => Ok(Val::rt(base, codes[idx].clone(), false)),
            Val::RtUnion(ty, leaves) if self.enum_codes(ty).is_some() => Ok(leaves[0].clone()),
            other => {
                let t = self.ty_of(&other);
                err(span, format!("`{}` is not an enum", self.ty_name(t)))
            }
        }
    }

    // ---- operators ---------------------------------------------------------

    fn unary(&mut self, op: UnOp, x: &Expr, env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        let v = self.expr(x, env, cx, want)?;
        if op == UnOp::Neg && traits::is_user_ty(self.ty_of(&v)) {
            return self.trait_neg(v, cx, span);
        }
        match (op, v) {
            (UnOp::Neg, Val::Int(n)) => Ok(Val::Int(-n)),
            (UnOp::Neg, Val::Float(f)) => Ok(Val::Float(-f)),
            (UnOp::Neg, Val::Rt(Ty::DfNum, Opd::Item { item: DfItem::Num(n), .. })) => {
                let negated = n.strip_prefix('-').map(str::to_owned).unwrap_or_else(|| format!("-{n}"));
                Ok(Val::rt(Ty::DfNum, DfItem::Num(negated), false))
            }
            (UnOp::Neg, v @ Val::Rt(Ty::DfNum, _)) => {
                let (item, _, _) = self.item_of(v, cx, span)?;
                let t = DfItem::line(cx.temp());
                cx.action(set_var("-", vec![t.clone(), DfItem::Num("0".into()), item]));
                Ok(Val::rt(Ty::DfNum, t, false))
            }
            (UnOp::Not, Val::Bool(b)) => Ok(Val::Bool(!b)),
            (UnOp::Not, v @ Val::Rt(Ty::Bool, _)) => {
                let mut c = self.to_cond(v, cx, span)?;
                c.negated = !c.negated;
                Ok(Val::Rt(Ty::Bool, Opd::Cond(Box::new(c))))
            }
            (op, v) => {
                let t = self.ty_of(&v);
                err(span, format!("cannot apply `{}` to `{}`", if op == UnOp::Neg { "-" } else { "!" }, self.ty_name(t)))
            }
        }
    }

    fn binary(&mut self, op: BinOp, l: &Expr, r: &Expr, env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        if matches!(op, BinOp::And | BinOp::Or) {
            return self.logical(op, l, r, env, cx, span);
        }
        let operand_want = if op.is_comparison() { None } else { want };
        let mut lv = self.expr(l, env, cx, operand_want)?;
        let lt = self.ty_of(&lv);
        let rwant = if matches!(lt, Ty::I32 | Ty::F64) && is_num_literal(l) { operand_want } else { Some(lt) };
        let rv = self.expr(r, env, cx, rwant)?;
        let mut rv = rv;
        if self.ty_of(&rv) == Ty::DfNum && is_num_literal(l) && matches!(lt, Ty::I32 | Ty::F64) {
            lv = self.expr(l, env, cx, Some(Ty::DfNum))?;
        }
        // Next to a user type, a number literal is a `DfNum` (`big * 2`, `2 * big`).
        if traits::is_user_ty(self.ty_of(&lv)) && is_num_literal(r) {
            rv = self.expr(r, env, cx, Some(Ty::DfNum))?;
        }
        if traits::is_user_ty(self.ty_of(&rv)) && is_num_literal(l) {
            lv = self.expr(l, env, cx, Some(Ty::DfNum))?;
        }
        let (lt, rt) = (self.ty_of(&lv), self.ty_of(&rv));
        self.binary_vals(op, lv, rv, cx, span).map_err(|c| match c {
            // Offer `@num(...)` around the ordinary number (Question 036).
            Ctrl::Err(mut d) if d.message.starts_with("mismatched operand types") => {
                let side = match (lt, rt) {
                    (Ty::DfNum, Ty::I32 | Ty::F64) => Some(r),
                    (Ty::I32 | Ty::F64, Ty::DfNum) => Some(l),
                    _ => None,
                };
                if let Some(e) = side {
                    let text = &self.sources.get(e.span.file).text[e.span.lo as usize..e.span.hi as usize];
                    d = d.fix("Convert with `@num(...)`", e.span, format!("@num({text})"));
                }
                Ctrl::Err(d)
            }
            c => c,
        })
    }

    fn binary_vals(&mut self, op: BinOp, lv: Val, rv: Val, cx: &mut Cx, span: Span) -> R<Val> {
        let (lt, rt) = (self.ty_of(&lv), self.ty_of(&rv));
        // Enums compare by option: their stored values (Question 108).
        if lt == rt && self.enum_codes(lt).is_some() && op_is_equality(op) {
            if let (Val::Union(_, a, _), Val::Union(_, b, _)) = (&lv, &rv) {
                return Ok(Val::Bool((a == b) == (op == BinOp::Eq)));
            }
            let a = self.enum_value(lv, span)?;
            let b = self.enum_value(rv, span)?;
            let (a, _, _) = self.item_of(a, cx, span)?;
            let (b, _, _) = self.item_of(b, cx, span)?;
            let action = if op == BinOp::Eq { "=" } else { "!=" };
            return Ok(Val::Rt(Ty::Bool, Opd::Cond(Box::new(Action::new("if_var", action).with_args(vec![a, b])))));
        }
        if traits::is_user_ty(lt) || traits::is_user_ty(rt) {
            return self.trait_binary(op, lv, rv, cx, span);
        }
        // Compile-time folding: exact for integers (Question 039).
        match (&lv, &rv) {
            (Val::Int(a), Val::Int(b)) => {
                return Ok(match op {
                    BinOp::Add => Val::Int(a + b),
                    BinOp::Sub => Val::Int(a - b),
                    BinOp::Mul => Val::Int(a * b),
                    BinOp::Div | BinOp::Rem if *b == BigInt::from(0) => return err(span, "division by zero"),
                    BinOp::Div => Val::Int(a / b),
                    BinOp::Rem => Val::Int(a % b),
                    BinOp::Eq => Val::Bool(a == b),
                    BinOp::Ne => Val::Bool(a != b),
                    BinOp::Lt => Val::Bool(a < b),
                    BinOp::Le => Val::Bool(a <= b),
                    BinOp::Gt => Val::Bool(a > b),
                    BinOp::Ge => Val::Bool(a >= b),
                    BinOp::And | BinOp::Or => unreachable!(),
                });
            }
            (Val::Float(a), Val::Float(b)) => {
                return Ok(match op {
                    BinOp::Add => Val::Float(a + b),
                    BinOp::Sub => Val::Float(a - b),
                    BinOp::Mul => Val::Float(a * b),
                    BinOp::Div => Val::Float(a / b),
                    BinOp::Rem => Val::Float(a % b),
                    BinOp::Eq => Val::Bool(a == b),
                    BinOp::Ne => Val::Bool(a != b),
                    BinOp::Lt => Val::Bool(a < b),
                    BinOp::Le => Val::Bool(a <= b),
                    BinOp::Gt => Val::Bool(a > b),
                    BinOp::Ge => Val::Bool(a >= b),
                    BinOp::And | BinOp::Or => unreachable!(),
                });
            }
            (Val::Str(a), Val::Str(b)) => {
                return match op {
                    BinOp::Add => Ok(Val::Str(format!("{a}{b}").into())),
                    BinOp::Eq => Ok(Val::Bool(a == b)),
                    BinOp::Ne => Ok(Val::Bool(a != b)),
                    _ => err(span, format!("cannot apply `{}` to `str`", op.symbol())),
                };
            }
            (Val::List(t @ Ty::List(_), a), Val::List(u, b)) if op == BinOp::Add && t == u => {
                let mut items = (**a).clone();
                items.extend(b.iter().cloned());
                return Ok(Val::List(*t, Rc::new(items)));
            }
            (Val::Bool(a), Val::Bool(b)) if matches!(op, BinOp::Eq | BinOp::Ne) => {
                return Ok(Val::Bool((a == b) == (op == BinOp::Eq)));
            }
            _ => {}
        }
        if lt != rt {
            let mut d = Diag::error(span, format!("mismatched operand types `{}` and `{}` for `{}`", self.ty_name(lt), self.ty_name(rt), op.symbol()));
            if matches!((lt, rt), (Ty::DfNum, Ty::I32 | Ty::F64) | (Ty::I32 | Ty::F64, Ty::DfNum)) {
                d = d.note("ordinary and DiamondFire numbers convert explicitly with `df.num(...)` (Question 036)");
            }
            return Err(Ctrl::Err(d));
        }
        if cx.comp {
            return err(span, format!("`{}` on `{}` runs on DiamondFire, not during compilation", op.symbol(), self.ty_name(lt)));
        }
        // Whole-number constants (such as an index plus 1) fold: exact, as
        // DiamondFire computes them, while far below its limits.
        if lt == Ty::DfNum
            && let (Val::Rt(_, Opd::Item { item: DfItem::Num(a), .. }), Val::Rt(_, Opd::Item { item: DfItem::Num(b), .. })) = (&lv, &rv)
            && let (Ok(a), Ok(b)) = (a.parse::<i64>(), b.parse::<i64>())
            && a.abs() < 1 << 40
            && b.abs() < 1 << 40
        {
            let num = |n: i64| Ok(Val::rt(Ty::DfNum, DfItem::Num(n.to_string()), false));
            match op {
                BinOp::Add => return num(a + b),
                BinOp::Sub => return num(a - b),
                BinOp::Eq => return Ok(Val::Bool(a == b)),
                BinOp::Ne => return Ok(Val::Bool(a != b)),
                BinOp::Lt => return Ok(Val::Bool(a < b)),
                BinOp::Le => return Ok(Val::Bool(a <= b)),
                BinOp::Gt => return Ok(Val::Bool(a > b)),
                BinOp::Ge => return Ok(Val::Bool(a >= b)),
                _ => {}
            }
        }
        if op.is_comparison() {
            let action = match op {
                BinOp::Eq => "=",
                BinOp::Ne => "!=",
                BinOp::Lt => "<",
                BinOp::Le => "<=",
                BinOp::Gt => ">",
                BinOp::Ge => ">=",
                _ => unreachable!(),
            };
            if !op_is_equality(op) && lt != Ty::DfNum {
                return err(span, format!("`{}` needs `DfNum` operands, found `{}`", op.symbol(), self.ty_name(lt)));
            }
            if lt.df_kind().is_none() {
                return err(span, format!("cannot compare `{}` values at runtime", self.ty_name(lt)));
            }
            let (a, _, _) = self.item_of(lv, cx, span)?;
            let (b, _, _) = self.item_of(rv, cx, span)?;
            return Ok(Val::Rt(Ty::Bool, Opd::Cond(Box::new(Action::new("if_var", action).with_args(vec![a, b])))));
        }
        if lt != Ty::DfNum {
            return err(span, format!("cannot apply `{}` to `{}` at runtime", op.symbol(), self.ty_name(lt)));
        }
        let (a, _, _) = self.item_of(lv, cx, span)?;
        let (b, _, _) = self.item_of(rv, cx, span)?;
        let t = DfItem::line(cx.temp());
        let action = match op {
            BinOp::Add => set_var("+", vec![t.clone(), a, b]),
            BinOp::Sub => set_var("-", vec![t.clone(), a, b]),
            BinOp::Mul => set_var("x", vec![t.clone(), a, b]),
            BinOp::Div => set_var("/", vec![t.clone(), a, b]).default_tags(),
            BinOp::Rem => set_var("%", vec![t.clone(), a, b]).default_tags(),
            _ => unreachable!(),
        };
        cx.action(action);
        Ok(Val::rt(Ty::DfNum, t, false))
    }

    fn logical(&mut self, op: BinOp, l: &Expr, r: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let lv = self.expr(l, env, cx, Some(Ty::Bool))?;
        let lv = self.coerce(lv, Ty::Bool, l.span)?;
        if let Val::Bool(b) = lv {
            // Short-circuit during compilation.
            if (op == BinOp::And) != b {
                return Ok(Val::Bool(b));
            }
            let rv = self.expr(r, env, cx, Some(Ty::Bool))?;
            return self.coerce(rv, Ty::Bool, r.span);
        }
        // Runtime `a && b`: t = 0; if a { if b { t = 1 } }
        // Runtime `a || b`: t = 1; if !a { if !b { t = 0 } }
        let result = DfItem::line(cx.temp());
        let (start, flipped) = if op == BinOp::Or { ("1", "0") } else { ("0", "1") };
        cx.action(set_var("=", vec![result.clone(), DfItem::Num(start.into())]));
        let mut cond = self.to_cond(lv, cx, l.span)?;
        if op == BinOp::Or {
            cond.negated = !cond.negated;
        }
        cx.push();
        cx.rt_depth += 1;
        let rv = self.expr(r, env, cx, Some(Ty::Bool));
        cx.rt_depth -= 1;
        let rv = self.coerce(rv?, Ty::Bool, r.span)?;
        match rv {
            Val::Bool(b) => {
                if b == (op == BinOp::And) {
                    cx.action(set_var("=", vec![result.clone(), DfItem::Num(flipped.into())]));
                }
            }
            rv => {
                let mut rcond = self.to_cond(rv, cx, span)?;
                if op == BinOp::Or {
                    rcond.negated = !rcond.negated;
                }
                let set = Op::Action(set_var("=", vec![result.clone(), DfItem::Num(flipped.into())]));
                cx.emit(Op::If { cond: rcond, then: vec![set], otherwise: None });
            }
        }
        let then = cx.pop();
        cx.emit(Op::If { cond, then, otherwise: None });
        Ok(Val::rt(Ty::Bool, result, false))
    }

    // ---- control flow ------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn if_expr(&mut self, cond: &Expr, then: &Block, otherwise: Option<&Expr>, comp: bool, env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        if comp {
            // `@if`: only the selected branch is resolved and checked (Question 018).
            let mut ccx = Cx { comp: true, ..Cx::comp() };
            let c = self.expr(cond, env, &mut ccx, Some(Ty::Bool)).map_err(|c| stray(c, span))?;
            let Val::Bool(b) = c else {
                return err(cond.span, "`@if` needs a condition known at compile time");
            };
            return if b {
                self.block(then, env, cx, want)
            } else if let Some(o) = otherwise {
                self.expr(o, env, cx, want)
            } else {
                Ok(Val::Unit)
            };
        }
        let c = self.expr(cond, env, cx, Some(Ty::Bool))?;
        let c = self.coerce(c, Ty::Bool, cond.span)?;
        if let Val::Bool(b) = c {
            let v = if b {
                self.block(then, env, cx, want)?
            } else if let Some(o) = otherwise {
                self.expr(o, env, cx, want)?
            } else {
                Val::Unit
            };
            if otherwise.is_none() && !matches!(self.ty_of(&v), Ty::Unit | Ty::Never) {
                return err(span, "an `if` without `else` must produce unit (Question 008)");
            }
            return Ok(v);
        }
        if cx.comp {
            return err(cond.span, "this condition is not known at compile time");
        }
        let action = self.to_cond(c, cx, cond.span)?;
        cx.rt_depth += 1;
        let result = self.rt_if(action, then, otherwise, env, cx, want, span);
        cx.rt_depth -= 1;
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn rt_if(&mut self, cond: Action, then: &Block, otherwise: Option<&Expr>, env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        cx.push();
        let tv = self.block(then, env, cx, want)?;
        // A compile-time `str` chosen by a runtime condition becomes DfString.
        let tv = if self.ty_of(&tv) == Ty::Str { self.coerce(tv, Ty::DfString, span)? } else { tv };
        let tty = self.ty_of(&tv);
        let mut slots: Option<(Val, Ty)> = None;
        if !matches!(tty, Ty::Unit | Ty::Never) {
            if otherwise.is_none() {
                cx.pop();
                return err(span, "an `if` without `else` must produce unit (Question 008)");
            }
            let place = self.make_vars(tty, "if", cx, span, false)?;
            self.assign_leaves(&place, tv, tty, cx, span)?;
            slots = Some((place, tty));
        }
        let then_ops = cx.pop();
        let mut else_ops = None;
        let mut ety = if otherwise.is_some() { Ty::Never } else { Ty::Unit };
        if let Some(o) = otherwise {
            cx.push();
            let ev = self.expr(o, env, cx, want.or(slots.as_ref().map(|s| s.1)))?;
            let ev = if self.ty_of(&ev) == Ty::Str { self.coerce(ev, Ty::DfString, o.span)? } else { ev };
            ety = self.ty_of(&ev);
            match &slots {
                Some((place, ty)) => {
                    let ev = self.coerce(ev, *ty, o.span)?;
                    if ety != Ty::Never {
                        self.assign_leaves(place, ev, *ty, cx, span)?;
                    }
                }
                None if !matches!(ety, Ty::Unit | Ty::Never) => {
                    if tty == Ty::Unit {
                        cx.pop();
                        return err(o.span, format!("`if` branches disagree: unit and `{}`", self.ty_name(ety)));
                    }
                    let place = self.make_vars(ety, "if", cx, span, false)?;
                    self.assign_leaves(&place, ev, ety, cx, span)?;
                    slots = Some((place, ety));
                }
                None => {}
            }
            else_ops = Some(cx.pop());
        }
        cx.emit(Op::If { cond, then: then_ops, otherwise: else_ops });
        Ok(match slots {
            Some((place, _)) => place,
            None if tty == Ty::Never && ety == Ty::Never => Val::Never,
            None => Val::Unit,
        })
    }

    fn while_expr(&mut self, cond: &Expr, body: &Block, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        if cx.comp {
            let mut iterations = 0u64;
            loop {
                iterations += 1;
                if iterations > 10_000_000 {
                    return err(span, "compile-time loop exceeded 10,000,000 iterations");
                }
                let c = self.expr(cond, env, cx, Some(Ty::Bool))?;
                match c {
                    Val::Bool(false) => break,
                    Val::Bool(true) => {}
                    _ => return err(cond.span, "expected a compile-time `bool`"),
                }
                match self.block(body, env, cx, None) {
                    Ok(_) | Err(Ctrl::Continue) => {}
                    Err(Ctrl::Break(_)) => break,
                    Err(e) => return Err(e),
                }
            }
            return Ok(Val::Unit);
        }
        cx.push();
        cx.loop_depth += 1;
        cx.rt_depth += 1;
        let result = (|| -> R<()> {
            let c = self.expr(cond, env, cx, Some(Ty::Bool))?;
            let c = self.coerce(c, Ty::Bool, cond.span)?;
            match c {
                Val::Bool(true) => {}
                Val::Bool(false) => cx.action(Action::new("control", "StopRepeat")),
                c => {
                    let mut a = self.to_cond(c, cx, cond.span)?;
                    a.negated = !a.negated;
                    cx.emit(Op::If { cond: a, then: vec![Op::Action(Action::new("control", "StopRepeat"))], otherwise: None });
                }
            }
            let v = self.block(body, env, cx, None)?;
            if !matches!(self.ty_of(&v), Ty::Unit | Ty::Never) {
                return err(body.span, "a loop body must produce unit");
            }
            Ok(())
        })();
        cx.loop_depth -= 1;
        cx.rt_depth -= 1;
        let ops = cx.pop();
        result?;
        cx.emit(Op::Repeat { head: Action::new("repeat", "Forever"), body: ops });
        Ok(Val::Unit)
    }

    fn for_expr(&mut self, var: &Ident, iter: &ForIter, body: &Block, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        if cx.comp {
            return self.unrolled_for(var, iter, body, env, cx, span);
        }

        let name = cx.fresh(&var.name);
        let var_item = DfItem::line(name);
        let benv = env.child();
        let mut decode = None;
        let head = match iter {
            ForIter::Range(a, b) => {
                let start = self.expr(a, env, cx, Some(Ty::DfNum))?;
                let start = self.coerce(start, Ty::DfNum, a.span)?;
                let end = self.expr(b, env, cx, Some(Ty::DfNum))?;
                let end = self.coerce(end, Ty::DfNum, b.span)?;
                let (start, _, _) = self.item_of(start, cx, a.span)?;
                // flang ranges exclude the end; DiamondFire's Range includes it.
                let last = match end {
                    Val::Rt(_, Opd::Item { item: DfItem::Num(n), .. }) if n.parse::<f64>().is_ok() => {
                        DfItem::Num(fmt_num(n.parse::<f64>().unwrap() - 1.0))
                    }
                    end => {
                        let (end, _, _) = self.item_of(end, cx, b.span)?;
                        let t = DfItem::line(cx.temp());
                        cx.action(set_var("-", vec![t.clone(), end, DfItem::Num("1".into())]));
                        t
                    }
                };
                benv.define_at(&var.name, Binding::Val(Val::rt(Ty::DfNum, var_item.clone(), false)), var.span);
                exact_action("repeat", "Range").with_args(vec![var_item.clone(), start, last])
            }
            ForIter::Expr(e) => {
                let list = self.expr(e, env, cx, None)?;
                if let Ty::List(_) = self.ty_of(&list) {
                    return Err(Ctrl::Err(
                        Diag::error(e.span, "this is a compile-time list; write `@for` to generate the body once per element")
                            .note("Question 102: a loop over compile-time data is unrolled with `@for`"),
                    ));
                }
                let Ty::DfList(i) = self.ty_of(&list) else {
                    let t = self.ty_of(&list);
                    return err(e.span, format!("cannot iterate over `{}` at runtime; use a range or a DfList", self.ty_name(t)));
                };
                let elem = self.lists[i as usize];
                let stored = self.elem_ty(elem, e.span)?;
                let list = self.stabilize(list, cx);
                let (mut list_item, _, _) = self.item_of(list, cx, e.span)?;
                if !list_item.is_var() {
                    let t = DfItem::line(cx.temp());
                    cx.action(set_var("=", vec![t.clone(), list_item]));
                    list_item = t;
                }
                // Read in the body: a struct element is a dictionary (Question 085).
                decode = Some((elem, stored));
                exact_action("repeat", "ForEach").with_args(vec![var_item.clone(), list_item])
            }
        };
        cx.push();
        if let (Some((elem, stored)), ForIter::Expr(e)) = (decode, iter) {
            let value = self.elem_decode(Val::rt(stored, var_item.clone(), false), elem, cx, e.span);
            let value = match value {
                Ok(v) => v,
                Err(c) => {
                    cx.pop();
                    return Err(c);
                }
            };
            benv.define_at(&var.name, Binding::Val(value), var.span);
        }
        cx.loop_depth += 1;
        cx.rt_depth += 1;
        let v = self.block(body, &benv, cx, None);
        cx.loop_depth -= 1;
        cx.rt_depth -= 1;
        let ops = cx.pop();
        let v = v?;
        if !matches!(self.ty_of(&v), Ty::Unit | Ty::Never) {
            return err(body.span, "a loop body must produce unit");
        }
        cx.emit(Op::Repeat { head, body: ops });
        Ok(Val::Unit)
    }

    fn match_expr(&mut self, scrutinee: &Expr, arms: &[MatchArm], env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        let v = self.expr(scrutinee, env, cx, None)?;
        let ty = self.ty_of(&v);
        if v.is_runtime() && !matches!(ty, Ty::Union(_)) {
            // `.Name` arms on plain text or a number: the value most likely
            // should have an enum type with those options (Question 108).
            let first = arms.iter().find_map(|a| match &a.pattern {
                Pattern::Variant { name, .. } => Some(name.name.clone()),
                _ => None,
            });
            if let Some(opt) = first {
                // Declarations are evaluated lazily, so search their source.
                let enums: Vec<String> = self
                    .structs
                    .iter()
                    .flat_map(|info| info.decls.iter())
                    .filter_map(|(n, Item::Comp { value, .. })| match &value.kind {
                        ExprKind::EnumType(d) if d.options.iter().any(|(o, _)| o.name == opt) => Some(n.clone()),
                        _ => None,
                    })
                    .collect();
                let mut d = Diag::error(scrutinee.span, format!("this is a `{}`, which has no options to match `.{opt}` against", self.ty_name(ty)));
                d = match enums.first() {
                    Some(e) => d.note(format!(
                        "give it the enum type `{e}` (for a parameter, `name: {e}`), or check raw text with `{e}.from(...)`, which returns an `Option({e})`"
                    )),
                    None => d.note("`.Name` patterns match enum and union values"),
                };
                return Err(Ctrl::Err(d));
            }
            return err(scrutinee.span, "`match` on runtime values other than unions is not lowered to DiamondFire yet");
        }
        if let Ty::Union(uid) = ty {
            let variants = self.unions[uid as usize].variants.clone();
            let mut covered = vec![false; variants.len()];
            let mut wildcard = false;
            for arm in arms {
                match &arm.pattern {
                    Pattern::Variant { name, binding } => {
                        let Some(i) = variants.iter().position(|v| v.0 == name.name) else {
                            let what = if self.unions[uid as usize].codes.is_some() { "option" } else { "alternative" };
                            return err(name.span, format!("`{}` has no {what} `{}`", self.ty_name(ty), name.name));
                        };
                        if binding.is_some() && variants[i].1.is_none() {
                            return err(name.span, format!("alternative `{}` has no payload to bind", name.name));
                        }
                        covered[i] = true;
                    }
                    Pattern::Wildcard(_) => wildcard = true,
                    Pattern::Literal(e) => return err(e.span, "literal patterns cannot match a union"),
                }
            }
            if !wildcard && covered.iter().any(|c| !c) {
                let missing: Vec<_> = variants.iter().zip(&covered).filter(|(_, c)| !**c).map(|(v, _)| format!(".{}", v.0)).collect();
                return err(span, format!("non-exhaustive match: missing {}", missing.join(", ")));
            }
        }
        if let Val::RtUnion(..) = v {
            if cx.comp {
                return err(scrutinee.span, "this value is only known at runtime, so it cannot be matched during compilation");
            }
            let v = self.stabilize(v, cx);
            cx.rt_depth += 1;
            let mut out = RtMatch { slots: None, unit: false, valued: false };
            let r = self.rt_match_arm(&v, arms, 0, env, cx, want, &mut out, span);
            cx.rt_depth -= 1;
            r?;
            return Ok(match out.slots {
                Some((place, _)) => place,
                None if out.unit => Val::Unit,
                None => Val::Never,
            });
        }
        for arm in arms {
            let aenv = env.child();
            let hit = match &arm.pattern {
                Pattern::Wildcard(_) => true,
                Pattern::Variant { name, binding } => match &v {
                    Val::Union(Ty::Union(uid), i, payload) => {
                        let hit = self.unions[*uid as usize].variants[*i].0 == name.name;
                        if hit
                            && let (Some(b), Some(p)) = (binding, payload) {
                                aenv.define_at(&b.name, Binding::Val((**p).clone()), b.span);
                            }
                        hit
                    }
                    _ => return err(name.span, format!("cannot match `{}` against an alternative", self.ty_name(ty))),
                },
                Pattern::Literal(e) => {
                    let pv = self.expr(e, env, &mut Cx::comp(), Some(ty)).map_err(|c| stray(c, e.span))?;
                    self.key(&pv) == self.key(&v)
                }
            };
            if hit {
                return self.expr(&arm.body, &aenv, cx, want);
            }
        }
        err(span, format!("no match arm matches {}", self.display(&v)))
    }

    /// Lowers arms `k..` of a runtime `match` into a chain of `if` blocks; the
    /// last reachable arm needs no test, because the match is exhaustive.
    #[allow(clippy::too_many_arguments)]
    fn rt_match_arm(&mut self, v: &Val, arms: &[MatchArm], k: usize, env: &Env, cx: &mut Cx, want: Option<Ty>, out: &mut RtMatch, span: Span) -> R<()> {
        let Val::RtUnion(ty @ Ty::Union(uid), leaves) = v else { unreachable!() };
        let (ty, uid) = (*ty, *uid);
        let arm = &arms[k];
        let pattern = match &arm.pattern {
            Pattern::Variant { name, binding } => {
                let idx = self.unions[uid as usize].variants.iter().position(|a| a.0 == name.name).unwrap();
                Some((idx, binding.clone()))
            }
            _ => None,
        };
        let flat = self.flat_width(ty).is_some();
        let cond = match pattern {
            Some((idx, _)) if k + 1 < arms.len() => {
                let code = self.item_of(leaves[0].clone(), cx, span)?.0;
                Some(if let Some((_, codes)) = self.enum_codes(ty) {
                    Action::new("if_var", "=").with_args(vec![code, codes[idx].clone()])
                } else if flat {
                    let (start, width) = self.flat_range(uid, idx);
                    if width == 1 {
                        Action::new("if_var", "=").with_args(vec![code, DfItem::Num(start.to_string())])
                    } else {
                        Action::new("if_var", "InRange").with_args(vec![code, DfItem::Num(start.to_string()), DfItem::Num((start + width - 1).to_string())])
                    }
                } else {
                    Action::new("if_var", "=").with_args(vec![code, DfItem::Num(idx.to_string())])
                })
            }
            _ => None,
        };
        if cond.is_some() {
            cx.push();
        }
        let aenv = env.child();
        if let Some((idx, Some(b))) = &pattern {
            let payload = self.union_payload(v, *idx, cx, span)?;
            aenv.define_at(&b.name, Binding::Val(payload), b.span);
        }
        let bv = self.expr(&arm.body, &aenv, cx, want.or(out.slots.as_ref().map(|s| s.1)))?;
        let bv = if self.ty_of(&bv) == Ty::Str { self.coerce(bv, Ty::DfString, arm.body.span)? } else { bv };
        match self.ty_of(&bv) {
            Ty::Never => {}
            Ty::Unit => {
                if out.valued {
                    return err(arm.body.span, "`match` arms disagree: this arm produces unit, an earlier one a value");
                }
                out.unit = true;
            }
            t => {
                if out.unit {
                    return err(arm.body.span, format!("`match` arms disagree: this arm produces `{}`, an earlier one unit", self.ty_name(t)));
                }
                out.valued = true;
                match out.slots.clone() {
                    Some((place, pty)) => {
                        let bv = self.coerce(bv, pty, arm.body.span)?;
                        self.assign_leaves(&place, bv, pty, cx, span)?;
                    }
                    None => {
                        let place = self.make_vars(t, "match", cx, span, false)?;
                        self.assign_leaves(&place, bv, t, cx, span)?;
                        out.slots = Some((place, t));
                    }
                }
            }
        }
        if let Some(cond) = cond {
            let then = cx.pop();
            cx.push();
            self.rt_match_arm(v, arms, k + 1, env, cx, want, out, span)?;
            let otherwise = cx.pop();
            cx.emit(Op::If { cond, then, otherwise: (!otherwise.is_empty()).then_some(otherwise) });
        }
        Ok(())
    }

    /// The payload of alternative `idx` of a runtime union value, assuming it
    /// is the active one.
    fn union_payload(&mut self, v: &Val, idx: usize, cx: &mut Cx, span: Span) -> R<Val> {
        let Val::RtUnion(ty @ Ty::Union(uid), leaves) = v else { unreachable!() };
        let (ty, uid) = (*ty, *uid);
        let p = self.unions[uid as usize].variants[idx].1.expect("payload alternative");
        Ok(if self.flat_width(ty).is_some() {
            let (start, _) = self.flat_range(uid, idx);
            let code = self.item_of(leaves[0].clone(), cx, span)?.0;
            let inner = if start == 0 {
                code
            } else {
                let t = DfItem::line(cx.temp());
                cx.action(set_var("-", vec![t.clone(), code, DfItem::Num(start.to_string())]));
                t
            };
            Val::RtUnion(p, Rc::new(vec![Val::rt(Ty::DfNum, inner, false)]))
        } else {
            let before: usize = self.unions[uid as usize].variants[..idx].iter().filter_map(|a| a.1).map(|t| self.leaf_count(t)).sum();
            let n = self.leaf_count(p);
            self.rebuild(p, &mut leaves[1 + before..1 + before + n].iter().cloned())
        })
    }

    /// `x?` (Question 097): the `Some` payload of an `Option`, or an early
    /// return of `.None` from the enclosing function, which returns an `Option`.
    fn try_expr(&mut self, x: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let v = self.expr(x, env, cx, None)?;
        let ty = self.ty_of(&v);
        let is_option = |c: &Compiler, t: Ty| matches!(t, Ty::Union(u) if c.unions[u as usize].option);
        if !is_option(self, ty) {
            return err(x.span, format!("`?` needs an `Option(...)` value, found `{}`", self.ty_name(ty)));
        }
        let ret = cx.ret_ty;
        if !is_option(self, ret) || matches!(cx.ret, RetKind::EventRoot) {
            let d = Diag::error(span, format!("`?` returns `.None` from the enclosing function, so that function must return an `Option(...)`; it returns `{}`", self.ty_name(ret)))
                .note("Question 097: `?` is allowed only in functions that return an optional");
            return Err(Ctrl::Err(d));
        }
        if matches!(cx.ret, RetKind::Inline) {
            return err(span, "`?` inside an `inline fn` is not supported yet (it returns early, like `return`)");
        }
        let alt = |c: &Compiler, t: Ty, name: &str| {
            let Ty::Union(u) = t else { unreachable!() };
            c.unions[u as usize].variants.iter().position(|a| a.0 == name).expect("Option alternative")
        };
        let none_ret = Val::Union(ret, alt(self, ret, "None"), None);
        let (none_i, some_i) = (alt(self, ty, "None"), alt(self, ty, "Some"));
        match v {
            Val::Union(_, i, payload) => {
                if i == none_i {
                    self.emit_return(none_ret, cx, span)
                } else {
                    Ok(*payload.expect("Some payload"))
                }
            }
            v @ Val::RtUnion(..) => {
                if cx.comp {
                    return err(x.span, "this value is only known at runtime, so `?` cannot test it during compilation");
                }
                let v = self.stabilize(v, cx);
                let Val::RtUnion(_, leaves) = &v else { unreachable!() };
                let code = self.item_of(leaves[0].clone(), cx, span)?.0;
                let Ty::Union(uid) = ty else { unreachable!() };
                let none_code = if self.flat_width(ty).is_some() { self.flat_range(uid, none_i).0 } else { none_i as u32 };
                let cond = Action::new("if_var", "=").with_args(vec![code, DfItem::Num(none_code.to_string())]);
                cx.push();
                cx.rt_depth += 1;
                let r = self.emit_return(none_ret, cx, span);
                cx.rt_depth -= 1;
                r?;
                let then = cx.pop();
                cx.emit(Op::If { cond, then, otherwise: None });
                self.union_payload(&v, some_i, cx, span)
            }
            _ => unreachable!(),
        }
    }

    fn return_expr(&mut self, value: Option<&Expr>, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let want = cx.ret_ty;
        let v = match value {
            Some(e) => {
                let v = self.expr(e, env, cx, Some(want))?;
                self.coerce(v, want, e.span)?
            }
            None => Val::Unit,
        };
        self.emit_return(v, cx, span)
    }

    /// Leaves the function with `v` (already of the return type).
    fn emit_return(&mut self, v: Val, cx: &mut Cx, span: Span) -> R<Val> {
        let want = cx.ret_ty;
        match cx.ret {
            RetKind::Comp => Err(Ctrl::Return(v)),
            RetKind::Inline => err(span, "`return` inside an `inline fn` is not supported yet; use the body's final expression"),
            RetKind::EventRoot => {
                cx.action(Action::new("control", "End"));
                Ok(Val::Never)
            }
            RetKind::Function => {
                let mut items = Vec::new();
                self.flatten(v, want, &mut items, cx, span)?;
                for (slot, item) in cx.ret_slots.clone().into_iter().zip(items) {
                    cx.action(set_var("=", vec![slot, item]));
                }
                cx.action(Action::new("control", "Return"));
                Ok(Val::Never)
            }
        }
    }

    // ---- strings -----------------------------------------------------------

    fn string(&mut self, parts: &[StrPart], env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        let mut vals = Vec::new();
        for part in parts {
            match part {
                StrPart::Lit(s) => vals.push((Val::Str(s.as_str().into()), span)),
                StrPart::Expr(e) => vals.push((self.expr(e, env, cx, None)?, e.span)),
            }
        }
        let comp = vals.iter().all(|(v, _)| matches!(v, Val::Str(_) | Val::Int(_) | Val::Float(_) | Val::Bool(_)));
        if comp {
            let s: String = vals.iter().map(|(v, _)| self.display(v)).collect();
            let v = Val::Str(s.into());
            return match want {
                Some(t @ (Ty::DfString | Ty::DfStyled)) => self.coerce(v, t, span),
                _ => Ok(v),
            };
        }
        if cx.comp {
            return err(span, "this string mentions runtime values, so it cannot be built during compilation");
        }
        let mut template = String::new();
        let mut volatile = false;
        for (v, vspan) in vals {
            // An enum shows the value it stands for (Question 108).
            let v = match v {
                Val::Union(ty, _, None) | Val::RtUnion(ty, _) if self.enum_codes(ty).is_some() => self.enum_value(v, vspan)?,
                v => v,
            };
            match v {
                Val::Str(_) | Val::Int(_) | Val::Float(_) | Val::Bool(_) => template.push_str(&self.display(&v)),
                Val::Rt(_, Opd::Item { item: DfItem::Txt(t) | DfItem::Comp(t), volatile: vol }) => {
                    template.push_str(&t);
                    volatile |= vol;
                }
                Val::Rt(_, Opd::Item { item: DfItem::Num(n), .. }) => template.push_str(&n),
                Val::Rt(_, Opd::Item { item: DfItem::Var { name, scope: DfScope::Line }, volatile: vol }) => {
                    template.push_str(&format!("%var({name})"));
                    volatile |= vol;
                }
                v @ Val::Rt(..) => {
                    let v = self.stabilize(mark_volatile(v), cx);
                    let (item, _, _) = self.item_of(v, cx, vspan)?;
                    let DfItem::Var { name, .. } = item else { unreachable!() };
                    template.push_str(&format!("%var({name})"));
                }
                other => {
                    let t = self.ty_of(&other);
                    return err(vspan, format!("cannot interpolate a value of type `{}`", self.ty_name(t)));
                }
            }
        }
        Ok(if want == Some(Ty::DfStyled) {
            Val::rt(Ty::DfStyled, DfItem::Comp(template), volatile)
        } else {
            Val::rt(Ty::DfString, DfItem::Txt(template), volatile)
        })
    }

    // ---- calls -------------------------------------------------------------

    fn call_expr(&mut self, callee: &Expr, args: &[Expr], env: &Env, cx: &mut Cx, span: Span, want: Option<Ty>) -> R<Val> {
        if let ExprKind::QualField(base, tr, name) = &callee.kind {
            return self.call_qualified(base, tr, name, args, env, cx, span);
        }
        if let ExprKind::Field(base, name) = &callee.kind {
            let (recv, place) = match self.eval_place(base, env, cx)? {
                Some(v) => (v, true),
                None => (self.expr(base, env, cx, None)?, false),
            };
            if let Val::List(Ty::EnumTable(_), _) = recv {
                return self.table_method(recv, name, args, span);
            }
            if let Val::List(..) = recv {
                return self.clist_method(base, recv, name, args, env, span);
            }
            if !matches!(recv, Val::Type(_)) && self.has_lang_methods(self.ty_of(&recv), name.span)? {
                return self.call_collection_method(recv, base.span, place, name, args, env, cx, span);
            }
            if let Val::Opaque(t, _) = &recv
                && name.name != COMPLETION_SENTINEL
            {
                // Only the bound traits' members (Question 113).
                let t = *t;
                let found = self.witnesses_named(t, &name.name)?;
                if found.is_empty() {
                    return err(name.span, format!("`{}` has no member `{}`: through `impl Trait`, only the traits' members are usable (Question 113)", self.ty_name(t), name.name));
                }
                return self.call_witness(recv, base.span, place, false, found, name, args, env, cx, span);
            }
            if let Some(Ty::Struct(sid)) = Some(self.ty_of(&recv)).filter(|_| !matches!(recv, Val::Type(_))) {
                let is_field = self.structs[sid as usize].fields.iter().any(|f| f.0 == name.name);
                if !is_field && name.name != COMPLETION_SENTINEL && !self.structs[sid as usize].is_file {
                    // Trait witnesses are members too (Question 031).
                    let found = self.witnesses_named(Ty::Struct(sid), &name.name)?;
                    if !found.is_empty() {
                        let inherent = self.structs[sid as usize].decls.contains_key(&name.name);
                        return self.call_witness(recv, base.span, place, inherent, found, name, args, env, cx, span);
                    }
                }
                if !is_field && name.name != COMPLETION_SENTINEL
                    && let Some(item) = self.structs[sid as usize].decls.get(&name.name)
                {
                    self.refs.push((name.span, item.name().span));
                }
                if !is_field && name.name != COMPLETION_SENTINEL
                    && let Val::Func(f) = self.struct_decl(sid, &name.name, name.span)? {
                        return self.call(&f, Some((recv, base.span, place)), args, env, cx, span);
                    }
            }
            let f = self.member(recv, name)?;
            return self.call_value(f, args, env, cx, span, want);
        }
        let f = self.expr(callee, env, cx, None)?;
        self.call_value(f, args, env, cx, span, want)
    }

    fn call_value(&mut self, f: Val, args: &[Expr], env: &Env, cx: &mut Cx, span: Span, _want: Option<Ty>) -> R<Val> {
        match f {
            Val::Func(f) => self.call(&f, None, args, env, cx, span),
            Val::Builtin(name, recv) => self.builtin_method(name, *recv, args, env, cx, span),
            other => {
                let t = self.ty_of(&other);
                err(span, format!("`{}` is not callable", self.ty_name(t)))
            }
        }
    }

    /// `self_arg` is a method's receiver: its value, its span, and whether it
    /// is a mutable place (for `mut self`, Question 098).
    fn call(&mut self, f: &Rc<FuncVal>, self_arg: Option<(Val, Span, bool)>, args: &[Expr], env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let reveal = self.reveal.take();
        let v = self.call_inner(f, self_arg, args, env, cx, span, reveal)?;
        Ok(match reveal {
            Some(r) if r.hide_result && self.ty_of(&v) == r.concrete => Val::Opaque(r.opaque, Box::new(v)),
            _ => v,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn call_inner(&mut self, f: &Rc<FuncVal>, self_arg: Option<(Val, Span, bool)>, args: &[Expr], env: &Env, cx: &mut Cx, span: Span, reveal: Option<Reveal>) -> R<Val> {
        // Taken before the arguments are evaluated, so calls inside them are ordinary.
        let spawn = std::mem::take(&mut self.spawning);
        let decl = f.decl.clone();
        let offset = usize::from(self_arg.is_some());
        if args.len() + offset != decl.params.len() {
            return err(
                span,
                format!("`{}` takes {} argument(s), {} given", f.name(), decl.params.len() - offset.min(decl.params.len()), args.len()),
            );
        }
        let comp_call = decl.comp_only || cx.comp;
        let inline = !comp_call && decl.inline;
        if decl.ret_mut && !inline {
            return err(span, format!("`{}` returns `mut`, which only an `inline fn` called at runtime can (Question 100)", f.name()));
        }
        if spawn && comp_call {
            return err(span, format!("`{}` runs during compilation, so it cannot run as a process", f.name()));
        }
        if spawn && inline {
            return err(span, format!("`{}` is an `inline fn`, which has no code line of its own to run as a process; remove `inline`", f.name()))
                .map_err(|c| match c {
                    Ctrl::Err(d) => Ctrl::Err(d.note("Question 087: `df.spawn` runs an ordinary function as a DiamondFire process")),
                    c => c,
                });
        }
        let fenv = f.env.child();
        let mut vals = Vec::new();
        let mut self_arg = self_arg;
        // `mut` arguments: the variables they are, for the exclusivity check.
        let mut borrowed: Vec<(Vec<String>, Span)> = Vec::new();
        let mut read: Vec<(Val, Span)> = Vec::new();
        for (i, p) in decl.params.iter().enumerate() {
            // `impl Trait` (Question 113): typed from the argument below.
            let bounds = match &p.ty.kind {
                ExprKind::ImplTrait(b) => Some(b),
                _ => None,
            };
            let mut pty = match bounds {
                Some(_) => Ty::Never,
                None => self.eval_type(&p.ty, &fenv)?,
            };
            let want = bounds.is_none().then_some(pty);
            let (v, vspan, place) = if i == 0 && offset == 1 {
                self_arg.take().unwrap()
            } else {
                let a = &args[i - offset];
                match (&a.kind, p.mutable) {
                    (ExprKind::MutArg(inner), true) => {
                        let Some(v) = self.eval_place(inner, env, cx)? else {
                            return err(inner.span, "a `mut` argument must be a variable declared with `let mut`, one of its fields, a `mut` parameter, or a stored value (`handle[key]`) (Questions 098, 100)");
                        };
                        (v, inner.span, true)
                    }
                    (ExprKind::MutArg(_), false) => {
                        return err(a.span, format!("parameter `{}` of `{}` is not `mut`; remove `mut` here", p.name.name, f.name()));
                    }
                    (_, true) => {
                        let at = Span { hi: a.span.lo, ..a.span };
                        return Err(Ctrl::Err(
                            Diag::error(a.span, format!("`{}` may change its parameter `{}`; mark the argument `mut`", f.name(), p.name.name))
                                .note("Question 098: a `mut` argument is marked at the call site")
                                .fix("Mark the argument `mut`", at, "mut "),
                        ));
                    }
                    _ => (self.expr(a, env, cx, want)?, a.span, false),
                }
            };
            // A trait member called through `impl Trait` gets the concrete value.
            let v = match (v, reveal) {
                (Val::Opaque(t, mut inner), Some(r)) if t == r.opaque => {
                    while let Val::Opaque(_, deeper) = *inner {
                        inner = deeper;
                    }
                    *inner
                }
                (v, _) => v,
            };
            if let Some(bounds) = bounds {
                if p.mutable {
                    return err(p.ty.span, "a `mut` parameter of type `impl Trait` is not supported yet (Questions 098, 113)");
                }
                let concrete = self.ty_of(&v);
                pty = self.opaque_param(f, i, bounds, &fenv, concrete, &p.name.name, vspan)?;
            }
            if p.mutable {
                if !place {
                    return Err(Ctrl::Err(
                        Diag::error(vspan, format!("`{}` takes `mut self`, so it needs a variable declared with `let mut`, one of its fields, or a `mut` parameter (Question 098)", f.name()))
                            .note("a stored value is changed in place through its handle: `handle[key].method(...)`, not `handle.get(key)`, which is a copy (Question 100)"),
                    ));
                }
                if comp_call {
                    return err(vspan, format!("`{}` takes a `mut` parameter, which is not supported during compilation yet", f.name()));
                }
                if spawn {
                    return err(vspan, format!("`{}` takes a `mut` parameter; a process cannot change its caller's variables", f.name()));
                }
                let vt = self.ty_of(&v);
                if vt != pty {
                    return err(vspan, format!("`mut` parameter `{}` has type `{}`, but this variable is `{}`", p.name.name, self.ty_name(pty), self.ty_name(vt)));
                }
                let mut names = Vec::new();
                collections::var_names(&v, &mut names);
                borrowed.push((names, vspan));
                if inline {
                    fenv.define_at(&p.name.name, Binding::RtMut { val: v.clone(), ty: pty }, p.name.span);
                }
                vals.push((v, pty, false));
                continue;
            }
            read.push((v.clone(), vspan));
            let v = self.coerce(v, pty, vspan)?;
            if (p.comp || decl.comp_only) && !v.is_comp_known() {
                return err(vspan, format!("parameter `{}` of `{}` needs a value known at compile time", p.name.name, f.name()));
            }
            let v = if inline { self.stabilize(v, cx) } else { v };
            fenv.define_at(&p.name.name, Binding::Val(v.clone()), p.name.span);
            vals.push((v, pty, p.comp));
        }
        // Question 098: while a call may change a variable, nothing else in
        // the call refers to it.
        for (k, (names, at)) in borrowed.iter().enumerate() {
            let mut others: Vec<String> = borrowed[k + 1..].iter().flat_map(|b| b.0.clone()).collect();
            for (v, _) in &read {
                collections::var_names(v, &mut others);
            }
            if names.iter().any(|n| others.contains(n)) {
                return Err(Ctrl::Err(
                    Diag::error(*at, format!("this variable is passed to `{}` as `mut` and also used in another argument", f.name()))
                        .note("Question 098: a `mut` parameter has exclusive access to its variable during the call; copy the value into a `let` first"),
                ));
            }
        }
        let ret_ty = match &decl.ret {
            Some(t) => self.eval_type(t, &fenv)?,
            None => Ty::Unit,
        };
        if comp_call {
            let memo = (ret_ty == Ty::Type).then(|| {
                format!("{:?}({})", f.id(), vals.iter().map(|(v, _, _)| self.key(v)).collect::<Vec<_>>().join(","))
            });
            if let Some(v) = memo.as_ref().and_then(|k| self.type_memo.get(k)) {
                return Ok(v.clone());
            }
            let mut ccx = Cx::comp();
            ccx.ret_ty = ret_ty;
            ccx.rt_depth = 0;
            let body = self.block(&decl.body, &fenv, &mut ccx, Some(ret_ty)).map_err(|c| self.trace(c, f, span));
            let result = match body {
                Ok(_) if contains_return(&decl.body) => return Err(Ctrl::Err(q011(&decl))),
                Ok(v) | Err(Ctrl::Return(v)) => v,
                Err(Ctrl::Err(d)) => return Err(Ctrl::Err(d)),
                Err(_) => return err(span, "`break` or `continue` escaped a function"),
            };
            let result = self.coerce(result, ret_ty, result_span(&decl.body))?;
            if let Some(k) = memo {
                let label = format!(
                    "{}({})",
                    f.name(),
                    vals.iter().map(|(v, _, _)| self.display(v)).collect::<Vec<_>>().join(", ")
                );
                if let Val::Type(Ty::Union(uid)) = &result
                    && self.lang_option == Some(f.id())
                {
                    self.unions[*uid as usize].option = true;
                }
                match &result {
                    Val::Type(Ty::Struct(sid)) if !self.structs[*sid as usize].named => self.structs[*sid as usize].name = label,
                    Val::Type(Ty::Union(uid)) if !self.unions[*uid as usize].named => self.unions[*uid as usize].name = label,
                    _ => {}
                }
                if let Val::Type(t @ (Ty::Struct(_) | Ty::Union(_))) = &result {
                    self.generic_types.entry(*t).or_insert_with(|| (f.clone(), vals.iter().map(|(v, _, _)| v.clone()).collect()));
                }
                self.type_memo.insert(k, result.clone());
            }
            return Ok(result);
        }
        if inline {
            if cx.inline_depth > 64 {
                return err(span, format!("inline expansion of `{}` is too deep (recursive inline fn?)", f.name()));
            }
            let saved = (cx.loop_depth, cx.ret, cx.ret_ty);
            cx.loop_depth = 0;
            cx.ret = RetKind::Inline;
            cx.ret_ty = ret_ty;
            cx.inline_depth += 1;
            let result = if decl.ret_mut {
                self.block_place(&decl.body, &fenv, cx, ret_ty)
            } else {
                self.block(&decl.body, &fenv, cx, Some(ret_ty))
            }
            .map_err(|c| self.trace(c, f, span));
            cx.inline_depth -= 1;
            (cx.loop_depth, cx.ret, cx.ret_ty) = saved;
            let v = result?;
            return self.coerce(v, ret_ty, result_span(&decl.body));
        }
        if spawn {
            return self.spawn_df(f, vals, ret_ty, cx, span);
        }
        self.call_df(f, vals, ret_ty, cx, span)
    }

    /// Emit a DiamondFire `Start Process` for a process specialization of `f`.
    /// Arguments go in the block's chest, like `Call Function`; Hypercube
    /// binds them to the process's parameters (`LineVariableContainer.addFromSet`).
    fn spawn_df(&mut self, f: &Rc<FuncVal>, vals: Vec<(Val, Ty, bool)>, ret_ty: Ty, cx: &mut Cx, span: Span) -> R<Val> {
        if ret_ty != Ty::Unit {
            return err(span, format!("`{}` returns `{}`, which a process cannot hand back; spawn a function that returns unit", f.name(), self.ty_name(ret_ty)));
        }
        if contains_return(&f.decl.body) {
            return err(span, format!("`{}` uses `return`, which processes do not support yet; end the process by letting its loop finish", f.name()));
        }
        let comp_args: Vec<Option<Val>> = vals.iter().map(|(v, _, comp)| comp.then(|| v.clone())).collect();
        let param_tys: Vec<Ty> = vals.iter().map(|(_, t, _)| *t).collect();
        let name = self.specialize_as(f, comp_args, param_tys, ret_ty, true, span)?;
        let mut items = Vec::new();
        for (v, ty, comp) in vals {
            if !comp {
                self.flatten(v, ty, &mut items, cx, span)?;
            }
        }
        if items.len() > 27 {
            return err(span, format!("spawning `{}` needs {} chest slots; DiamondFire allows 27", f.name(), items.len()));
        }
        // Defaults: With current targets, Don't copy local variables.
        let mut start = Action::new("start_process", "dynamic").with_args(items).default_tags();
        start.data = Some(name);
        cx.action(start);
        Ok(Val::Unit)
    }

    /// Note the call site on errors raised inside another file's function body.
    fn trace(&self, c: Ctrl, f: &FuncVal, call: Span) -> Ctrl {
        match c {
            Ctrl::Err(mut d) if d.span.is_some_and(|s| s.file != call.file) => {
                let (line, col) = self.sources.line_col(call);
                let file = &self.sources.get(call.file).name;
                d.call_sites.push(call);
                Ctrl::Err(d.note(format!("in `{}`, called from {file}:{line}:{col}", f.name())))
            }
            c => c,
        }
    }

    /// Emit a DiamondFire `Call Function` to a specialization of `f`.
    fn call_df(&mut self, f: &Rc<FuncVal>, vals: Vec<(Val, Ty, bool)>, ret_ty: Ty, cx: &mut Cx, span: Span) -> R<Val> {
        let comp_args: Vec<Option<Val>> = vals.iter().map(|(v, _, comp)| comp.then(|| v.clone())).collect();
        let param_tys: Vec<Ty> = vals.iter().map(|(_, t, _)| *t).collect();
        let name = self.specialize(f, comp_args, param_tys, ret_ty, span)?;
        let ret_leaves = self.leaf_types_at(ret_ty, span)?;
        let mut items = Vec::new();
        let mut results = Vec::new();
        for leaf in &ret_leaves {
            let t = DfItem::line(cx.temp());
            items.push(t.clone());
            results.push(Val::rt(*leaf, t, false));
        }
        for (v, ty, comp) in vals {
            if !comp {
                self.flatten(v, ty, &mut items, cx, span)?;
            }
        }
        if items.len() > 27 {
            return err(span, format!("calling `{}` needs {} chest slots; DiamondFire allows 27", f.name(), items.len()));
        }
        cx.action(Action { data: Some(name), outputs: ret_leaves.len(), ..Action::new("call_func", "").with_args(items) });
        Ok(self.rebuild(ret_ty, &mut results.into_iter()))
    }

    fn specialize(&mut self, f: &Rc<FuncVal>, comp_args: Vec<Option<Val>>, param_tys: Vec<Ty>, ret_ty: Ty, span: Span) -> R<String> {
        self.specialize_as(f, comp_args, param_tys, ret_ty, false, span)
    }

    fn specialize_as(
        &mut self,
        f: &Rc<FuncVal>,
        comp_args: Vec<Option<Val>>,
        param_tys: Vec<Ty>,
        ret_ty: Ty,
        process: bool,
        span: Span,
    ) -> R<String> {
        // Parameter types differ between calls only through `impl Trait`
        // (Question 113).
        let key = format!(
            "{}{:?}|{}|{param_tys:?}",
            if process { "process|" } else { "" },
            f.id(),
            comp_args.iter().map(|a| a.as_ref().map(|v| self.key(v)).unwrap_or_default()).collect::<Vec<_>>().join(",")
        );
        if let Some(spec) = self.specs.get(&key) {
            return Ok(spec.name.clone());
        }
        // Check the parameter layout now so errors point at the call.
        for ((ty, comp), p) in param_tys.iter().zip(&comp_args).zip(&f.decl.params) {
            if comp.is_none() {
                self.leaf_types_at(*ty, p.ty.span)?;
            }
        }
        self.leaf_types_at(ret_ty, span)?;
        // Methods are named after their struct (`Big.add`), so they read
        // clearly in DF and do not take ordinary functions' names.
        // Standard-library functions are prefixed `df.` for the same reason.
        let base = self.func_path(f);
        // Named after the arguments it is specialized for (Question 125):
        // `try_cast(Dash)`, `pad(5)`.
        let mut shown = Vec::new();
        for ((ty, comp), p) in param_tys.iter().zip(&comp_args).zip(&f.decl.params) {
            if let Some(v) = comp {
                shown.push(self.arg_text(v));
            } else if matches!(p.ty.kind, ExprKind::ImplTrait(_)) {
                shown.push(self.type_text(*ty));
            }
        }
        let base = if shown.is_empty() { base } else { format!("{base}({})", shown.join(", ")) };
        // DiamondFire reads `%default`, `%var(...)`, ... in a Call Function
        // name as text codes when the block runs, so a name never holds `%`:
        // it becomes the fullwidth `％` (U+FF05), which reads the same.
        let base = base.replace('%', "\u{FF05}");
        let mut name = base.clone();
        let mut n = 1;
        while !self.spec_names.insert(name.clone()) {
            n += 1;
            name = format!("{base} {n}");
        }
        self.specs.insert(key.clone(), Spec { name: name.clone(), process, func: f.clone(), comp_args, param_tys, ret_ty });
        self.queue.push_back(key);
        Ok(name)
    }

    /// A function as its specializations are named: methods after their
    /// struct (`Big.add`), so they read clearly in DF and do not take
    /// ordinary functions' names, and standard-library functions prefixed
    /// `df.` for the same reason.
    fn func_path(&self, f: &FuncVal) -> String {
        let base = match f.env.0.ns {
            Some(sid) if !self.structs[sid as usize].is_file => format!("{}.{}", self.structs[sid as usize].name, f.name()),
            _ => f.name(),
        };
        if Some(f.decl.span.file) == self.std_file { format!("df.{base}") } else { base }
    }

    /// A compile-time argument as flang writes it, for a specialization's
    /// name (Question 125). Nested strings keep their quotes, so
    /// `Cfg { b = "x y" }` and a `b` that prints the same do not collide.
    fn arg_text(&self, v: &Val) -> String {
        match v {
            Val::Str(s) => format!("{s:?}"),
            Val::Opaque(_, v) => self.arg_text(v),
            Val::Type(t) => self.type_text(*t),
            Val::Struct(t @ Ty::Struct(sid), fields) => {
                let info = &self.structs[*sid as usize];
                let fields = info.fields.iter().zip(fields.iter()).map(|((n, _), v)| format!("{n} = {}", self.arg_text(v)));
                format!("{} {{ {} }}", self.type_text(*t), fields.collect::<Vec<_>>().join(", "))
            }
            Val::Union(Ty::Union(uid), i, p) => {
                let name = &self.unions[*uid as usize].variants[*i].0;
                match p {
                    Some(p) => format!(".{name}({})", self.arg_text(p)),
                    None => format!(".{name}"),
                }
            }
            Val::List(_, items) => format!("[{}]", items.iter().map(|v| self.arg_text(v)).collect::<Vec<_>>().join(", ")),
            v => self.display(v),
        }
    }

    /// A type as flang writes it, for a specialization's name (Question 125):
    /// a type made by a generic constructor is named by the constructor's
    /// binding and its arguments (`df.Option(DfNum)`), and an `impl Trait`
    /// parameter's hidden type by its concrete type.
    fn type_text(&self, ty: Ty) -> String {
        match ty {
            Ty::Opaque(_) => self.type_text(traits::opaque_root(&self.opaques, ty)),
            Ty::Struct(_) | Ty::Union(_) => match self.generic_types.get(&ty) {
                Some((f, args)) => format!("{}({})", self.func_path(f), args.iter().map(|a| self.arg_text(a)).collect::<Vec<_>>().join(", ")),
                None => self.ty_name(ty),
            },
            Ty::DfList(i) => format!("DfList({})", self.type_text(self.lists[i as usize])),
            Ty::DfDict(i) => {
                let (k, v) = self.dicts[i as usize];
                format!("DfDict({}, {})", self.type_text(k), self.type_text(v))
            }
            Ty::List(i) => format!("List({})", self.type_text(self.clists[i as usize])),
            Ty::EnumTable(i) => {
                let (k, v) = self.tables[i as usize];
                format!("EnumTable({}, {})", self.type_text(k), self.type_text(v))
            }
            _ => self.ty_name(ty),
        }
    }

    // ---- builtins ----------------------------------------------------------

    fn comp_str(&mut self, e: &Expr, env: &Env, what: &str) -> R<String> {
        match self.expr(e, env, &mut Cx::comp(), Some(Ty::Str)).map_err(|c| stray(c, e.span))? {
            Val::Str(s) => Ok(s.to_string()),
            Val::Rt(_, Opd::Item { item: DfItem::Txt(s), .. }) => Ok(s),
            _ => err(e.span, format!("{what} must be a string known at compile time")),
        }
    }

    fn const_num(&mut self, v: Val) -> Option<f64> {
        match v {
            Val::Int(n) => n.to_string().parse().ok(),
            Val::Float(f) => Some(f),
            Val::Rt(_, Opd::Item { item: DfItem::Num(n), .. }) => n.parse().ok(),
            _ => None,
        }
    }

    fn builtin(&mut self, name: &Ident, args: &[Expr], env: &Env, cx: &mut Cx, span: Span, _want: Option<Ty>) -> R<Val> {
        let arity = |n: usize| -> R<()> {
            if args.len() == n { Ok(()) } else { err(span, format!("`@{}` takes {n} argument(s)", name.name)) }
        };
        match name.name.as_str() {
            "import" => {
                arity(1)?;
                let path = self.comp_str(&args[0], env, "an import path")?;
                self.import(&path, span)
            }
            // A standard-library function implemented by the compiler.
            "builtin" => {
                arity(1)?;
                match self.comp_str(&args[0], env, "a builtin name")?.as_str() {
                    "spawn" => Ok(Val::Builtin("spawn", Box::new(Val::Unit))),
                    other => err(span, format!("unknown builtin function `{other}`")),
                }
            }
            "compile_error" => {
                arity(1)?;
                let msg = self.comp_str(&args[0], env, "the message")?;
                let mut d = Diag::error(span, msg.to_string());
                d.guard = true;
                Err(Ctrl::Err(d))
            }
            "compile_log" => {
                let mut parts = Vec::new();
                for a in args {
                    let v = self.expr(a, env, cx, None)?;
                    parts.push(self.display(&v));
                }
                let (line, col) = self.sources.line_col(span);
                eprintln!("[comp log {}:{line}:{col}] {}", self.sources.get(span.file).name, parts.join(" "));
                Ok(Val::Unit)
            }
            "type_name" => {
                arity(1)?;
                let t = self.eval_type(&args[0], env)?;
                Ok(Val::Str(self.ty_name(t).into()))
            }
            "read_file" => {
                arity(1)?;
                let path = self.comp_str(&args[0], env, "the path")?;
                let base = self.sources.get(span.file).path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf));
                let full = base.unwrap_or_default().join(&path);
                std::fs::read_to_string(&full)
                    .map(|s| Val::Str(s.into()))
                    .map_err(|e| Ctrl::Err(Diag::error(span, format!("cannot read `{}`: {e}", full.display()))))
            }
            "env" => {
                arity(1)?;
                let key = self.comp_str(&args[0], env, "the variable name")?;
                Ok(Val::Str(std::env::var(key).unwrap_or_default().into()))
            }
            "out" => err(span, "`@out(T)` is only valid as a `@dfir` argument"),
            // `@var(T, name, scope)`, or `@var(T, name, "bucket", key, namespace)`
            // for a variable in a bucket (Question 107).
            "var" => {
                if args.len() != 3 && args.len() != 5 {
                    return err(span, "`@var` takes 3 arguments, or 5 for a bucket variable (type, name, \"bucket\", key, namespace)");
                }
                let ty = self.eval_type(&args[0], env)?;
                let is_struct = matches!(ty, Ty::Struct(_) | Ty::Union(_));
                // A `bool` is a number variable holding 1 or 0, as in line
                // variables; an unset variable reads as 0, so `false`.
                if !is_struct && ty.df_kind().is_none() && ty != Ty::Bool {
                    return err(args[0].span, format!("`{}` cannot be stored in a single DiamondFire variable", self.ty_name(ty)));
                }
                let var_name = match self.expr(&args[1], env, cx, Some(Ty::DfString))? {
                    Val::Str(s) => s.to_string(),
                    Val::Rt(_, Opd::Item { item: DfItem::Txt(t), .. }) => t,
                    _ => return err(args[1].span, "a variable name must be text known at compile time (it may interpolate line variables)"),
                };
                let scope = match self.comp_str(&args[2], env, "the scope")?.as_str() {
                    "line" => DfScope::Line,
                    "local" => DfScope::Local,
                    "game" => DfScope::Game,
                    "save" => DfScope::Save,
                    "bucket" => DfScope::Bucket,
                    other => return err(args[2].span, format!("unknown variable scope `{other}`; use line, local, game, save, or bucket")),
                };
                let bucket = if args.len() == 5 {
                    if scope != DfScope::Bucket {
                        return err(span, "only a bucket variable takes a key and a namespace");
                    }
                    let key = match self.expr(&args[3], env, cx, Some(Ty::DfString))? {
                        Val::Str(s) => s.to_string(),
                        Val::Rt(_, Opd::Item { item: DfItem::Txt(t), .. }) => t,
                        // A key computed at runtime: DF evaluates the key as a
                        // text expression, so it can name a line variable.
                        Val::Rt(Ty::DfString, Opd::Item { item: DfItem::Var { name, scope: DfScope::Line }, .. }) => format!("%var({name})"),
                        _ => return err(args[3].span, "a bucket key must be text (a literal, an interpolation, or a text line variable)"),
                    };
                    Some((key, self.comp_str(&args[4], env, "the namespace alias")?))
                } else if scope == DfScope::Bucket {
                    return err(span, "a bucket variable needs a key and a namespace: `@var(T, name, \"bucket\", key, namespace)`");
                } else {
                    None
                };
                // In a bucket, a struct's fields may be named by themselves:
                // an empty base name gives `max_oxygen`, not `.max_oxygen`.
                let pack = |name: String| match &bucket {
                    Some((key, ns)) => crate::df::ir::bucket_name(name.strip_prefix('.').unwrap_or(&name), key, ns),
                    None => name,
                };
                if is_struct {
                    // A struct is one variable per field: `<name>.<field>`, like
                    // function parameters; a union is one (flat) or a tag and
                    // its payloads.
                    let leaves = self.leaf_types_at(ty, args[0].span)?;
                    let paths = self.leaf_paths(ty, &var_name);
                    let vals: Vec<Val> = leaves
                        .into_iter()
                        .zip(paths)
                        .map(|(leaf, path)| Val::rt(leaf, DfItem::Var { name: pack(path), scope }, true))
                        .collect();
                    return Ok(self.rebuild(ty, &mut vals.into_iter()));
                }
                Ok(Val::rt(ty, DfItem::Var { name: pack(var_name), scope }, true))
            }
            // Marks a std trait as the one an operator uses: `@lang("Add", trait ...)`.
            "lang" => {
                arity(2)?;
                let which = self.comp_str(&args[0], env, "an operator trait name")?;
                if matches!(which.as_str(), "DfList" | "DfDict") {
                    let Val::Func(f) = self.expr(&args[1], env, &mut Cx::comp(), None)? else {
                        return err(args[1].span, format!("`@lang(\"{which}\", ...)` marks the type function that makes the collection's methods"));
                    };
                    if which.as_str() == "DfList" {
                        self.lang_list = Some(f.clone());
                    } else {
                        self.lang_dict = Some(f.clone());
                    }
                    return Ok(Val::Func(f));
                }
                // Methods of a built-in runtime type: `@lang("DfItem", struct { ... })`.
                if let Some(t) = Self::lang_method_type(&which) {
                    let Val::Type(Ty::Struct(sid)) = self.expr(&args[1], env, &mut Cx::comp(), None)? else {
                        return err(args[1].span, format!("`@lang(\"{which}\", ...)` marks the struct whose declarations are `{which}`'s methods"));
                    };
                    self.lang_methods.insert(t, sid);
                    return Ok(Val::Type(Ty::Struct(sid)));
                }
                if which.as_str() == "Option" {
                    let Val::Func(f) = self.expr(&args[1], env, &mut Cx::comp(), None)? else {
                        return err(args[1].span, "`@lang(\"Option\", ...)` marks the type function that makes optional types");
                    };
                    self.lang_option = Some(f.id());
                    self.lang_option_fn = Some(f.clone());
                    return Ok(Val::Func(f));
                }
                let Some(&lang) = traits::LANG_TRAITS.iter().find(|n| **n == which.as_str()) else {
                    return err(args[0].span, format!("`{which}` is not an operator trait; expected one of {}", traits::LANG_TRAITS.join(", ")));
                };
                let Val::Trait(tid) = self.expr(&args[1], env, &mut Cx::comp(), None)? else {
                    return err(args[1].span, "`@lang` marks a trait");
                };
                if self.traits.iter().any(|t| t.lang == Some(lang)) {
                    return err(span, format!("another trait is already the `{lang}` operator trait"));
                }
                self.traits[tid as usize].lang = Some(lang);
                Ok(Val::Trait(tid))
            }
            "df_raw" => {
                // A DF number by its raw 64-bit value (thousandths): `@df_raw(1)` is
                // 0.001. For bit patterns used with 64-bit `Bitwise`.
                arity(1)?;
                let n = match self.expr(&args[0], env, cx, None)? {
                    Val::Int(n) => n,
                    other => {
                        let t = self.ty_of(&other);
                        return err(args[0].span, format!("`@df_raw` takes a compile-time integer; found `{}`", self.ty_name(t)));
                    }
                };
                let lo = BigInt::from(i64::MIN);
                let hi = BigInt::from(i64::MAX);
                if n < lo || n > hi {
                    return err(args[0].span, "`@df_raw` takes a value that fits in 64 signed bits");
                }
                let neg = n < BigInt::from(0);
                let mag = if neg { -n } else { n };
                let k = BigInt::from(1000);
                let text = format!("{}{}.{:0>3}", if neg { "-" } else { "" }, &mag / &k, (&mag % &k).to_string());
                Ok(Val::rt(Ty::DfNum, DfItem::Num(text), false))
            }
            "num" => {
                arity(1)?;
                let v = self.expr(&args[0], env, cx, None)?;
                match v {
                    Val::Int(n) => Ok(Val::rt(Ty::DfNum, DfItem::Num(n.to_string()), false)),
                    Val::Float(f) => Ok(Val::rt(Ty::DfNum, DfItem::Num(fmt_num(f)), false)),
                    v if self.ty_of(&v) == Ty::DfNum => Ok(v),
                    other => {
                        let t = self.ty_of(&other);
                        err(args[0].span, format!("`@num` converts compile-time `i32` or `f64` values; found `{}`", self.ty_name(t)))
                    }
                }
            }
            "styled" => {
                arity(1)?;
                let v = self.expr(&args[0], env, cx, Some(Ty::DfString))?;
                let v = self.coerce(v, Ty::DfString, args[0].span)?;
                self.coerce(v, Ty::DfStyled, args[0].span)
            }
            "loc" => {
                if !matches!(args.len(), 3 | 5) {
                    return err(span, "`@loc` takes x, y, z and optionally pitch, yaw");
                }
                let mut vals = Vec::new();
                for a in args {
                    let v = self.expr(a, env, cx, Some(Ty::DfNum))?;
                    vals.push(self.coerce(v, Ty::DfNum, a.span)?);
                }
                let nums: Vec<Option<f64>> = vals.iter().map(|v| self.const_num(v.clone())).collect();
                if nums.iter().all(Option::is_some) {
                    let n: Vec<f64> = nums.into_iter().map(Option::unwrap).collect();
                    let (pitch, yaw) = if n.len() == 5 { (n[3], n[4]) } else { (0.0, 0.0) };
                    return Ok(Val::rt(Ty::DfLocation, DfItem::Loc { x: n[0], y: n[1], z: n[2], pitch, yaw }, false));
                }
                if cx.comp {
                    return err(span, "a location built from runtime numbers is created on DiamondFire");
                }
                let t = DfItem::line(cx.temp());
                let mut items = vec![t.clone()];
                for v in vals {
                    items.push(self.item_of(v, cx, span)?.0);
                }
                cx.action(set_var("SetAllCoords", items).default_tags());
                Ok(Val::rt(Ty::DfLocation, t, false))
            }
            "vec" => {
                arity(3)?;
                let mut n = Vec::new();
                for a in args {
                    let v = self.expr(a, env, cx, Some(Ty::DfNum))?;
                    n.push(self.const_num(v).ok_or_else(|| Ctrl::Err(Diag::error(a.span, "`@vec` needs constant numbers")))?);
                }
                Ok(Val::rt(Ty::DfVector, DfItem::Vec { x: n[0], y: n[1], z: n[2] }, false))
            }
            "sound" => {
                if !(1..=3).contains(&args.len()) {
                    return err(span, "`@sound` takes an id and optionally pitch and volume");
                }
                let id = self.comp_str(&args[0], env, "a sound id")?;
                let id = if id.contains(':') { id } else { format!("minecraft:{id}") };
                if id.starts_with("minecraft:") && !dump().sound_exists(&id) {
                    return err(args[0].span, format!("unknown sound `{id}` (not in the bundled action dump)"));
                }
                let mut extra = Vec::new();
                for a in &args[1..] {
                    let v = self.expr(a, env, cx, Some(Ty::DfNum))?;
                    extra.push(self.const_num(v).ok_or_else(|| Ctrl::Err(Diag::error(a.span, "pitch and volume must be constant numbers")))?);
                }
                Ok(Val::rt(
                    Ty::DfSound,
                    DfItem::Snd { id, pitch: extra.first().copied().unwrap_or(1.0), vol: extra.get(1).copied().unwrap_or(1.0) },
                    false,
                ))
            }
            // `@particle(id, amount, horizontal, vertical, key, value, ...)`:
            // a particle effect from compile-time values. The keys are
            // DiamondFire's particle data fields; `rgb` and `rgb_fade` take
            // "#RRGGBB", `material` an item id, `motion` a vector.
            "particle" => {
                if args.len() < 4 || args.len() % 2 != 0 {
                    return err(span, "`@particle` takes an id, amount, spreads, then key-value pairs");
                }
                let id = self.comp_str(&args[0], env, "a particle id")?;
                let id = id.strip_prefix("minecraft:").unwrap_or(&id).to_owned();
                if !dump().particle_exists(&id) {
                    return err(args[0].span, format!("unknown particle `{id}` (not in the bundled action dump)"));
                }
                let mut num = |s: &mut Self, a: &Expr, what: &str| -> R<f64> {
                    let v = s.expr(a, env, cx, Some(Ty::DfNum))?;
                    s.const_num(v).ok_or_else(|| Ctrl::Err(Diag::error(a.span, format!("{what} must be a number known at compile time"))))
                };
                let amount = num(self, &args[1], "the amount")?;
                if amount.fract() != 0.0 || !(1.0..=1000.0).contains(&amount) {
                    return err(args[1].span, "a particle amount must be a whole number from 1 to 1000");
                }
                let horizontal = num(self, &args[2], "the horizontal spread")?;
                let vertical = num(self, &args[3], "the vertical spread")?;
                let mut data = Vec::new();
                for pair in args[4..].chunks(2) {
                    let key = self.comp_str(&pair[0], env, "a particle field")?;
                    let value = self.expr(&pair[1], env, cx, None)?;
                    match key.as_str() {
                        "rgb" | "rgb_fade" => {
                            let text = match &value {
                                Val::Str(s) => s.to_string(),
                                _ => return err(pair[1].span, "a color must be a compile-time \"#RRGGBB\" string"),
                            };
                            let rgb = text
                                .strip_prefix('#')
                                .filter(|h| h.len() == 6)
                                .and_then(|h| u32::from_str_radix(h, 16).ok())
                                .ok_or_else(|| Ctrl::Err(Diag::error(pair[1].span, format!("`{text}` is not a color; write it as \"#RRGGBB\""))))?;
                            data.push((key, serde_json::json!(rgb)));
                        }
                        "material" => {
                            let text = match &value {
                                Val::Str(s) => s.to_string(),
                                _ => return err(pair[1].span, "a particle material must be a compile-time item id"),
                            };
                            let bare = text.strip_prefix("minecraft:").unwrap_or(&text).to_ascii_lowercase();
                            data.push((key, serde_json::json!(bare.to_ascii_uppercase())));
                        }
                        "motion" => match value {
                            Val::Rt(_, Opd::Item { item: DfItem::Vec { x, y, z }, .. }) => {
                                data.push(("x".into(), serde_json::json!(x)));
                                data.push(("y".into(), serde_json::json!(y)));
                                data.push(("z".into(), serde_json::json!(z)));
                            }
                            _ => return err(pair[1].span, "a particle's motion must be a vector known at compile time (`df.vec(...)`)"),
                        },
                        _ => {
                            let n = self.const_num(value).ok_or_else(|| {
                                Ctrl::Err(Diag::error(pair[1].span, format!("particle field `{key}` must be a number known at compile time")))
                            })?;
                            let n = if n.fract() == 0.0 { serde_json::json!(n as i64) } else { serde_json::json!(n) };
                            data.push((key, n));
                        }
                    }
                }
                Ok(Val::rt(Ty::DfParticle, DfItem::Part { id, amount: amount as i64, horizontal, vertical, data }, false))
            }
            // `@potion(id, ticks, amplifier)`: a potion effect. Constant numbers
            // make one item; runtime ones set the duration and amplifier on it.
            "potion" => {
                arity(3)?;
                let id = self.comp_str(&args[0], env, "a potion id")?;
                let id = id.strip_prefix("minecraft:").unwrap_or(&id).to_owned();
                if !dump().potion_exists(&id) {
                    return err(args[0].span, format!("unknown potion effect `{id}` (not in the bundled action dump)"));
                }
                let ticks = self.expr(&args[1], env, cx, Some(Ty::DfNum))?;
                let ticks = self.coerce(ticks, Ty::DfNum, args[1].span)?;
                let amplifier = self.expr(&args[2], env, cx, Some(Ty::DfNum))?;
                let amplifier = self.coerce(amplifier, Ty::DfNum, args[2].span)?;
                let (t, a) = (self.const_num(ticks.clone()), self.const_num(amplifier.clone()));
                for (n, a) in [(t, &args[1]), (self.const_num(amplifier.clone()), &args[2])] {
                    if let Some(n) = n && (n.fract() != 0.0 || n < 0.0) {
                        return err(a.span, "a potion's duration and amplifier are whole numbers, 0 or more");
                    }
                }
                let item = DfItem::Pot { id, ticks: t.unwrap_or(1.0) as i64, amplifier: a.unwrap_or(0.0) as i64 };
                if t.is_some() && a.is_some() {
                    return Ok(Val::rt(Ty::DfPotion, item, false));
                }
                if cx.comp {
                    return err(span, "a potion with a runtime duration or amplifier is made on DiamondFire");
                }
                let out = DfItem::line(cx.temp());
                cx.action(set_var("=", vec![out.clone(), item]));
                if t.is_none() {
                    let (n, _, _) = self.item_of(ticks, cx, span)?;
                    cx.action(set_var("SetPotionDur", vec![out.clone(), n]));
                }
                if a.is_none() {
                    let (n, _, _) = self.item_of(amplifier, cx, span)?;
                    cx.action(set_var("SetPotionAmp", vec![out.clone(), n]));
                }
                Ok(Val::rt(Ty::DfPotion, out, false))
            }
            "item" => {
                if !(1..=2).contains(&args.len()) {
                    return err(span, "`@item` takes an id and optionally a count");
                }
                let id = self.comp_str(&args[0], env, "an item id")?;
                let id = if id.contains(':') { id } else { format!("minecraft:{id}") };
                let count = match args.get(1) {
                    Some(a) => {
                        let v = self.expr(a, env, cx, None)?;
                        self.const_num(v).ok_or_else(|| Ctrl::Err(Diag::error(a.span, "the count must be a constant")))? as i64
                    }
                    None => 1,
                };
                if !(1..=99).contains(&count) {
                    return err(span, "an item count must be between 1 and 99");
                }
                Ok(Val::rt(Ty::DfItem, DfItem::Item(format!("{{count:{count},id:\"{id}\"}}")), false))
            }
            // A value's stored form in a collection, and back (Question 085).
            "elem_ty" => {
                arity(1)?;
                let ty = self.eval_type(&args[0], env)?;
                Ok(Val::Type(self.elem_ty(ty, args[0].span)?))
            }
            "elem" => {
                arity(2)?;
                let ty = self.eval_type(&args[0], env)?;
                let v = self.expr(&args[1], env, cx, Some(ty))?;
                let v = self.coerce(v, ty, args[1].span)?;
                self.elem_encode(v, ty, cx, span)
            }
            "unelem" => {
                arity(2)?;
                let ty = self.eval_type(&args[0], env)?;
                let raw = self.expr(&args[1], env, cx, None)?;
                self.elem_decode(raw, ty, cx, span)
            }
            "reinterpret" => {
                arity(2)?;
                let ty = self.eval_type(&args[0], env)?;
                let v = self.expr(&args[1], env, cx, None)?;
                let leaves = self.leaf_types_at(ty, args[0].span)?;
                match (v, leaves.as_slice()) {
                    (Val::Rt(_, opd), [_]) => {
                        let leaf = leaves[0];
                        Ok(self.rebuild(ty, &mut std::iter::once(Val::Rt(leaf, opd))))
                    }
                    _ => err(span, "`@reinterpret` converts one runtime item into a type with one runtime field"),
                }
            }
            other => err(name.span, format!("unknown built-in `@{other}`")),
        }
    }

    fn builtin_method(&mut self, name: &'static str, recv: Val, args: &[Expr], env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        match name {
            "spawn" => {
                let Some(first) = args.first() else {
                    return err(span, "`spawn` takes a function followed by its arguments");
                };
                if cx.comp {
                    return err(span, "`spawn` starts a process at runtime; it cannot run during compilation");
                }
                let f = match self.expr(first, env, cx, None)? {
                    Val::Func(f) => f,
                    other => {
                        let t = self.ty_of(&other);
                        return err(first.span, format!("`spawn` needs a function, found `{}`", self.ty_name(t)));
                    }
                };
                self.spawning = true;
                let result = self.call(&f, None, &args[1..], env, cx, span);
                self.spawning = false;
                result
            }
            "DfList" => {
                if args.len() != 1 {
                    return err(span, "`DfList` takes one element type");
                }
                let elem = self.eval_type(&args[0], env)?;
                Ok(Val::Type(self.list_ty(elem)))
            }
            "List" => {
                if args.len() != 1 {
                    return err(span, "`List` takes one element type");
                }
                let elem = self.eval_type(&args[0], env)?;
                Ok(Val::Type(self.clist_ty(elem)))
            }
            "EnumTable" => {
                if args.len() != 2 {
                    return err(span, "`EnumTable` takes a key enum and a value type");
                }
                let key = self.eval_type(&args[0], env)?;
                let value = self.eval_type(&args[1], env)?;
                Ok(Val::Type(self.table_ty(key, value, args[0].span)?))
            }
            "DfDict" => {
                if args.len() != 2 {
                    return err(span, "`DfDict` takes a key type and a value type");
                }
                let key = self.eval_type(&args[0], env)?;
                let value = self.eval_type(&args[1], env)?;
                // Keys are DiamondFire text: `DfString`, or an `enum DfString`,
                // whose runtime value is its option's text (Question 108).
                let text_enum = matches!(key, Ty::Union(uid) if matches!(&self.unions[uid as usize].codes, Some((Ty::DfString, _))));
                if key != Ty::DfString && !text_enum {
                    return err(args[0].span, format!("dictionary keys must be `DfString` or an `enum DfString`, found `{}`", self.ty_name(key)))
                        .map_err(|c| match c {
                            Ctrl::Err(d) => Ctrl::Err(d.note("DiamondFire dictionaries are keyed by text (Questions 085, 108)")),
                            c => c,
                        });
                }
                Ok(Val::Type(self.dict_ty(key, value)))
            }
            "enum_value" => {
                if !args.is_empty() {
                    return err(span, "`value` takes no arguments");
                }
                self.enum_value(recv, span)
            }
            "enum_from" => {
                let Val::Type(ty) = recv else { unreachable!() };
                if args.len() != 1 {
                    return err(span, "`from` takes one value");
                }
                let (base, codes) = self.enum_codes(ty).unwrap();
                // The std declares `Option` lazily; evaluate it if nothing has yet.
                if self.lang_option_fn.is_none()
                    && let Some(&Ty::Struct(std)) = self.files.get(&PathBuf::from("<std>/df.fl"))
                {
                    self.struct_decl(std, "Option", span)?;
                }
                let Some(opt_fn) = self.lang_option_fn.clone() else {
                    return err(span, "`from` needs the standard library's `Option`; import \"df\"");
                };
                let opt = self.call(&opt_fn, Some((Val::Type(ty), span, false)), &[], env, &mut Cx::comp(), span)?;
                let Val::Type(opt_ty @ Ty::Union(oid)) = opt else { unreachable!() };
                let names: Vec<String> = self.unions[oid as usize].variants.iter().map(|v| v.0.clone()).collect();
                let (none_i, some_i) = (names.iter().position(|n| n == "None").unwrap(), names.iter().position(|n| n == "Some").unwrap());
                let x = self.expr(&args[0], env, cx, Some(base))?;
                let x = self.coerce(x, base, args[0].span)?;
                if cx.comp {
                    return err(span, "`from` checks a value at runtime; a compile-time option is written `T.Name`");
                }
                let x = self.stabilize(x, cx);
                let (x, _, _) = self.item_of(x, cx, args[0].span)?;
                // Start as None, then one test per option.
                let place = self.make_vars(opt_ty, "from", cx, span, false)?;
                let none = Val::Union(opt_ty, none_i, None);
                self.assign_leaves(&place, none, opt_ty, cx, span)?;
                for (i, code) in codes.iter().enumerate() {
                    cx.push();
                    let some = Val::Union(opt_ty, some_i, Some(Box::new(Val::Union(ty, i, None))));
                    self.assign_leaves(&place, some, opt_ty, cx, span)?;
                    let then = cx.pop();
                    cx.emit(Op::If { cond: Action::new("if_var", "=").with_args(vec![x.clone(), code.clone()]), then, otherwise: None });
                }
                Ok(place)
            }
            "variant" => {
                let Val::Union(ty, idx, _) = recv else { unreachable!() };
                if args.len() != 1 {
                    return err(span, "a union constructor takes one payload");
                }
                self.construct_variant(ty, idx, Some(&args[0]), env, cx, span)
            }
            "handle" | "export" => {
                if !cx.comp {
                    return err(span, "registration happens during compilation");
                }
                if args.len() != 1 {
                    return err(span, format!("`{name}` takes one function"));
                }
                let Val::Func(f) = self.expr(&args[0], env, cx, None)? else {
                    return err(args[0].span, format!("`{name}` expects a function"));
                };
                if f.decl.comp_only {
                    return err(args[0].span, "a compile-time-only `comp fn` cannot run on DiamondFire");
                }
                if name == "export" {
                    let fenv = f.env.child();
                    let mut tys = Vec::new();
                    for p in &f.decl.params {
                        if p.comp {
                            return err(p.name.span, "an exported function cannot have `comp` parameters");
                        }
                        if p.mutable {
                            return err(p.name.span, "an exported function cannot have `mut` parameters yet");
                        }
                        tys.push(self.eval_type(&p.ty, &fenv)?);
                    }
                    let ret = match &f.decl.ret {
                        Some(t) => self.eval_type(t, &fenv)?,
                        None => Ty::Unit,
                    };
                    let n = tys.len();
                    self.specialize(&f, vec![None; n], tys, ret, span)?;
                    return Ok(Val::Unit);
                }
                self.register_handler(f, args[0].span)?;
                Ok(Val::Unit)
            }
            _ => err(span, format!("unknown built-in method `{name}`")),
        }
    }

    fn register_handler(&mut self, f: Rc<FuncVal>, span: Span) -> R<()> {
        let [param] = f.decl.params.as_slice() else {
            return err(span, format!("handler `{}` must take exactly one event parameter, such as `e: df.events.Join`", f.name()));
        };
        let fenv = f.env.child();
        let ty = self.eval_type(&param.ty, &fenv)?;
        let Ty::Struct(sid) = ty else {
            return err(param.ty.span, format!("`{}` is not a DiamondFire event type", self.ty_name(ty)));
        };
        let has = |c: &Self, n: &str| c.structs[sid as usize].decls.contains_key(n);
        if !has(self, "df_event") || !has(self, "df_block") {
            return err(param.ty.span, format!("`{}` is not a DiamondFire event type (it lacks `df_event`/`df_block`)", self.ty_name(ty)));
        }
        let event = match self.struct_decl(sid, "df_event", span)? {
            Val::Str(s) => s.to_string(),
            _ => return err(param.ty.span, "`df_event` must be a `str`"),
        };
        let block = match self.struct_decl(sid, "df_block", span)? {
            Val::Str(s) => s.to_string(),
            _ => return err(param.ty.span, "`df_block` must be a `str`"),
        };
        let Some(spec) = dump().action(&block, &event) else {
            return err(param.ty.span, format!("DiamondFire has no `{block}` event named `{event}`"));
        };
        if f.decl.ret.is_some() {
            return err(span, "an event handler must return unit");
        }
        let key = (block.clone(), spec.name.clone());
        self.handlers
            .entry(key)
            .or_insert_with(|| Handler { block, event: spec.name.clone(), funcs: Vec::new() })
            .funcs
            .push((f, ty));
        Ok(())
    }

    // ---- @dfir -------------------------------------------------------------

    fn dfir(&mut self, d: &DfirExpr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        if cx.comp {
            return err(span, "`@dfir` emits DiamondFire code; it cannot run during compilation");
        }
        let block = d.block.name.as_str();
        let dump = dump();
        if block == "game_value" {
            let Some(spec) = dump.game_value(&d.action) else {
                return err(span, format!("unknown game value `{}`", d.action));
            };
            let ty = match spec.return_type.as_str() {
                "NUMBER" => Ty::DfNum,
                "TEXT" => Ty::DfString,
                "COMPONENT" => Ty::DfStyled,
                "LOCATION" => Ty::DfLocation,
                "VECTOR" => Ty::DfVector,
                "ITEM" => Ty::DfItem,
                "LIST" => {
                    let any = Ty::DfString;
                    self.list_ty(any)
                }
                other => return err(span, format!("game values returning `{other}` are not supported yet")),
            };
            let target = d.target.clone().unwrap_or_else(|| "Default".into());
            return Ok(Val::rt(ty, DfItem::GVal { name: spec.name.clone(), target }, true));
        }
        if !dump.has_block(block) {
            return err(d.block.span, format!("unknown DiamondFire block `{block}`"));
        }
        let Some(spec) = dump.action(block, &d.action) else {
            let best = dump.closest_action(block, &d.action);
            let hint = best.as_ref().map(|s| format!(" (did you mean `{s}`?)")).unwrap_or_default();
            let mut diag = Diag::error(d.action_span, format!("`{block}` has no action `{}`{hint}", d.action));
            if let Some(b) = best {
                diag = diag.fix(format!("Change to `{b}`"), d.action_span, format!("\"{b}\""));
            }
            return Err(Ctrl::Err(diag));
        };
        if spec.legacy {
            let mut w = Diag::warning(span, format!("`{block} {}` is a legacy action", d.action));
            if let Some(r) = &spec.replacement {
                w = w.note(format!("DiamondFire suggests `{r}` instead"));
            }
            self.warnings.push(w);
        }
        let mut items = Vec::new();
        let mut kinds = Vec::new();
        let mut out = None;
        for a in &d.args {
            if let ExprKind::Builtin(b, bargs) = &a.kind
                && b.name == "out" {
                    if bargs.len() != 1 || out.is_some() {
                        return err(a.span, "use one `@out(Type)` per action");
                    }
                    let ty = self.eval_type(&bargs[0], env)?;
                    let Some(kind) = ty.df_kind() else {
                        return err(bargs[0].span, format!("`{}` is not a single DiamondFire value", self.ty_name(ty)));
                    };
                    let t = DfItem::line(cx.temp());
                    items.push(t.clone());
                    kinds.push((kind.to_owned(), true));
                    out = Some(Val::rt(ty, t, false));
                    continue;
                }
            let v = self.expr(a, env, cx, None)?;
            let (item, kind, place) = self.item_of(v, cx, a.span)?;
            items.push(item);
            kinds.push((kind.to_owned(), place));
        }
        if let Err(msg) = check_args(spec, &kinds) {
            return err(span, format!("`{block} {}` arguments: {msg}", d.action));
        }
        let mut tags = Vec::new();
        for (name, value, tspan) in &d.tags {
            let Some(tag) = spec.tags.iter().find(|t| &t.name == name) else {
                let known: Vec<_> = spec.tags.iter().map(|t| format!("\"{}\"", t.name)).collect();
                return err(*tspan, format!("`{}` has no tag \"{name}\" (tags: {})", d.action, if known.is_empty() { "none".into() } else { known.join(", ") }));
            };
            // An option named at compile time, matched as DiamondFire does
            // (exactly or in lower case), or text that names one at runtime.
            let known = |option: &str| tag.options.iter().find(|o| *o == option || o.to_lowercase() == option).cloned();
            let option = match value {
                TagValue::Option(o) => o.clone(),
                TagValue::Expr(e) => {
                    let v = self.expr(e, env, cx, Some(Ty::DfString))?;
                    let v = match v {
                        Val::Union(ty, _, None) | Val::RtUnion(ty, _) if self.enum_codes(ty).is_some() => self.enum_value(v, e.span)?,
                        v => v,
                    };
                    match v {
                        Val::Str(s) => s.to_string(),
                        Val::Rt(Ty::DfString, Opd::Item { item: DfItem::Txt(t), .. }) if !t.contains("%var(") && !t.contains('%') => t,
                        v @ Val::Rt(Ty::DfString, _) => {
                            // Runtime text: DiamondFire reads the option from a
                            // variable; the default applies when it names none.
                            let (item, _, _) = self.item_of(v, cx, e.span)?;
                            let local = format!("~tag.{name}");
                            cx.action(set_var("=", vec![DfItem::Var { name: local.clone(), scope: DfScope::Local }, item]));
                            tags.push((tag.name.clone(), crate::df::ir::tag_with_var(&tag.default, &local), tag.slot));
                            continue;
                        }
                        other => {
                            let t = self.ty_of(&other);
                            return err(e.span, format!("a tag's value is text naming an option, not `{}`", self.ty_name(t)));
                        }
                    }
                }
            };
            let Some(option) = known(&option) else {
                return err(*tspan, format!("tag \"{name}\" has no option \"{option}\" (options: {})", tag.options.join(", ")));
            };
            tags.push((tag.name.clone(), option, tag.slot));
        }
        let missing: Vec<_> = spec.tags.iter().filter(|t| !tags.iter().any(|(n, _, _)| *n == t.name)).collect();
        if !missing.is_empty() {
            if !d.default_tags {
                return err(
                    span,
                    format!(
                        "`{}` has tags without values: {}; add `tags(..default)`",
                        d.action,
                        missing.iter().map(|t| format!("\"{}\"", t.name)).collect::<Vec<_>>().join(", ")
                    ),
                );
            }
            for t in missing {
                tags.push((t.name.clone(), t.default.clone(), t.slot));
            }
        }
        let action = Action {
            block: block.to_owned(),
            action: spec.name.clone(),
            target: d.target.clone(),
            negated: d.negated,
            args: items,
            tags,
            data: None,
            outputs: 0,
        };
        if block.starts_with("if_") {
            if out.is_some() {
                return err(span, "a condition cannot have `@out`");
            }
            return Ok(Val::Rt(Ty::Bool, Opd::Cond(Box::new(action))));
        }
        if matches!(block, "repeat" | "else" | "func" | "call_func" | "process" | "start_process" | "event" | "game_event" | "entity_event") {
            return err(d.block.span, format!("`@dfir {block}` is not supported; use flang control flow and functions"));
        }
        cx.action(action);
        Ok(out.unwrap_or(Val::Unit))
    }

    // ---- build entry and lowering -----------------------------------------

    /// Run the root's `comp build = comp fn(ctx: BuildContext)` for DiamondFire.
    pub fn run_build(&mut self, root: Ty) -> Result<(), Diag> {
        let Ty::Struct(sid) = root else { unreachable!() };
        let Some(item) = self.structs[sid as usize].decls.get("build").cloned() else {
            return Err(Diag::global("the root file has no `comp build = comp fn(ctx: BuildContext) { ... }` entry (Question 065)"));
        };
        let span = item.name().span;
        let f = match self.struct_decl(sid, "build", span) {
            Ok(Val::Func(f)) => f,
            Ok(_) => return Err(Diag::error(span, "`build` must be a function")),
            Err(c) => return Err(stray_diag(c, span)),
        };
        if !f.decl.comp_only {
            return Err(Diag::error(span, "`build` must be a compile-time-only `comp fn`"));
        }
        let fenv = f.env.child();
        match f.decl.params.as_slice() {
            [] => {}
            [p] => {
                let ty = self.eval_type(&p.ty, &fenv).map_err(|c| stray_diag(c, span))?;
                if ty != self.build_context {
                    return Err(Diag::error(p.ty.span, "the build parameter must be a `BuildContext`"));
                }
                let ctx = Val::Union(self.build_context, 0, Some(Box::new(Val::DfTarget)));
                fenv.define_at(&p.name.name, Binding::Val(ctx), p.name.span);
            }
            _ => return Err(Diag::error(span, "`build` takes one `BuildContext` parameter")),
        }
        let mut cx = Cx::comp();
        match self.block(&f.decl.body, &fenv, &mut cx, None) {
            Ok(_) | Err(Ctrl::Return(_)) => Ok(()),
            Err(c) => Err(stray_diag(c, span)),
        }
    }

    /// Type-check runtime functions of user files that `build` did not reach,
    /// including `inline fn`s and functions declared in struct bodies, so the
    /// editor reports their errors and can complete inside them. Functions
    /// with `comp` parameters stay unchecked until a call supplies them
    /// (Question 082). Returns every error found.
    pub fn check_unreached(&mut self, std_file: Option<crate::source::FileId>) -> Vec<Diag> {
        self.in_progress.clear();
        let mut diags = Vec::new();
        let reached: HashSet<(usize, usize)> = self.specs.values().map(|s| s.func.id()).collect();
        let mut checked: HashSet<(usize, usize)> = HashSet::new();
        let user = |info: &StructInfo| info.decls.values().next().is_some_and(|i| Some(i.name().span.file) != std_file);
        let mut pending: Vec<u32> =
            (0..self.structs.len() as u32).filter(|&sid| self.structs[sid as usize].is_file && user(&self.structs[sid as usize])).collect();
        let mut visited: HashSet<u32> = pending.iter().copied().collect();
        while let Some(sid) = pending.pop() {
            let names: Vec<(String, Span)> =
                self.structs[sid as usize].decls.iter().map(|(k, v)| (k.clone(), v.name().span)).collect();
            for (name, span) in names {
                let v = match self.struct_decl(sid, &name, span) {
                    Ok(v) => v,
                    Err(c) => {
                        diags.push(stray_diag(c, span));
                        if self.completion.is_some() {
                            return diags;
                        }
                        continue;
                    }
                };
                let f = match v {
                    Val::Type(Ty::Struct(inner)) => {
                        if user(&self.structs[inner as usize]) && visited.insert(inner) {
                            pending.push(inner);
                        }
                        continue;
                    }
                    Val::Func(f) => f,
                    _ => continue,
                };
                let decl = f.decl.clone();
                // Functions with `comp` or `impl Trait` parameters are checked through their calls.
                let generic = decl.params.iter().any(|p| p.comp || matches!(p.ty.kind, ExprKind::ImplTrait(_)));
                if decl.comp_only || generic || reached.contains(&f.id()) || !checked.insert(f.id()) {
                    continue;
                }
                let (diags_before, recovered_before) = (diags.len(), self.recovered.len());
                if decl.inline {
                    if let Err(d) = self.check_inline(&f) {
                        diags.push(d);
                    }
                } else {
                    let fenv = f.env.child();
                    let tys: Result<Vec<Ty>, Ctrl> = decl.params.iter().map(|p| self.eval_type(&p.ty, &fenv)).collect();
                    let ret: Result<Ty, Ctrl> = match &decl.ret {
                        Some(r) => self.eval_type(r, &fenv),
                        None => Ok(Ty::Unit),
                    };
                    let result = tys.and_then(|tys| {
                        let ret = ret?;
                        self.specialize(&f, vec![None; tys.len()], tys, ret, decl.span)
                    });
                    if let Err(c) = result {
                        diags.push(stray_diag(c, decl.span));
                    }
                    while let Some(key) = self.queue.pop_front() {
                        let spec = self.specs[&key].clone();
                        if let Err(d) = self.lower_spec(spec) {
                            diags.push(d);
                            self.queue.clear();
                        }
                        if self.completion.is_some() {
                            break;
                        }
                    }
                }
                // Checked without a caller, a function can trip a `@compile_error`
                // guard written in its own body for some of its callers (`cancel()`
                // on an event that cannot be cancelled); a real call reports it.
                let own_guard = |d: &Diag| d.guard && d.span.is_some_and(|s| s.file == decl.span.file && s.lo >= decl.span.lo && s.hi <= decl.span.hi);
                let kept: Vec<Diag> = diags.drain(diags_before..).filter(|d| !own_guard(d)).collect();
                diags.extend(kept);
                let kept: Vec<Diag> = self.recovered.drain(recovered_before..).filter(|d| !own_guard(d)).collect();
                self.recovered.extend(kept);
                if self.completion.is_some() {
                    return diags;
                }
            }
        }
        diags.extend(self.check_impls());
        diags
    }

    /// Check an `inline fn` as if expanded once, with every parameter bound
    /// to a runtime placeholder, and discard the code. A parameter type with
    /// no DF representation (such as `str`) has no placeholder, so such a
    /// function is only checked through its calls.
    fn check_inline(&mut self, f: &Rc<FuncVal>) -> Result<(), Diag> {
        let decl = f.decl.clone();
        let fenv = f.env.child();
        let mut cx = Cx::rt(RetKind::Inline);
        cx.ret_ty = match &decl.ret {
            Some(r) => self.eval_type(r, &fenv).map_err(|c| stray_diag(c, r.span))?,
            None => Ty::Unit,
        };
        for p in &decl.params {
            let ty = self.eval_type(&p.ty, &fenv).map_err(|c| stray_diag(c, p.ty.span))?;
            let Ok(leaves) = self.leaf_types_at(ty, p.ty.span) else { return Ok(()) };
            let paths = self.leaf_paths(ty, &p.name.name);
            let vals: Vec<Val> = leaves.into_iter().zip(paths).map(|(leaf, path)| Val::rt(leaf, DfItem::line(path), false)).collect();
            let v = self.rebuild(ty, &mut vals.into_iter());
            fenv.define_at(&p.name.name, Binding::Val(v), p.name.span);
        }
        let ret_ty = cx.ret_ty;
        let v = self.block(&decl.body, &fenv, &mut cx, Some(ret_ty)).map_err(|c| stray_diag(c, decl.span))?;
        self.coerce(v, ret_ty, result_span(&decl.body)).map(|_| ()).map_err(|c| stray_diag(c, decl.span))
    }

    pub fn lower(&mut self) -> Result<(), Diag> {
        let handlers: Vec<_> = self.handlers.values().map(|h| (h.block.clone(), h.event.clone(), h.funcs.clone())).collect();
        for (block, event, funcs) in handlers {
            let mut cx = Cx::rt(RetKind::EventRoot);
            let sources: Vec<Span> = funcs.iter().map(|(f, _)| f.decl.span).collect();
            for (f, ty) in funcs {
                let fenv = f.env.child();
                fenv.define_at(&f.decl.params[0].name.name, Binding::Val(Val::Struct(ty, Rc::new(Vec::new()))), f.decl.params[0].name.span);
                cx.push();
                let v = self.block(&f.decl.body, &fenv, &mut cx, Some(Ty::Unit)).map_err(|c| stray_diag(c, f.decl.span))?;
                let ops = cx.pop();
                if !matches!(self.ty_of(&v), Ty::Unit | Ty::Never) {
                    return Err(Diag::error(f.decl.span, "an event handler must produce unit"));
                }
                cx.ops.last_mut().unwrap().extend(ops);
            }
            let ops = cx.pop();
            self.lines.push(Line {
                name: event.trim().to_owned(),
                kind: LineKind::Event,
                header: Action::new(&block, &event).default_tags(),
                ops,
                default_is_player: block == "event",
                sources,
            });
        }
        while let Some(key) = self.queue.pop_front() {
            let spec = self.specs[&key].clone();
            self.lower_spec(spec)?;
        }
        // Stored tables are filled before any other Plot Startup code (Question 111).
        if !self.const_tables.is_empty() {
            let init = self.const_table_init()?;
            match self.lines.iter_mut().find(|l| l.kind == LineKind::Event && l.header.block == "game_event" && l.header.action.trim() == "PlotStartup") {
                Some(line) => {
                    let rest = std::mem::take(&mut line.ops);
                    line.ops = init;
                    line.ops.extend(rest);
                }
                None => self.lines.push(Line {
                    name: "PlotStartup".to_owned(),
                    kind: LineKind::Event,
                    header: Action::new("game_event", "PlotStartup").default_tags(),
                    ops: init,
                    default_is_player: false,
                    sources: Vec::new(),
                }),
            }
        }
        Ok(())
    }

    fn lower_spec(&mut self, spec: Spec) -> Result<(), Diag> {
        let decl = spec.func.decl.clone();
        let fenv = spec.func.env.child();
        let mut cx = Cx::rt(RetKind::Function);
        let mut header = Vec::new();
        // A variable passed to a process arrives as a reference to the
        // caller's variable, so a process copies its parameters (`~in.<name>`)
        // into its own variables before anything else runs. Processes start
        // synchronously, so the copy sees the values at spawn time.
        let mut copies = Vec::new();
        let ret_leaves = self.leaf_types_at(spec.ret_ty, decl.span).map_err(|c| stray_diag(c, decl.span))?;
        for (i, _) in ret_leaves.iter().enumerate() {
            let name = format!("~r{i}");
            cx.names.insert(name.clone());
            header.push(DfItem::Param { name: name.clone(), ty: "var", optional: false });
            cx.ret_slots.push(DfItem::line(name));
        }
        cx.ret_ty = spec.ret_ty;
        for ((p, ty), comp) in decl.params.iter().zip(&spec.param_tys).zip(&spec.comp_args) {
            if let Some(v) = comp {
                fenv.define_at(&p.name.name, Binding::Val(v.clone()), p.name.span);
                continue;
            }
            let leaves = self.leaf_types_at(*ty, p.ty.span).map_err(|c| stray_diag(c, p.ty.span))?;
            let paths = self.leaf_paths(*ty, &p.name.name);
            let mut vals = Vec::new();
            // A `mut` parameter is a variable parameter: the caller's own
            // variable for the duration of the call (Question 098).
            if p.mutable {
                for (leaf, path) in leaves.into_iter().zip(paths) {
                    cx.names.insert(path.clone());
                    header.push(DfItem::Param { name: path.clone(), ty: "var", optional: false });
                    vals.push(Val::rt(leaf, DfItem::line(path), false));
                }
                let v = self.rebuild(*ty, &mut vals.into_iter());
                fenv.define_at(&p.name.name, Binding::RtMut { val: v, ty: *ty }, p.name.span);
                continue;
            }
            for (leaf, path) in leaves.into_iter().zip(paths) {
                cx.names.insert(path.clone());
                let param = if spec.process { format!("~in.{path}") } else { path.clone() };
                header.push(DfItem::Param { name: param.clone(), ty: leaf.df_kind().unwrap(), optional: false });
                if spec.process {
                    copies.push(set_var("=", vec![DfItem::line(path.clone()), DfItem::line(param)]));
                }
                vals.push(Val::rt(leaf, DfItem::line(path), false));
            }
            let v = self.rebuild(*ty, &mut vals.into_iter());
            fenv.define_at(&p.name.name, Binding::Val(v), p.name.span);
        }
        if header.len() > 27 {
            return Err(Diag::error(decl.span, format!("`{}` needs {} chest slots; DiamondFire allows 27", spec.name, header.len())));
        }
        for copy in copies {
            cx.action(copy);
        }
        let v = self.block(&decl.body, &fenv, &mut cx, Some(spec.ret_ty)).map_err(|c| stray_diag(c, decl.span))?;
        if !matches!(v, Val::Never) && contains_return(&decl.body) {
            return Err(q011(&decl));
        }
        if !matches!(v, Val::Never) {
            let v = self.coerce(v, spec.ret_ty, result_span(&decl.body)).map_err(|c| stray_diag(c, decl.span))?;
            let mut items = Vec::new();
            self.flatten(v, spec.ret_ty, &mut items, &mut cx, decl.span).map_err(|c| stray_diag(c, decl.span))?;
            for (slot, item) in cx.ret_slots.clone().into_iter().zip(items) {
                cx.action(set_var("=", vec![slot, item]));
            }
        }
        let ops = cx.pop();
        let (kind, header) = if spec.process {
            (LineKind::Process, Action { data: Some(spec.name.clone()), ..Action::new("process", "dynamic").with_args(header) })
        } else {
            (LineKind::Function, Action { data: Some(spec.name.clone()), ..Action::new("func", "").with_args(header) })
        };
        self.lines.push(Line {
            name: spec.name.clone(),
            kind,
            header,
            ops,
            default_is_player: false,
            sources: vec![decl.span],
        });
        Ok(())
    }
}

// ---- helpers -----------------------------------------------------------------

pub fn set_var(action: &str, args: Vec<DfItem>) -> Action {
    Action::new("set_var", action).with_args(args)
}

/// An action whose exact (possibly padded) sign name comes from the dump.
fn exact_action(block: &str, name: &str) -> Action {
    let spec = dump().action(block, name).unwrap_or_else(|| panic!("action dump lacks {block} {name}"));
    Action::new(block, &spec.name).default_tags()
}

fn fmt_num(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 { format!("{}", f as i64) } else { format!("{f}") }
}

fn q011(decl: &FnDecl) -> Diag {
    Diag::error(result_span(&decl.body), format!("`{}` uses `return`, so every path that completes it must `return` too", decl.name.as_deref().unwrap_or("fn")))
        .note("Question 011: a final expression alone is insufficient once a function returns early")
}

/// Does `b` contain a `return` for its own function (ignoring nested fns)?
fn contains_return(b: &Block) -> bool {
    fn expr(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Return(_) => true,
            ExprKind::Fn(_) | ExprKind::StructType(_) | ExprKind::UnionType(_) | ExprKind::EnumType(_) | ExprKind::TraitType(_) => false,
            ExprKind::Field(x, _) | ExprKind::Unary(_, x) => expr(x),
            ExprKind::QualField(x, _, _) => expr(x),
            // `?` returns early, but the function's final value still applies.
            ExprKind::Try(x) | ExprKind::MutArg(x) => expr(x),
            ExprKind::Index(x, i) => expr(x) || expr(i),
            ExprKind::ListLit(items) => items.iter().any(expr),
            ExprKind::TableLit(pairs) => pairs.iter().any(|(k, v)| expr(k) || expr(v)),
            ExprKind::Call(f, args) => expr(f) || args.iter().any(expr),
            ExprKind::StructLit(p, fields) => expr(p) || fields.iter().any(|(_, v)| expr(v)),
            ExprKind::Variant(_, p) => p.as_deref().is_some_and(expr),
            ExprKind::Binary(_, l, r) => expr(l) || expr(r),
            ExprKind::If { cond, then, otherwise, .. } => expr(cond) || block(then) || otherwise.as_deref().is_some_and(expr),
            ExprKind::While { cond, body } => expr(cond) || block(body),
            ExprKind::For { iter, body, .. } => {
                (match iter {
                    ForIter::Range(a, b) => expr(a) || expr(b),
                    ForIter::Expr(x) => expr(x),
                }) || block(body)
            }
            ExprKind::Match { scrutinee, arms } => expr(scrutinee) || arms.iter().any(|a| expr(&a.body)),
            ExprKind::Block(b) => block(b),
            ExprKind::Break(v) => v.as_deref().is_some_and(expr),
            ExprKind::Builtin(_, args) => args.iter().any(expr),
            ExprKind::Dfir(d) => d.args.iter().any(expr),
            ExprKind::Str(parts) => parts.iter().any(|p| matches!(p, StrPart::Expr(x) if expr(x))),
            _ => false,
        }
    }
    fn block(b: &Block) -> bool {
        b.stmts.iter().any(|s| match s {
            Stmt::Let { value, .. } => expr(value),
            Stmt::Expr(e) | Stmt::Discard(e) => expr(e),
            Stmt::Assign { target, value, .. } => expr(target) || expr(value),
        }) || b.tail.as_deref().is_some_and(expr)
    }
    block(b)
}

fn result_span(b: &Block) -> Span {
    b.tail.as_ref().map_or(b.span, |t| t.span)
}

fn is_num_literal(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Float(_) => true,
        ExprKind::Unary(UnOp::Neg, x) => is_num_literal(x),
        _ => false,
    }
}

fn op_is_equality(op: BinOp) -> bool {
    matches!(op, BinOp::Eq | BinOp::Ne)
}

fn mark_volatile(v: Val) -> Val {
    match v {
        Val::Rt(t, Opd::Item { item, .. }) => Val::rt(t, item, true),
        Val::Struct(t, fields) => Val::Struct(t, Rc::new(fields.iter().cloned().map(mark_volatile).collect())),
        Val::RtUnion(t, leaves) => Val::RtUnion(t, Rc::new(leaves.iter().cloned().map(mark_volatile).collect())),
        Val::Union(t, i, Some(p)) => Val::Union(t, i, Some(Box::new(mark_volatile(*p)))),
        other => other,
    }
}

fn field_index(c: &Compiler, v: &Val, field: &Ident) -> R<usize> {
    let Val::Struct(Ty::Struct(sid), _) = v else {
        let t = c.ty_of(v);
        return err(field.span, format!("`{}` has no field `{}`", c.ty_name(t), field.name));
    };
    c.structs[*sid as usize]
        .fields
        .iter()
        .position(|f| f.0 == field.name)
        .ok_or_else(|| Ctrl::Err(Diag::error(field.span, format!("`{}` has no field `{}`", c.structs[*sid as usize].name, field.name))))
}

fn project(v: &Val, path: &[Ident], c: &Compiler) -> R<Val> {
    let mut cur = v.clone();
    for field in path {
        let i = field_index(c, &cur, field)?;
        let Val::Struct(_, fields) = &cur else { unreachable!() };
        cur = fields[i].clone();
    }
    Ok(cur)
}

fn replace_path(v: &Val, path: &[Ident], new: Val, c: &Compiler) -> R<Val> {
    let Some((first, rest)) = path.split_first() else {
        return Ok(new);
    };
    let i = field_index(c, v, first)?;
    let Val::Struct(t, fields) = v else { unreachable!() };
    let mut fields = (**fields).clone();
    fields[i] = replace_path(&fields[i], rest, new, c)?;
    Ok(Val::Struct(*t, Rc::new(fields)))
}

fn stray(c: Ctrl, span: Span) -> Ctrl {
    Ctrl::Err(stray_diag(c, span))
}

fn stray_diag(c: Ctrl, span: Span) -> Diag {
    match c {
        Ctrl::Err(d) => d,
        Ctrl::Break(_) => Diag::error(span, "`break` outside of a loop"),
        Ctrl::Continue => Diag::error(span, "`continue` outside of a loop"),
        Ctrl::Return(_) => Diag::error(span, "`return` outside of a function"),
    }
}

/// Builtin type names. A declaration may not reuse one: inside its file or
/// struct it would hide the type, so `x: f64` there would name the declaration.
const BUILTIN_TYPE_NAMES: [&str; 16] = [
    "i32", "f64", "bool", "str", "type", "DfNum", "DfString", "DfStyled", "DfLocation", "DfVector", "DfSound", "DfParticle", "DfPotion", "DfItem",
    "BuildContext", "DfTarget",
];

fn shadows_builtin_type(ident: &Ident) -> Option<Diag> {
    BUILTIN_TYPE_NAMES.contains(&ident.name.as_str()).then(|| {
        Diag::error(ident.span, format!("`{}` is a builtin type; a declaration can't reuse its name", ident.name))
            .note(format!("it would hide the type in this file or struct, so `x: {}` there would name this declaration instead", ident.name))
    })
}

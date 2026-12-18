//! Types and compile-time/runtime values.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use num_bigint::BigInt;

use crate::ast::{FnDecl, ImplDecl, Item, TraitDecl};
use crate::df::ir::{Action, Item as DfItem};
use crate::source::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Unit,
    Never,
    Bool,
    I32,
    F64,
    Str,
    Type,
    Fn,
    DfNum,
    DfString,
    DfStyled,
    DfLocation,
    DfVector,
    DfSound,
    DfParticle,
    DfPotion,
    DfItem,
    /// Index into `Compiler::lists` (element type).
    DfList(u32),
    /// Index into `Compiler::dicts` (key and value types).
    DfDict(u32),
    /// A compile-time list (Question 101): index into `Compiler::clists`.
    List(u32),
    /// A compile-time enum table (Question 110): index into
    /// `Compiler::tables` (key enum, value type). Its value is a `Val::List`
    /// of the values in option order.
    EnumTable(u32),
    /// Any DiamondFire value: the parts of a struct stored in a collection
    /// (Question 085). Not nameable in source.
    DfAny,
    Struct(u32),
    Union(u32),
    /// The type of an `impl Trait` parameter inside one specialization
    /// (Question 113): index into `Compiler::opaques`. Its values are those of
    /// a concrete type, but only the bound traits' members apply to them.
    Opaque(u32),
    /// Compiler object passed in `BuildContext.DiamondFire`.
    DfTarget,
    /// Compiler object passed in `BuildContext.Native`.
    NativeTarget,
}

impl Ty {
    /// The DiamondFire code-item kind used for a runtime leaf of this type.
    pub fn df_kind(self) -> Option<&'static str> {
        Some(match self {
            Ty::DfNum | Ty::Bool => "num",
            Ty::DfString => "txt",
            Ty::DfStyled => "comp",
            Ty::DfLocation => "loc",
            Ty::DfVector => "vec",
            Ty::DfSound => "snd",
            Ty::DfParticle => "part",
            Ty::DfPotion => "pot",
            Ty::DfItem => "item",
            Ty::DfList(_) => "list",
            Ty::DfDict(_) => "dict",
            Ty::DfAny => "any",
            _ => return None,
        })
    }
}

pub struct StructInfo {
    pub name: String,
    /// Whether `name` came from a binding (as opposed to a placeholder).
    pub named: bool,
    pub fields: Vec<(String, Ty)>,
    pub field_spans: Vec<Span>,
    /// Each field's default value (Question 109), evaluated in `env` when a
    /// literal leaves the field out.
    pub field_defaults: Vec<Option<crate::ast::Expr>>,
    pub decls: IndexMap<String, Item>,
    pub cache: HashMap<String, Val>,
    /// Scope that declarations are evaluated in (contains `Self`).
    pub env: Option<Env>,
    pub is_file: bool,
    /// The file that declares the type (the orphan rule, Question 095).
    pub file: Option<crate::source::FileId>,
}

pub struct TraitInfo {
    pub name: String,
    pub named: bool,
    pub decl: Rc<TraitDecl>,
    /// Scope the trait was declared in (its member types and defaults resolve here).
    pub env: Env,
    /// The operator trait this is, marked with `@lang` in the standard library.
    pub lang: Option<&'static str>,
}

/// A resolved `impl`: the witnesses a type gives for a trait (Question 030).
pub struct ImplInfo {
    pub self_ty: Ty,
    pub trait_id: u32,
    /// The trait's type arguments, defaults filled in (Question 090).
    pub args: Vec<Ty>,
    /// Every trait member: the given witness, or the trait's default.
    pub members: IndexMap<String, Rc<FuncVal>>,
    /// Associated types (Question 093).
    pub assoc: IndexMap<String, Ty>,
    /// Required traits with their arguments, checked once every `impl` seen
    /// so far is resolved (Question 094).
    pub supers: Vec<(u32, Vec<Ty>)>,
    pub supers_checked: bool,
    pub span: Span,
}

/// The hidden type of one `impl Trait` parameter (Question 113), for one
/// concrete argument type.
pub struct OpaqueInfo {
    pub concrete: Ty,
    /// `impl Shape`, as written.
    pub name: String,
}

/// An `impl` block whose trait and type are not evaluated yet.
pub struct PendingImpl {
    pub decl: Rc<ImplDecl>,
    pub env: Env,
    /// Known for `impl` blocks inside a type's body.
    pub self_ty: Option<Ty>,
}

pub struct UnionInfo {
    pub name: String,
    pub named: bool,
    /// Made by the std's `Option` (Question 097): `?` applies to it.
    pub option: bool,
    /// The file that declares the type (the orphan rule, Question 095).
    pub file: Option<crate::source::FileId>,
    pub variants: Vec<(String, Option<Ty>)>,
    /// An `enum` (Question 108): the value type and each option's value,
    /// which is what a runtime value stores instead of a position.
    pub codes: Option<(Ty, Vec<DfItem>)>,
}

#[derive(Clone)]
pub enum Binding {
    /// Immutable binding (`let`, `comp`, parameters).
    Val(Val),
    /// `comp mut`: replaced in place; `depth` is the runtime-control depth at
    /// which it was declared (Question 015).
    CompMut { val: Val, depth: usize },
    /// `let mut` at runtime: leaves are DiamondFire variables.
    RtMut { val: Val, ty: Ty },
}

pub struct Scope {
    pub vars: RefCell<HashMap<String, Binding>>,
    /// Where each local name was declared (for editor tooling).
    pub spans: RefCell<HashMap<String, Span>>,
    pub parent: Option<Env>,
    /// Struct (or file) whose declarations are visible from this scope.
    pub ns: Option<u32>,
}

#[derive(Clone)]
pub struct Env(pub Rc<Scope>);

impl Env {
    pub fn root() -> Env {
        Env(Rc::new(Scope { vars: RefCell::new(HashMap::new()), spans: RefCell::default(), parent: None, ns: None }))
    }
    pub fn child(&self) -> Env {
        Env(Rc::new(Scope { vars: RefCell::new(HashMap::new()), spans: RefCell::default(), parent: Some(self.clone()), ns: None }))
    }
    pub fn ns_child(&self, ns: u32) -> Env {
        Env(Rc::new(Scope { vars: RefCell::new(HashMap::new()), spans: RefCell::default(), parent: Some(self.clone()), ns: Some(ns) }))
    }
    pub fn define(&self, name: &str, binding: Binding) {
        self.0.vars.borrow_mut().insert(name.to_owned(), binding);
    }
    pub fn define_at(&self, name: &str, binding: Binding, span: Span) {
        self.define(name, binding);
        self.0.spans.borrow_mut().insert(name.to_owned(), span);
    }
    pub fn id(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
}

pub struct FuncVal {
    pub decl: Rc<FnDecl>,
    pub env: Env,
}

impl FuncVal {
    pub fn id(&self) -> (usize, usize) {
        (Rc::as_ptr(&self.decl) as usize, self.env.id())
    }
    pub fn name(&self) -> String {
        self.decl.name.clone().unwrap_or_else(|| "<anonymous fn>".into())
    }
}

/// A runtime operand: a code item, or a condition block for `bool`.
#[derive(Clone, Debug)]
pub enum Opd {
    /// `volatile` items (game values, shared or mutable variables, text that
    /// mentions them) may change between evaluation and use.
    Item { item: DfItem, volatile: bool },
    Cond(Box<Action>),
}

#[derive(Clone)]
pub enum Val {
    Unit,
    Never,
    Bool(bool),
    Int(BigInt),
    Float(f64),
    Str(Rc<str>),
    Type(Ty),
    Func(Rc<FuncVal>),
    Struct(Ty, Rc<Vec<Val>>),
    Union(Ty, usize, Option<Box<Val>>),
    Rt(Ty, Opd),
    DfTarget,
    NativeTarget,
    /// A union value whose active alternative is known only at runtime: its
    /// leaves (see `Compiler::leaf_types`).
    RtUnion(Ty, Rc<Vec<Val>>),
    /// A trait (index into `Compiler::traits`).
    Trait(u32),
    /// A compiler-implemented method bound to its receiver.
    Builtin(&'static str, Box<Val>),
    /// A compile-time list (Question 101).
    List(Ty, Rc<Vec<Val>>),
    /// A value seen through an `impl Trait` parameter (Question 113): the
    /// `Ty::Opaque` type and the concrete value.
    Opaque(Ty, Box<Val>),
}

impl Val {
    pub fn rt(ty: Ty, item: DfItem, volatile: bool) -> Val {
        Val::Rt(ty, Opd::Item { item, volatile })
    }
    pub fn is_runtime(&self) -> bool {
        match self {
            Val::Rt(..) => true,
            Val::Struct(_, fields) => fields.iter().any(Val::is_runtime),
            Val::RtUnion(..) => true,
            Val::Union(_, _, Some(p)) => p.is_runtime(),
            Val::Opaque(_, v) => v.is_runtime(),
            _ => false,
        }
    }
    /// Compile-time-known, including constant DF items.
    pub fn is_constant_item(&self) -> bool {
        matches!(self, Val::Rt(_, Opd::Item { item, .. }) if !matches!(item, DfItem::Var { .. } | DfItem::GVal { .. }))
    }
    /// Known at compile time: no runtime part, or only constant DF items,
    /// in a struct's fields too (a particle effect's settings).
    pub fn is_comp_known(&self) -> bool {
        match self {
            Val::Struct(_, fields) => fields.iter().all(Val::is_comp_known),
            Val::Union(_, _, Some(p)) => p.is_comp_known(),
            Val::Opaque(_, v) => v.is_comp_known(),
            v => !v.is_runtime() || v.is_constant_item(),
        }
    }
}

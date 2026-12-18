//! Traits on types: `impl` resolution (Questions 030, 089), operators through
//! std traits (Questions 084, 088, 090) and trait-member lookup (Questions
//! 029, 031–033).

use super::*;

/// The std trait and member that give each binary operator (Question 088:
/// `!=` and the orderings are trait members with overridable defaults).
fn op_trait(op: BinOp) -> (&'static str, &'static str) {
    match op {
        BinOp::Add => ("Add", "add"),
        BinOp::Sub => ("Sub", "sub"),
        BinOp::Mul => ("Mul", "mul"),
        BinOp::Div => ("Div", "div"),
        BinOp::Rem => ("Rem", "rem"),
        BinOp::Eq => ("Equality", "eq"),
        BinOp::Ne => ("Equality", "ne"),
        BinOp::Lt => ("Order", "lt"),
        BinOp::Le => ("Order", "le"),
        BinOp::Gt => ("Order", "gt"),
        BinOp::Ge => ("Order", "ge"),
        BinOp::And | BinOp::Or => unreachable!(),
    }
}

/// The concrete type under any `impl Trait` hidden types.
pub(super) fn opaque_root(opaques: &[OpaqueInfo], mut t: Ty) -> Ty {
    while let Ty::Opaque(o) = t {
        t = opaques[o as usize].concrete;
    }
    t
}

pub(super) const LANG_TRAITS: &[&str] = &["Add", "Sub", "Mul", "Div", "Rem", "Neg", "Equality", "Order"];

/// Whether operators on this type go through traits.
pub(super) fn is_user_ty(t: Ty) -> bool {
    matches!(t, Ty::Struct(_) | Ty::Union(_) | Ty::Opaque(_))
}

impl Compiler {
    /// The operator trait a trait stands for, if `@lang` marked it.
    fn lang_trait(&self, tid: u32) -> Option<&'static str> {
        self.traits[tid as usize].lang
    }

    /// Resolves every `impl` block seen so far.
    pub(super) fn resolve_impls(&mut self) -> R<()> {
        while let Some(p) = self.pending_impls.pop_front() {
            self.resolve_impl(p)?;
        }
        // Required traits (Question 094), once their `impl`s may have been seen.
        for i in 0..self.impls.len() {
            if self.impls[i].supers_checked {
                continue;
            }
            self.impls[i].supers_checked = true;
            let (self_ty, span) = (self.impls[i].self_ty, self.impls[i].span);
            for (stid, sargs) in self.impls[i].supers.clone() {
                if !self.impls.iter().any(|j| j.self_ty == self_ty && j.trait_id == stid && j.args == sargs) {
                    let shown = self.impl_name(self.impls[i].trait_id, &self.impls[i].args.clone(), self_ty);
                    let need = self.impl_name(stid, &sargs, self_ty);
                    let d = Diag::error(span, format!("`{}` implements {shown}, which requires {need}, but `{}` does not implement it", self.ty_name(self_ty), self.ty_name(self_ty)))
                        .note(format!("add `impl {} {{ ... }}` (Question 094)", need.trim_matches('`')));
                    return Err(Ctrl::Err(d));
                }
            }
        }
        Ok(())
    }

    /// The file that declares a type, if it has one (built-in types do not).
    fn type_file(&self, ty: Ty) -> Option<crate::source::FileId> {
        match ty {
            Ty::Struct(sid) => self.structs[sid as usize].file,
            Ty::Union(uid) => self.unions[uid as usize].file,
            _ => None,
        }
    }

    /// `Trait` or `Trait(Args)`: the trait and the arguments written.
    fn trait_ref(&mut self, e: &Expr, env: &Env) -> R<(u32, Option<Vec<Ty>>)> {
        let (callee, args) = match &e.kind {
            ExprKind::Call(c, a) => (&**c, Some(a)),
            _ => (e, None),
        };
        let tid = match self.expr(callee, env, &mut Cx::comp(), None)? {
            Val::Trait(t) => t,
            other => {
                let t = self.ty_of(&other);
                let what = if let Val::Type(t) = other { format!("type `{}`", self.ty_name(t)) } else { format!("a `{}` value", self.ty_name(t)) };
                return err(callee.span, format!("expected a trait, found {what}"));
            }
        };
        let args = match args {
            Some(a) => Some(a.iter().map(|a| self.eval_type(a, env)).collect::<R<Vec<_>>>()?),
            None => None,
        };
        Ok((tid, args))
    }

    /// The trait's full argument list for `self_ty`: written arguments, then
    /// the parameters' defaults (Question 090: `Rhs = Self`).
    fn trait_args(&mut self, tid: u32, given: Vec<Ty>, self_ty: Ty, span: Span) -> R<Vec<Ty>> {
        let decl = self.traits[tid as usize].decl.clone();
        let name = self.traits[tid as usize].name.clone();
        if given.len() > decl.params.len() {
            return err(span, format!("`{name}` takes {} type argument(s), {} given", decl.params.len(), given.len()));
        }
        let denv = self.traits[tid as usize].env.child();
        denv.define("Self", Binding::Val(Val::Type(self_ty)));
        let mut args = Vec::new();
        for (i, (pname, default)) in decl.params.iter().enumerate() {
            let t = match (given.get(i), default) {
                (Some(t), _) => *t,
                (None, Some(d)) => self.eval_type(d, &denv)?,
                (None, None) => return err(span, format!("`{name}` needs a type for `{}`", pname.name)),
            };
            denv.define(&pname.name, Binding::Val(Val::Type(t)));
            args.push(t);
        }
        Ok(args)
    }

    fn resolve_impl(&mut self, p: PendingImpl) -> R<()> {
        let decl = p.decl.clone();
        let self_ty = match p.self_ty {
            Some(t) => t,
            None => self.eval_type(decl.self_ty.as_ref().unwrap(), &p.env)?,
        };
        // Witnesses of a struct's `impl` are named after it (`Big.add`).
        let wenv = match (p.self_ty, self_ty) {
            (Some(_), _) => p.env.clone(),
            (None, Ty::Struct(sid)) => p.env.ns_child(sid),
            (None, _) => p.env.child(),
        };
        if p.self_ty.is_none() {
            wenv.define("Self", Binding::Val(Val::Type(self_ty)));
        }
        let (tid, given) = self.trait_ref(&decl.trait_expr, &wenv)?;
        let args = self.trait_args(tid, given.unwrap_or_default(), self_ty, decl.trait_expr.span)?;
        let tname = self.traits[tid as usize].name.clone();
        let shown = self.impl_name(tid, &args, self_ty);
        // The orphan rule (Question 095): the trait's file, the type's file, or
        // the file of a type among the trait's arguments (`Mul(V2) for DfNum`).
        let here = decl.span.file;
        let local = here == self.traits[tid as usize].decl.span.file
            || std::iter::once(self_ty).chain(args.iter().copied()).any(|t| self.type_file(t) == Some(here));
        if !local {
            let d = Diag::error(decl.span, format!("{shown} for `{}` must be implemented in the file that declares `{tname}`, `{}` or one of the trait's argument types", self.ty_name(self_ty), self.ty_name(self_ty)))
                .note("to give a type from elsewhere a trait from elsewhere, wrap it in a struct of your own (Question 095)");
            return Err(Ctrl::Err(d));
        }
        if self.impls.iter().any(|i| i.self_ty == self_ty && i.trait_id == tid && i.args == args) {
            return err(decl.span, format!("`{}` implements {shown} twice", self.ty_name(self_ty)));
        }
        let tdecl = self.traits[tid as usize].decl.clone();
        // Witnesses written in the block (Question 027: any function value),
        // and associated types (Question 093).
        let mut given: IndexMap<String, (Rc<FuncVal>, Span)> = IndexMap::new();
        let mut assoc: IndexMap<String, Ty> = IndexMap::new();
        for item in &decl.items {
            let Item::Comp { name, value, .. } = item;
            if tdecl.assoc.iter().any(|(a, _)| a.name == name.name) {
                if assoc.contains_key(&name.name) {
                    return err(name.span, format!("`{}` is given twice", name.name));
                }
                let t = self.eval_type(value, &wenv)?;
                assoc.insert(name.name.clone(), t);
                continue;
            }
            if !tdecl.members.iter().any(|m| m.name.name == name.name) {
                return err(name.span, format!("`{tname}` has no member `{}`", name.name));
            }
            if given.contains_key(&name.name) {
                return err(name.span, format!("`{}` is given twice", name.name));
            }
            match self.expr(value, &wenv, &mut Cx::comp(), None)? {
                Val::Func(f) => {
                    given.insert(name.name.clone(), (f, name.span));
                }
                other => {
                    let t = self.ty_of(&other);
                    return err(value.span, format!("the witness for `{}` must be a function, found `{}`", name.name, self.ty_name(t)));
                }
            }
        }
        // Defaults see `Self`, the trait's parameters and every member.
        let denv = self.traits[tid as usize].env.child();
        denv.define("Self", Binding::Val(Val::Type(self_ty)));
        for ((pname, _), t) in tdecl.params.iter().zip(&args) {
            denv.define(&pname.name, Binding::Val(Val::Type(*t)));
        }
        let mut missing = Vec::new();
        for (a, default) in &tdecl.assoc {
            let t = match (assoc.get(&a.name), default) {
                (Some(t), _) => *t,
                (None, Some(d)) => self.eval_type(d, &denv)?,
                (None, None) => {
                    missing.push(format!("`comp {}`", a.name));
                    continue;
                }
            };
            denv.define(&a.name, Binding::Val(Val::Type(t)));
            assoc.insert(a.name.clone(), t);
        }
        let mut supers = Vec::new();
        for s in &tdecl.supers {
            let (stid, sgiven) = self.trait_ref(s, &denv)?;
            let sargs = self.trait_args(stid, sgiven.unwrap_or_default(), self_ty, s.span)?;
            supers.push((stid, sargs));
        }
        let mut members = IndexMap::new();
        for m in &tdecl.members {
            let f = match given.get(&m.name.name) {
                Some((f, span)) => {
                    self.check_witness(m, f, &denv, *span)?;
                    f.clone()
                }
                None if m.has_default => Rc::new(FuncVal { decl: m.decl.clone(), env: denv.clone() }),
                None => {
                    missing.push(format!("`{}`", m.name.name));
                    continue;
                }
            };
            denv.define(&m.name.name, Binding::Val(Val::Func(f.clone())));
            members.insert(m.name.name.clone(), f);
        }
        if !missing.is_empty() {
            let d = Diag::error(decl.span, format!("{shown} for `{}` is missing {}", self.ty_name(self_ty), missing.join(", ")))
                .note("every required trait member needs a witness in the `impl` block (Question 030)");
            return Err(Ctrl::Err(d));
        }
        self.impls.push(ImplInfo { self_ty, trait_id: tid, args, members, assoc, supers, supers_checked: false, span: decl.span });
        Ok(())
    }

    /// The witness's signature must be the trait member's, with `Self` and
    /// the trait's parameters filled in.
    fn check_witness(&mut self, m: &TraitMember, f: &Rc<FuncVal>, denv: &Env, span: Span) -> R<()> {
        let want = &m.decl;
        let have = &f.decl;
        if want.params.len() != have.params.len() {
            return err(span, format!("`{}` takes {} parameter(s) in the trait, but its witness takes {}", m.name.name, want.params.len(), have.params.len()));
        }
        for (w, h) in want.params.iter().zip(&have.params) {
            let wt = self.eval_type(&w.ty, denv)?;
            let ht = self.eval_type(&h.ty, &f.env)?;
            if wt != ht {
                return err(h.ty.span, format!("parameter `{}` of `{}` must be `{}` to match the trait, found `{}`", h.name.name, m.name.name, self.ty_name(wt), self.ty_name(ht)));
            }
        }
        let wr = match &want.ret { Some(t) => self.eval_type(t, denv)?, None => Ty::Unit };
        let hr = match &have.ret { Some(t) => self.eval_type(t, &f.env)?, None => Ty::Unit };
        if wr != hr {
            return err(span, format!("`{}` must return `{}` to match the trait, found `{}`", m.name.name, self.ty_name(wr), self.ty_name(hr)));
        }
        Ok(())
    }

    fn impl_name(&self, tid: u32, args: &[Ty], self_ty: Ty) -> String {
        let t = &self.traits[tid as usize];
        // Trailing arguments equal to `Self` (the usual default) are left out.
        let n = args.iter().rposition(|a| *a != self_ty).map_or(0, |i| i + 1);
        if n == 0 {
            format!("`{}`", t.name)
        } else {
            format!("`{}({})`", t.name, args[..n].iter().map(|a| self.ty_name(*a)).collect::<Vec<_>>().join(", "))
        }
    }

    /// Resolves the remaining `impl` blocks, so unused ones are checked too.
    pub fn check_impls(&mut self) -> Vec<Diag> {
        let mut diags = Vec::new();
        while !self.pending_impls.is_empty() {
            if let Err(Ctrl::Err(d)) = self.resolve_impls() {
                diags.push(d);
            }
        }
        diags
    }

    /// The `impl` of operator trait `lang` for `self_ty` whose right operand
    /// has `rhs`'s type (Question 090).
    fn op_impl(&mut self, lang: &str, self_ty: Ty, rhs: Option<&Val>) -> R<Option<usize>> {
        self.resolve_impls()?;
        let cands: Vec<usize> = (0..self.impls.len())
            .filter(|&i| self.impls[i].self_ty == self_ty && self.lang_trait(self.impls[i].trait_id) == Some(lang))
            .collect();
        let Some(rv) = rhs else { return Ok(cands.first().copied()) };
        let rt = self.ty_of(rv);
        Ok(cands.into_iter().find(|&i| self.impls[i].args.first() == Some(&rt)))
    }

    /// Calls `f` with already evaluated arguments.
    fn call_vals(&mut self, f: &Rc<FuncVal>, recv: Val, rest: Vec<Val>, cx: &mut Cx, span: Span) -> R<Val> {
        let env = self.prelude.child();
        let mut args = Vec::new();
        for (i, v) in rest.into_iter().enumerate() {
            let name = format!("\u{1}arg{i}");
            env.define(&name, Binding::Val(v));
            args.push(Expr { kind: ExprKind::Ident(name), span });
        }
        self.call(f, Some((recv, span, false)), &args, &env, cx, span)
    }

    /// `a op b` where an operand is a user type: the operator's std trait.
    pub(super) fn trait_binary(&mut self, op: BinOp, lv: Val, rv: Val, cx: &mut Cx, span: Span) -> R<Val> {
        let (tname, member) = op_trait(op);
        let (lt, rt) = (self.ty_of(&lv), self.ty_of(&rv));
        let Some(i) = self.op_impl(tname, lt, Some(&rv))? else {
            let (l, r) = (self.ty_name(lt), self.ty_name(rt));
            let shown = if lt == rt { format!("`df.{tname}`") } else { format!("`df.{tname}({r})`") };
            let mut d = Diag::error(span, format!("no `{}` for `{l}` and `{r}`: `{l}` does not implement {shown}", op.symbol()))
                .note("operators come from std traits (Questions 084, 088); mixed operand types are separate implementations (Question 090)");
            if !is_user_ty(lt) && is_user_ty(rt) {
                d = d.note(format!("for `{r}` on the right, `{l}` needs the implementation: `impl df.{tname}({r}) for {l} {{ ... }}`"));
            }
            return Err(Ctrl::Err(d));
        };
        let f = self.impls[i].members[member].clone();
        self.reveal_for(i, member)?;
        self.call_vals(&f, lv, vec![rv], cx, span)
    }

    /// `-x` for a user type: `Neg`.
    pub(super) fn trait_neg(&mut self, v: Val, cx: &mut Cx, span: Span) -> R<Val> {
        let t = self.ty_of(&v);
        let Some(i) = self.op_impl("Neg", t, None)? else {
            return err(span, format!("cannot apply `-` to `{}`: it does not implement `df.Neg`", self.ty_name(t)));
        };
        let f = self.impls[i].members["neg"].clone();
        self.reveal_for(i, "neg")?;
        self.call_vals(&f, v, Vec::new(), cx, span)
    }

    /// Implementations for `ty` with a member named `name` (Question 031).
    pub(super) fn witnesses_named(&mut self, ty: Ty, name: &str) -> R<Vec<usize>> {
        self.resolve_impls()?;
        Ok((0..self.impls.len()).filter(|&i| self.impls[i].self_ty == ty && self.impls[i].members.contains_key(name)).collect())
    }

    /// `recv.name(...)` where `name` is a trait member: one witness, or an
    /// error asking for qualification (Questions 029, 032).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_witness(&mut self, recv: Val, recv_span: Span, recv_place: bool, inherent: bool, found: Vec<usize>, name: &Ident, args: &[Expr], env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let ty = self.ty_of(&recv);
        if inherent || found.len() > 1 {
            let mut origins: Vec<String> = found.iter().map(|&i| self.impl_name(self.impls[i].trait_id, &self.impls[i].args, ty)).collect();
            if inherent {
                origins.insert(0, format!("`{}` itself", self.ty_name(ty)));
            }
            // Spelled with its arguments when the trait is implemented more than once.
            let first = found.first().map(|&i| {
                let tid = self.impls[i].trait_id;
                let several = self.impls.iter().filter(|j| j.self_ty == ty && j.trait_id == tid).count() > 1;
                let t = &self.traits[tid as usize];
                if several && !self.impls[i].args.is_empty() {
                    format!("{}({})", t.name, self.impls[i].args.iter().map(|a| self.ty_name(*a)).collect::<Vec<_>>().join(", "))
                } else {
                    self.impl_name(tid, &self.impls[i].args, ty)
                }
            }).unwrap_or_default();
            let d = Diag::error(name.span, format!("`{}` on `{}` is ambiguous: it comes from {}", name.name, self.ty_name(ty), origins.join(" and ")))
                .note(format!("name the trait: `value.({}).{}(...)` (Questions 029, 032, 033)", first.trim_matches('`'), name.name));
            return Err(Ctrl::Err(d));
        }
        let f = self.impls[found[0]].members[&name.name].clone();
        self.reveal_for(found[0], &name.name)?;
        self.call(&f, Some((recv, recv_span, recv_place)), args, env, cx, span)
    }

    /// `recv.(Trait).name(...)` (Question 033).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_qualified(&mut self, base: &Expr, tr: &Expr, name: &Ident, args: &[Expr], env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let (recv, place) = match self.eval_place(base, env, cx)? {
            Some(v) => (v, true),
            None => (self.expr(base, env, cx, None)?, false),
        };
        let ty = self.ty_of(&recv);
        self.resolve_impls()?;
        let (tid, given) = self.trait_ref(tr, env)?;
        let tname = self.traits[tid as usize].name.clone();
        let cands: Vec<usize> = match given {
            Some(g) => {
                let args = self.trait_args(tid, g, ty, tr.span)?;
                (0..self.impls.len()).filter(|&i| self.impls[i].self_ty == ty && self.impls[i].trait_id == tid && self.impls[i].args == args).collect()
            }
            None => (0..self.impls.len()).filter(|&i| self.impls[i].self_ty == ty && self.impls[i].trait_id == tid).collect(),
        };
        let i = match cands.as_slice() {
            [i] => *i,
            [] => return err(tr.span, format!("`{}` does not implement `{tname}` with these arguments", self.ty_name(ty))),
            _ => return err(tr.span, format!("`{}` implements `{tname}` more than once; give its arguments: `{tname}(...)`", self.ty_name(ty))),
        };
        let Some(f) = self.impls[i].members.get(&name.name).cloned() else {
            return err(name.span, format!("`{tname}` has no member `{}`", name.name));
        };
        self.reveal_for(i, &name.name)?;
        self.call(&f, Some((recv, base.span, place)), args, env, cx, span)
    }

    /// The hidden type of parameter `idx` of `f`, written `impl A + B`, for
    /// an argument of type `concrete` (Question 113). It implements the
    /// bound traits and their required traits, with the concrete type's
    /// witnesses, and nothing else.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn opaque_param(&mut self, f: &Rc<FuncVal>, idx: usize, bounds: &[Expr], fenv: &Env, concrete: Ty, pname: &str, span: Span) -> R<Ty> {
        // The argument may itself be an `impl Trait` value passed on: its
        // bounds are checked against what it shows, but the new hidden type
        // stands for the innermost concrete type, so the callee is compiled
        // once per concrete type however the value got there.
        let root = self.opaque_root(concrete);
        let key = format!("{:?}|{idx}|{root:?}", f.id());
        if let Some(&o) = self.opaque_ids.get(&key) {
            self.opaque_bounds(f, bounds, fenv, concrete, pname, span)?;
            return Ok(Ty::Opaque(o));
        }
        let (names, mut found) = self.opaque_bounds(f, bounds, fenv, concrete, pname, span)?;
        // The innermost type's implementations of the same traits.
        for i in found.iter_mut() {
            let (tid, args) = (self.impls[*i].trait_id, self.impls[*i].args.clone());
            let args: Vec<Ty> = args.into_iter().map(|t| if t == concrete { root } else { t }).collect();
            if let Some(j) = (0..self.impls.len()).find(|&j| self.impls[j].self_ty == root && self.impls[j].trait_id == tid && self.impls[j].args == args) {
                *i = j;
            }
        }
        let concrete = root;
        // Required traits come along (Question 094).
        let mut k = 0;
        while k < found.len() {
            for (stid, sargs) in self.impls[found[k]].supers.clone() {
                if let Some(j) = (0..self.impls.len()).find(|&j| self.impls[j].self_ty == concrete && self.impls[j].trait_id == stid && self.impls[j].args == sargs)
                    && !found.contains(&j)
                {
                    found.push(j);
                }
            }
            k += 1;
        }
        let o = self.opaques.len() as u32;
        let opaque = Ty::Opaque(o);
        self.opaques.push(OpaqueInfo { concrete, name: format!("impl {}", names.join(" + ")) });
        self.opaque_ids.insert(key, o);
        // `Self` in the implementations' arguments and associated types is
        // the hidden type, so `a + b` needs both operands of the same
        // parameter.
        let hide = |t: Ty| if t == concrete { opaque } else { t };
        for i in found {
            let imp = &self.impls[i];
            let copy = ImplInfo {
                self_ty: opaque,
                trait_id: imp.trait_id,
                args: imp.args.iter().map(|t| hide(*t)).collect(),
                members: imp.members.clone(),
                assoc: imp.assoc.iter().map(|(k, t)| (k.clone(), hide(*t))).collect(),
                supers: imp.supers.iter().map(|(t, a)| (*t, a.iter().map(|t| hide(*t)).collect())).collect(),
                supers_checked: true,
                span: imp.span,
            };
            self.impls.push(copy);
        }
        Ok(opaque)
    }

    /// The concrete type under any `impl Trait` hidden types.
    pub(super) fn opaque_root(&self, t: Ty) -> Ty {
        opaque_root(&self.opaques, t)
    }

    /// Checks that `concrete` implements every bound; returns the bounds'
    /// names and `concrete`'s implementations of them.
    #[allow(clippy::too_many_arguments)]
    fn opaque_bounds(&mut self, f: &Rc<FuncVal>, bounds: &[Expr], fenv: &Env, concrete: Ty, pname: &str, span: Span) -> R<(Vec<String>, Vec<usize>)> {
        self.resolve_impls()?;
        let mut names = Vec::new();
        let mut found: Vec<usize> = Vec::new();
        for b in bounds {
            let (tid, given) = self.trait_ref(b, fenv)?;
            let args = self.trait_args(tid, given.unwrap_or_default(), concrete, b.span)?;
            let shown = self.impl_name(tid, &args, concrete);
            let Some(i) = (0..self.impls.len()).find(|&i| self.impls[i].self_ty == concrete && self.impls[i].trait_id == tid && self.impls[i].args == args) else {
                let d = Diag::error(span, format!("`{}` does not implement {shown}, which parameter `{pname}` of `{}` requires", self.ty_name(concrete), f.name()))
                    .note("an `impl Trait` parameter accepts any type implementing the trait (Question 113)");
                return Err(Ctrl::Err(d));
            };
            names.push(shown.trim_matches('`').to_owned());
            found.push(i);
        }
        Ok((names, found))
    }

    /// Before calling member `member` of implementation `i`: when `i` is a
    /// hidden type's, the witness receives concrete values, and its result
    /// is hidden again where the trait's signature returns `Self`.
    fn reveal_for(&mut self, i: usize, member: &str) -> R<()> {
        let opaque = self.impls[i].self_ty;
        let Ty::Opaque(o) = opaque else { return Ok(()) };
        let tid = self.impls[i].trait_id as usize;
        let decl = self.traits[tid].decl.clone();
        let denv = self.traits[tid].env.child();
        denv.define("Self", Binding::Val(Val::Type(opaque)));
        for ((pname, _), t) in decl.params.iter().zip(self.impls[i].args.clone()) {
            denv.define(&pname.name, Binding::Val(Val::Type(t)));
        }
        for (a, t) in self.impls[i].assoc.clone() {
            denv.define(&a, Binding::Val(Val::Type(t)));
        }
        let ret = match decl.members.iter().find(|m| m.name.name == member).and_then(|m| m.decl.ret.clone()) {
            Some(r) => self.eval_type(&r, &denv)?,
            None => Ty::Unit,
        };
        // The witnesses are the innermost concrete type's, when an `impl
        // Trait` value is passed on to another `impl Trait` parameter.
        let concrete = self.opaque_root(self.opaques[o as usize].concrete);
        self.reveal = Some(Reveal { opaque, concrete, hide_result: ret == opaque });
        Ok(())
    }
}

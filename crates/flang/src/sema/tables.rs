//! Compile-time lists and data tables (Questions 086, 101–103): `[a, b]`
//! literals of type `List(T)`, `@for` unrolling, and runtime indexing of a
//! compile-time list (one DiamondFire list per field, built where it is used).

use super::*;

impl Compiler {
    pub(super) fn clist_ty(&mut self, elem: Ty) -> Ty {
        if let Some(i) = self.clists.iter().position(|t| *t == elem) {
            return Ty::List(i as u32);
        }
        self.clists.push(elem);
        Ty::List(self.clists.len() as u32 - 1)
    }

    /// `[a, b, c]`: every element is known during compilation.
    pub(super) fn list_lit(&mut self, items: &[Expr], env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        let mut elem = match want {
            Some(Ty::List(i)) => Some(self.clists[i as usize]),
            _ => None,
        };
        let mut ccx = Cx { comp: true, rt_depth: cx.rt_depth, ..Cx::comp() };
        let mut vals = Vec::new();
        for e in items {
            let v = self.expr(e, env, &mut ccx, elem).map_err(|c| stray(c, e.span))?;
            let v = match elem {
                Some(t) => self.coerce(v, t, e.span)?,
                None => {
                    elem = Some(self.ty_of(&v));
                    v
                }
            };
            if !comp_known(&v) {
                return err(e.span, "a list's elements must be known during compilation (Question 101)");
            }
            vals.push(v);
        }
        let Some(elem) = elem else {
            return err(span, "the element type of `[]` is unknown; give the binding a type such as `List(DfNum)`");
        };
        let ty = self.clist_ty(elem);
        Ok(Val::List(ty, Rc::new(vals)))
    }

    /// `xs.len()` and, on a `comp mut` binding, `xs.push(x)`.
    pub(super) fn clist_method(&mut self, base: &Expr, recv: Val, name: &Ident, args: &[Expr], env: &Env, span: Span) -> R<Val> {
        let Val::List(ty, items) = recv else { unreachable!() };
        let Ty::List(i) = ty else { unreachable!() };
        let elem = self.clists[i as usize];
        match (name.name.as_str(), args) {
            ("len", []) => Ok(Val::Int(BigInt::from(items.len()))),
            ("push", [x]) => {
                let ExprKind::Ident(root) = &base.kind else {
                    return err(base.span, "`push` changes a `comp mut` binding; name it directly");
                };
                let Some((scope_env, Binding::CompMut { depth, .. })) = self.find_binding(env, root) else {
                    return err(base.span, format!("`{root}` is not a `comp mut` binding; a compile-time list is changed by rebinding it (Question 101)"));
                };
                let v = self.expr(x, env, &mut Cx::comp(), Some(elem)).map_err(|c| stray(c, x.span))?;
                let v = self.coerce(v, elem, x.span)?;
                if !comp_known(&v) {
                    return err(x.span, "a list's elements must be known during compilation (Question 101)");
                }
                let mut new = (*items).clone();
                new.push(v);
                scope_env.define(root, Binding::CompMut { val: Val::List(ty, Rc::new(new)), depth });
                Ok(Val::Unit)
            }
            ("len" | "push", _) => err(span, format!("wrong number of arguments to `{}`", name.name)),
            _ => err(name.span, format!("`{}` has no method `{}`; compile-time lists have `len` and `push`", self.ty_name(ty), name.name)),
        }
    }

    /// `xs[i]`: during compilation an element; with a runtime index, a value
    /// read from one list per field (Question 103).
    pub(super) fn clist_index(&mut self, list: Val, index: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let Val::List(ty, items) = list else { unreachable!() };
        let Ty::List(li) = ty else { unreachable!() };
        let elem = self.clists[li as usize];
        let iv = self.expr(index, env, cx, Some(Ty::DfNum))?;
        // A known index: the element itself.
        let known = match &iv {
            Val::Int(n) => Some(n.clone()),
            Val::Rt(_, Opd::Item { item: DfItem::Num(n), .. }) => n.parse::<i64>().ok().map(BigInt::from),
            _ => None,
        };
        if let Some(n) = known {
            return match usize::try_from(&n).ok().and_then(|k| items.get(k)) {
                Some(v) => Ok(v.clone()),
                None => err(index.span, format!("index {n} is outside this list of {} element(s)", items.len())),
            };
        }
        if cx.comp {
            return err(index.span, "this index is only known at runtime");
        }
        let iv = self.coerce(iv, Ty::DfNum, index.span)?;
        let leaves = self.leaf_types_at(elem, span).map_err(|c| match c {
            Ctrl::Err(d) => Ctrl::Err(d.note("indexing a compile-time list with a runtime value needs DiamondFire types in its elements, such as `DfNum` and `DfString` (Question 103)")),
            c => c,
        })?;
        if items.is_empty() {
            return err(span, "indexing an empty list");
        }
        // Each element's runtime values, by field.
        let mut columns: Vec<Vec<DfItem>> = vec![Vec::new(); leaves.len()];
        for v in items.iter() {
            let mut out = Vec::new();
            self.flatten(v.clone(), elem, &mut out, cx, span)?;
            for (col, item) in columns.iter_mut().zip(out) {
                col.push(item);
            }
        }
        let one = Val::rt(Ty::DfNum, DfItem::Num("1".into()), false);
        let pos = self.binary_vals(BinOp::Add, iv, one, cx, span)?;
        let (pos, _, _) = self.item_of(pos, cx, span)?;
        let mut vals = Vec::new();
        for (leaf, col) in leaves.into_iter().zip(columns) {
            // A field that is the same in every element needs no lookup.
            if col.iter().all(|c| *c == col[0]) {
                vals.push(Val::rt(leaf, col[0].clone(), false));
                continue;
            }
            let list = DfItem::line(cx.temp());
            for (k, chunk) in col.chunks(26).enumerate() {
                let mut args = vec![list.clone()];
                args.extend(chunk.iter().cloned());
                cx.action(set_var(if k == 0 { "CreateList" } else { "AppendValue" }, args));
            }
            let t = DfItem::line(cx.temp());
            cx.action(set_var("GetListValue", vec![t.clone(), list, pos.clone()]));
            vals.push(Val::rt(leaf, t, false));
        }
        Ok(self.rebuild(elem, &mut vals.into_iter()))
    }

    /// The values an `@for` (or a compile-time `for`) iterates over.
    pub(super) fn comp_iter(&mut self, iter: &ForIter, env: &Env, span: Span) -> R<Vec<Val>> {
        let mut ccx = Cx::comp();
        match iter {
            ForIter::Range(a, b) => {
                let (Val::Int(start), Val::Int(end)) = (self.expr(a, env, &mut ccx, None)?, self.expr(b, env, &mut ccx, None)?) else {
                    return err(span, "compile-time ranges need integer bounds");
                };
                let mut out = Vec::new();
                let mut i = start;
                while i < end {
                    out.push(Val::Int(i.clone()));
                    i += 1;
                }
                Ok(out)
            }
            ForIter::Expr(e) => match self.expr(e, env, &mut ccx, None).map_err(|c| stray(c, e.span))? {
                Val::List(_, items) => Ok((*items).clone()),
                other => {
                    let t = self.ty_of(&other);
                    err(e.span, format!("`@for` iterates over a compile-time list or range, found `{}`", self.ty_name(t)))
                }
            },
        }
    }

    /// `@for x in xs { body }`: the body once per element (Question 102).
    pub(super) fn unrolled_for(&mut self, var: &Ident, iter: &ForIter, body: &Block, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        for v in self.comp_iter(iter, env, span)? {
            let benv = env.child();
            benv.define_at(&var.name, Binding::Val(v), var.span);
            match self.block(body, &benv, cx, Some(Ty::Unit)) {
                Ok(v) => {
                    if !matches!(self.ty_of(&v), Ty::Unit | Ty::Never) {
                        return err(body.span, "a loop body must produce unit");
                    }
                }
                Err(Ctrl::Continue) if cx.comp => {}
                Err(Ctrl::Break(_)) if cx.comp => break,
                Err(e) => return Err(e),
            }
        }
        Ok(Val::Unit)
    }
}

/// Known during compilation: no runtime variables anywhere in it.
pub(super) fn comp_known(v: &Val) -> bool {
    match v {
        Val::Rt(..) => v.is_constant_item(),
        Val::RtUnion(..) => false,
        Val::Struct(_, fields) => fields.iter().all(comp_known),
        Val::Union(_, _, p) => p.as_deref().is_none_or(comp_known),
        Val::List(_, items) => items.iter().all(comp_known),
        _ => true,
    }
}

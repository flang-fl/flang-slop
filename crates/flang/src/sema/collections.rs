//! DiamondFire lists and dictionaries (Question 085): how values are stored
//! in them, their methods (written in the standard library and found through
//! `@lang("DfList", ...)` and `@lang("DfDict", ...)`), indexing (Question 099)
//! and `mut` places (Question 098).

use super::*;

impl Compiler {
    pub(super) fn dict_ty(&mut self, key: Ty, value: Ty) -> Ty {
        if let Some(i) = self.dicts.iter().position(|t| *t == (key, value)) {
            return Ty::DfDict(i as u32);
        }
        self.dicts.push((key, value));
        Ty::DfDict(self.dicts.len() as u32 - 1)
    }

    /// How a value of `ty` is stored in a collection: `None` when it is stored
    /// as its one runtime value (a single-field struct as that field), else
    /// the dictionary entries it is split into: a struct's fields, or a
    /// tagged union's `tag` and payloads (Question 085).
    fn elem_parts(&self, ty: Ty, span: Span) -> R<Option<Vec<(String, Ty)>>> {
        let leaves = self.leaf_types_at(ty, span)?;
        if leaves.is_empty() {
            return err(span, format!("`{}` has no runtime value to store in a list or dictionary", self.ty_name(ty)));
        }
        if leaves.len() == 1 {
            return Ok(None);
        }
        let has_leaves = |t: &Ty| self.leaf_count(*t) > 0;
        Ok(Some(match ty {
            Ty::Struct(sid) => self.structs[sid as usize].fields.iter().filter(|(_, t)| has_leaves(t)).cloned().collect(),
            Ty::Union(uid) => {
                let mut parts = vec![("tag".to_owned(), Ty::DfNum)];
                for (n, p) in &self.unions[uid as usize].variants {
                    if let Some(p) = p.filter(has_leaves) {
                        parts.push((n.clone(), p));
                    }
                }
                parts
            }
            _ => unreachable!("only structs and unions have several leaves"),
        }))
    }

    /// The type of `ty`'s stored form.
    pub(super) fn elem_ty(&mut self, ty: Ty, span: Span) -> R<Ty> {
        Ok(match self.elem_parts(ty, span)? {
            None => self.leaf_types_at(ty, span)?[0],
            Some(_) => self.dict_ty(Ty::DfString, Ty::DfAny),
        })
    }

    /// A value in its stored form: one DiamondFire value.
    pub(super) fn elem_encode(&mut self, v: Val, ty: Ty, cx: &mut Cx, span: Span) -> R<Val> {
        let leaves = self.leaf_types_at(ty, span)?;
        let mut items = Vec::new();
        self.flatten(v, ty, &mut items, cx, span)?;
        let Some(parts) = self.elem_parts(ty, span)? else {
            return Ok(Val::rt(leaves[0], items.remove(0), false));
        };
        let mut leaves = items.into_iter().zip(leaves).map(|(i, t)| Val::rt(t, i, false));
        let dict = DfItem::line(cx.temp());
        let mut sets = Vec::new();
        for (key, pty) in parts {
            let pv = self.rebuild(pty, &mut leaves);
            let stored = self.elem_encode(pv, pty, cx, span)?;
            let (item, _, _) = self.item_of(stored, cx, span)?;
            sets.push(set_var("SetDictValue", vec![dict.clone(), DfItem::Txt(key), item]));
        }
        cx.action(set_var("CreateDict", vec![dict.clone()]));
        for s in sets {
            cx.action(s);
        }
        let dty = self.dict_ty(Ty::DfString, Ty::DfAny);
        Ok(Val::rt(dty, dict, false))
    }

    /// A value of `ty` from its stored form.
    pub(super) fn elem_decode(&mut self, raw: Val, ty: Ty, cx: &mut Cx, span: Span) -> R<Val> {
        let (item, _, _) = self.item_of(raw, cx, span)?;
        let Some(parts) = self.elem_parts(ty, span)? else {
            let leaf = self.leaf_types_at(ty, span)?[0];
            return Ok(self.rebuild(ty, &mut std::iter::once(Val::rt(leaf, item, false))));
        };
        let mut leaves = Vec::new();
        for (key, pty) in parts {
            let st = self.elem_ty(pty, span)?;
            let t = DfItem::line(cx.temp());
            cx.action(set_var("GetDictValue", vec![t.clone(), item.clone(), DfItem::Txt(key)]));
            let pv = self.elem_decode(Val::rt(st, t, false), pty, cx, span)?;
            let mut items = Vec::new();
            self.flatten(pv, pty, &mut items, cx, span)?;
            let tys = self.leaf_types_at(pty, span)?;
            leaves.extend(items.into_iter().zip(tys).map(|(i, t)| Val::rt(t, i, false)));
        }
        Ok(self.rebuild(ty, &mut leaves.into_iter()))
    }

    /// The struct whose declarations are the methods of a list or dictionary
    /// type, made by the std's `@lang` type function.
    fn collection_methods(&mut self, ty: Ty, span: Span) -> R<u32> {
        let (f, tys, what) = match ty {
            Ty::DfList(i) => (self.lang_list.clone(), vec![self.lists[i as usize]], "DfList"),
            Ty::DfDict(i) => {
                let (k, v) = self.dicts[i as usize];
                (self.lang_dict.clone(), vec![k, v], "DfDict")
            }
            _ => unreachable!(),
        };
        let f = match f {
            Some(f) => Some(f),
            None => {
                self.eval_lang_items(span)?;
                if what == "DfList" { self.lang_list.clone() } else { self.lang_dict.clone() }
            }
        };
        let Some(f) = f else {
            return err(span, format!("`{what}` has no methods: the standard library does not mark them with `@lang(\"{what}\", ...)`"));
        };
        let env = self.prelude.child();
        let mut args = Vec::new();
        for (i, t) in tys.into_iter().enumerate() {
            let name = format!("\u{1}ty{i}");
            env.define(&name, Binding::Val(Val::Type(t)));
            args.push(Expr { kind: ExprKind::Ident(name), span });
        }
        match self.call(&f, None, &args, &env, &mut Cx::comp(), span)? {
            Val::Type(Ty::Struct(sid)) => Ok(sid),
            _ => err(span, format!("`@lang(\"{what}\", ...)` must make a struct type")),
        }
    }

    /// Evaluates every loaded file's `comp X = @lang(...)` declarations, which
    /// are otherwise evaluated only when used by name.
    fn eval_lang_items(&mut self, span: Span) -> R<()> {
        for sid in 0..self.structs.len() as u32 {
            if !self.structs[sid as usize].is_file {
                continue;
            }
            let names: Vec<String> = self.structs[sid as usize]
                .decls
                .iter()
                .filter(|(_, item)| {
                    let Item::Comp { value, .. } = item;
                    matches!(&value.kind, ExprKind::Builtin(b, _) if b.name == "lang")
                })
                .map(|(n, _)| n.clone())
                .collect();
            for n in names {
                self.struct_decl(sid, &n, span)?;
            }
        }
        Ok(())
    }

    pub(super) fn is_collection(ty: Ty) -> bool {
        matches!(ty, Ty::DfList(_) | Ty::DfDict(_))
    }

    /// `recv.name(args)` on a list or dictionary.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_collection_method(&mut self, recv: Val, recv_span: Span, recv_place: bool, name: &Ident, args: &[Expr], env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let ty = self.ty_of(&recv);
        let sid = self.collection_methods(ty, name.span)?;
        if name.name == COMPLETION_SENTINEL {
            self.complete_members(&Val::Type(Ty::Struct(sid)));
            return err(name.span, "completion");
        }
        let Some(item) = self.structs[sid as usize].decls.get(&name.name) else {
            return err(name.span, format!("`{}` has no method `{}`", self.ty_name(ty), name.name));
        };
        self.refs.push((name.span, item.name().span));
        let Val::Func(f) = self.struct_decl(sid, &name.name, name.span)? else {
            return err(name.span, format!("`{}` is not a method", name.name));
        };
        self.call(&f, Some((recv, recv_span, recv_place)), args, env, cx, span)
    }

    /// `xs[i]`, `d[k]` (Question 099): the collection's `index` method.
    pub(super) fn index_expr(&mut self, base: &Expr, index: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let recv = self.expr(base, env, cx, None)?;
        if let Val::List(Ty::EnumTable(_), _) = recv {
            return self.table_index(recv, base, index, env, cx, span);
        }
        if let Val::List(..) = recv {
            return self.clist_index(recv, index, env, cx, span);
        }
        let ty = self.ty_of(&recv);
        // A type with its own `index`, such as a storage handle (Question 100).
        if let Ty::Struct(sid) = ty
            && !matches!(recv, Val::Type(_))
            && self.structs[sid as usize].decls.contains_key("index")
            && let Val::Func(f) = self.struct_decl(sid, "index", index.span)?
        {
            return self.call(&f, Some((recv, base.span, false)), std::slice::from_ref(index), env, cx, span);
        }
        if !Self::is_collection(ty) {
            return err(base.span, format!("`{}` cannot be indexed; only `DfList`, `DfDict` and storage handles can", self.ty_name(ty)));
        }
        let name = Ident { name: "index".into(), span: index.span };
        self.call_collection_method(recv, base.span, false, &name, std::slice::from_ref(index), env, cx, span)
    }

    /// `xs[i] = v` and `xs[i] op= v`: the collection's `set` method.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn assign_index(&mut self, base: &Expr, index: &Expr, op: Option<BinOp>, value: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let Some(recv) = self.eval_place(base, env, cx)? else {
            let recv = self.expr(base, env, cx, None)?;
            let ty = self.ty_of(&recv);
            if !Self::is_collection(ty) {
                return err(base.span, format!("`{}` cannot be indexed; only `DfList`, `DfDict` and storage handles can", self.ty_name(ty)));
            }
            return err(base.span, "can only change an element of a variable declared with `let mut`, one of its fields, a `mut` parameter, or a stored value (Questions 013, 098, 100)");
        };
        let ty = self.ty_of(&recv);
        if !Self::is_collection(ty) {
            return err(base.span, format!("`{}` cannot be indexed; only `DfList`, `DfDict` and storage handles can", self.ty_name(ty)));
        }
        let (key, elem) = match ty {
            Ty::DfList(i) => (Ty::DfNum, self.lists[i as usize]),
            Ty::DfDict(i) => self.dicts[i as usize],
            _ => unreachable!(),
        };
        // The index is evaluated once, also for `xs[i] += v`.
        let iv = self.expr(index, env, cx, Some(key))?;
        let iv = self.coerce(iv, key, index.span)?;
        let iv = self.stabilize(iv, cx);
        let want = if op.is_some() && traits::is_user_ty(elem) && is_num_literal(value) { Ty::DfNum } else { elem };
        let rhs = self.expr(value, env, cx, Some(want))?;
        let rhs = self.coerce(rhs, want, value.span)?;
        let henv = env.child();
        let new = match op {
            Some(op) => {
                let i = hidden(&henv, "\u{1}idx", iv.clone(), span);
                let old = self.call_collection_method(recv.clone(), base.span, false, &Ident { name: "index".into(), span }, &[i], &henv, cx, span)?;
                self.binary_vals(op, old, rhs, cx, span)?
            }
            None => rhs,
        };
        let args = [hidden(&henv, "\u{1}set0", iv, span), hidden(&henv, "\u{1}set1", new, span)];
        self.call_collection_method(recv, base.span, true, &Ident { name: "set".into(), span }, &args, &henv, cx, span)
    }
}

/// An expression that reads `v`, through a hidden binding in `env` (a scope
/// made for the call).
fn hidden(env: &Env, name: &str, v: Val, span: Span) -> Expr {
    env.define(name, Binding::Val(v));
    Expr { kind: ExprKind::Ident(name.into()), span }
}

/// The names of the variables a value's leaves are.
pub(super) fn var_names(v: &Val, out: &mut Vec<String>) {
    match v {
        Val::Rt(_, Opd::Item { item: DfItem::Var { name, .. }, .. }) => out.push(name.clone()),
        Val::Struct(_, fields) => fields.iter().for_each(|f| var_names(f, out)),
        Val::RtUnion(_, leaves) => leaves.iter().for_each(|f| var_names(f, out)),
        Val::Union(_, _, Some(p)) => var_names(p, out),
        _ => {}
    }
}

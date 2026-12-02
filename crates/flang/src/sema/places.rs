//! Mutable places (Questions 098, 100): what may be assigned, changed through
//! a `mut self` method, or passed as a `mut` argument, including the places
//! that `-> mut` functions return (a storage handle's `index`).

use super::*;

impl Compiler {
    /// Evaluates `e` as a mutable place if it is one: a `let mut` variable or
    /// `mut` parameter, a storage variable (`@var`), a field of a place, a call
    /// to a `-> mut` function, or `handle[key]`. Otherwise evaluates nothing
    /// and returns `None`.
    pub(super) fn eval_place(&mut self, e: &Expr, env: &Env, cx: &mut Cx) -> R<Option<Val>> {
        match &e.kind {
            ExprKind::Ident(n) => match self.find_binding(env, n) {
                Some((_, Binding::RtMut { .. })) => Ok(Some(self.expr(e, env, cx, None)?)),
                _ => Ok(None),
            },
            ExprKind::Builtin(n, _) if n.name == "var" => Ok(Some(self.expr(e, env, cx, None)?)),
            ExprKind::Field(base, field) => {
                if !self.may_be_place(base, env) {
                    return Ok(None);
                }
                let Some(bv) = self.eval_place(base, env, cx)? else { return Ok(None) };
                let is_field = matches!(self.ty_of(&bv), Ty::Struct(sid) if self.structs[sid as usize].fields.iter().any(|f| f.0 == field.name));
                if !is_field {
                    return Ok(None);
                }
                Ok(Some(self.member(bv, field)?))
            }
            ExprKind::Call(callee, args) => {
                let Some((f, recv)) = self.place_fn(callee, env, cx)? else { return Ok(None) };
                Ok(Some(self.call(&f, recv, args, env, cx, e.span)?))
            }
            ExprKind::Index(base, index) => {
                if !is_path(base) {
                    return Ok(None);
                }
                // Reading a path has no effects, so it may be read again.
                let bv = self.expr(base, env, cx, None)?;
                match self.mut_method(&bv, "index")? {
                    Some(f) => Ok(Some(self.call(&f, Some((bv, base.span, false)), std::slice::from_ref(index), env, cx, e.span)?)),
                    None => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    /// As `eval_place`, for an assignment target that is not a variable or a
    /// field chain of one (those are assigned by name).
    pub(super) fn eval_place_unless_local(&mut self, target: &Expr, env: &Env, cx: &mut Cx) -> R<Option<Val>> {
        if is_path(target) {
            return Ok(None);
        }
        self.eval_place(target, env, cx)
    }

    /// Whether `e` could be a place, without evaluating anything (a
    /// field chain over something `eval_place` accepts).
    fn may_be_place(&self, e: &Expr, env: &Env) -> bool {
        match &e.kind {
            ExprKind::Ident(n) => matches!(self.find_binding(env, n), Some((_, Binding::RtMut { .. }))),
            ExprKind::Builtin(n, _) => n.name == "var",
            ExprKind::Field(b, _) => self.may_be_place(b, env),
            ExprKind::Call(..) | ExprKind::Index(..) => true,
            _ => false,
        }
    }

    /// The `-> mut` method `name` of a struct value, if it has one.
    fn mut_method(&mut self, v: &Val, name: &str) -> R<Option<Rc<FuncVal>>> {
        let Ty::Struct(sid) = self.ty_of(v) else { return Ok(None) };
        if matches!(v, Val::Type(_)) || !self.structs[sid as usize].decls.contains_key(name) {
            return Ok(None);
        }
        match self.struct_decl(sid, name, Span::default())? {
            Val::Func(f) if f.decl.ret_mut => Ok(Some(f)),
            _ => Ok(None),
        }
    }

    /// The `-> mut` function a call's callee names, with its receiver.
    #[allow(clippy::type_complexity)]
    fn place_fn(&mut self, callee: &Expr, env: &Env, cx: &mut Cx) -> R<Option<(Rc<FuncVal>, Option<(Val, Span, bool)>)>> {
        match &callee.kind {
            ExprKind::Ident(_) => match self.expr(callee, env, cx, None)? {
                Val::Func(f) if f.decl.ret_mut => Ok(Some((f, None))),
                _ => Ok(None),
            },
            ExprKind::Field(base, name) if is_path(base) => {
                let recv_place = self.may_be_place(base, env);
                let bv = self.expr(base, env, cx, None)?;
                if let Some(f) = self.mut_method(&bv, &name.name)? {
                    return Ok(Some((f, Some((bv, base.span, recv_place)))));
                }
                // A function of a file (`lib.slot(...)`).
                if let Ty::Struct(sid) = self.ty_of(&bv)
                    && self.structs[sid as usize].is_file
                    && self.structs[sid as usize].decls.contains_key(&name.name)
                    && let Val::Func(f) = self.struct_decl(sid, &name.name, name.span)?
                    && f.decl.ret_mut
                {
                    return Ok(Some((f, None)));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// The body of a `-> mut` function: its statements, then the place it
    /// ends with.
    pub(super) fn block_place(&mut self, b: &Block, env: &Env, cx: &mut Cx, ret_ty: Ty) -> R<Val> {
        let env = env.child();
        for stmt in &b.stmts {
            if matches!(self.stmt(stmt, &env, cx)?, Val::Never) {
                return err(b.span, "a `-> mut` function must end with a place, not leave early");
            }
        }
        let Some(tail) = &b.tail else {
            return err(b.span, "a `-> mut` function must end with a place");
        };
        let Some(place) = self.eval_place(tail, &env, cx)? else {
            return err(
                tail.span,
                "a `-> mut` function must end with a place: a `mut` parameter or one of its fields, a storage variable (`@var`), or another `-> mut` call (Question 100)",
            );
        };
        let t = self.ty_of(&place);
        if t != ret_ty {
            return err(tail.span, format!("this place is `{}`, but the function returns `mut {}`", self.ty_name(t), self.ty_name(ret_ty)));
        }
        Ok(place)
    }
}

/// A name or a chain of fields: reading it has no effects.
fn is_path(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ident(_) => true,
        ExprKind::Field(b, _) => is_path(b),
        _ => false,
    }
}

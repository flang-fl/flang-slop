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
        // Its runtime form, where a value holding it is stored (Question 111).
        self.list_ty(elem);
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
        if items.is_empty() {
            return err(span, "indexing an empty list");
        }
        let one = Val::rt(Ty::DfNum, DfItem::Num("1".into()), false);
        let pos = self.binary_vals(BinOp::Add, iv, one, cx, span)?;
        let (pos, _, _) = self.item_of(pos, cx, span)?;
        self.read_columns(&items, elem, pos, cx, span)
    }

    /// The element at DiamondFire (1-based) position `pos`: one list per
    /// field that differs between elements, built here (Question 103).
    fn read_columns(&mut self, items: &[Val], elem: Ty, pos: DfItem, cx: &mut Cx, span: Span) -> R<Val> {
        let leaves = self.leaf_types_at(elem, span).map_err(|c| match c {
            Ctrl::Err(d) => Ctrl::Err(d.note("indexing a compile-time list with a runtime value needs DiamondFire types in its elements, such as `DfNum` and `DfString` (Question 103)")),
            c => c,
        })?;
        // Each element's runtime values, by field.
        let mut columns: Vec<Vec<DfItem>> = vec![Vec::new(); leaves.len()];
        for v in items.iter() {
            let mut out = Vec::new();
            self.flatten(v.clone(), elem, &mut out, cx, span)?;
            for (col, item) in columns.iter_mut().zip(out) {
                col.push(item);
            }
        }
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

    /// `EnumTable(K, V)`: `K` must be an `enum DfString` (Question 110).
    pub(super) fn table_ty(&mut self, key: Ty, value: Ty, span: Span) -> R<Ty> {
        self.check_table_key(key, span)?;
        if let Some(i) = self.tables.iter().position(|t| *t == (key, value)) {
            return Ok(Ty::EnumTable(i as u32));
        }
        self.tables.push((key, value));
        Ok(Ty::EnumTable(self.tables.len() as u32 - 1))
    }

    fn check_table_key(&self, key: Ty, span: Span) -> R<()> {
        let text_enum = matches!(key, Ty::Union(uid) if matches!(&self.unions[uid as usize].codes, Some((Ty::DfString, _))));
        if !text_enum {
            return err(span, format!("an enum table's keys must be an `enum DfString`, found `{}` (Question 110)", self.ty_name(key)));
        }
        Ok(())
    }

    /// `[.A => a, .B => b]`: a value for every option of the key enum, kept
    /// in option order (Question 110).
    pub(super) fn table_lit(&mut self, pairs: &[(Expr, Expr)], env: &Env, cx: &mut Cx, want: Option<Ty>, span: Span) -> R<Val> {
        let mut ccx = Cx { comp: true, rt_depth: cx.rt_depth, ..Cx::comp() };
        let (mut key_ty, mut value_ty) = match want {
            Some(Ty::EnumTable(i)) => {
                let (k, v) = self.tables[i as usize];
                (Some(k), Some(v))
            }
            _ => (None, None),
        };
        let mut entries: Vec<(usize, Val)> = Vec::new();
        for (k, v) in pairs {
            let kv = self.expr(k, env, &mut ccx, key_ty).map_err(|c| match stray(c, k.span) {
                Ctrl::Err(d) if key_ty.is_none() => Ctrl::Err(d.note("give the binding its type, `comp T: EnumTable(Key, Value) = [...]`, or write the first key as `Key.Option`")),
                c => c,
            })?;
            let kt = self.ty_of(&kv);
            if key_ty.is_none() {
                self.check_table_key(kt, k.span)?;
                key_ty = Some(kt);
            }
            let kv = self.coerce(kv, key_ty.unwrap(), k.span)?;
            let Val::Union(_, idx, None) = kv else {
                return err(k.span, "a table key must be one of the enum's options");
            };
            if entries.iter().any(|e| e.0 == idx) {
                let Some(Ty::Union(u)) = key_ty else { unreachable!() };
                let name = self.unions[u as usize].variants[idx].0.clone();
                return err(k.span, format!("`.{name}` is in this table twice"));
            }
            let vv = self.expr(v, env, &mut ccx, value_ty).map_err(|c| stray(c, v.span))?;
            let vv = match value_ty {
                Some(t) => self.coerce(vv, t, v.span)?,
                None => {
                    value_ty = Some(self.ty_of(&vv));
                    vv
                }
            };
            if !comp_known(&vv) {
                return err(v.span, "a table's values must be known during compilation (Question 110)");
            }
            entries.push((idx, vv));
        }
        let (Some(key_ty), Some(value_ty)) = (key_ty, value_ty) else {
            return err(span, "an empty table; give the binding a type such as `EnumTable(Key, Value)`");
        };
        let Ty::Union(uid) = key_ty else { unreachable!() };
        let options: Vec<String> = self.unions[uid as usize].variants.iter().map(|v| v.0.clone()).collect();
        let missing: Vec<String> = (0..options.len()).filter(|i| !entries.iter().any(|e| e.0 == *i)).map(|i| format!(".{}", options[i])).collect();
        if !missing.is_empty() {
            return err(span, format!("this table has no value for {} (every option of `{}` needs one, Question 110)", missing.join(", "), self.ty_name(key_ty)));
        }
        entries.sort_by_key(|e| e.0);
        let ty = self.table_ty(key_ty, value_ty, span)?;
        Ok(Val::List(ty, Rc::new(entries.into_iter().map(|e| e.1).collect())))
    }

    /// `table.len()`, `table.values()` (a `List(V)` in option order).
    pub(super) fn table_method(&mut self, table: Val, name: &Ident, args: &[Expr], span: Span) -> R<Val> {
        let Val::List(ty @ Ty::EnumTable(ti), items) = table else { unreachable!() };
        let (_, value) = self.tables[ti as usize];
        match (name.name.as_str(), args) {
            ("len", []) => Ok(Val::Int(BigInt::from(items.len()))),
            ("values", []) => {
                let lt = self.clist_ty(value);
                Ok(Val::List(lt, items))
            }
            ("len" | "values", _) => err(span, format!("`{}` takes no arguments", name.name)),
            _ => err(name.span, format!("`{}` has no method `{}`; enum tables have `len` and `values`", self.ty_name(ty), name.name)),
        }
    }

    /// `table[key]`: with a known key, its value. With a runtime key, the
    /// entry's game variables, `~const/<table>/<key>.<field>`, stored once at
    /// Plot Startup (Question 111): reading a field costs no block.
    pub(super) fn table_index(&mut self, table: Val, base: &Expr, index: &Expr, env: &Env, cx: &mut Cx, span: Span) -> R<Val> {
        let Val::List(Ty::EnumTable(ti), items) = table.clone() else { unreachable!() };
        let (key, value) = self.tables[ti as usize];
        let kv = self.expr(index, env, cx, Some(key))?;
        let kv = self.coerce(kv, key, index.span)?;
        if let Val::Union(_, idx, None) = kv {
            return Ok(items[idx].clone());
        }
        if cx.comp {
            return err(index.span, "this key is only known at runtime");
        }
        let leaves = self.leaf_types_at(value, span).map_err(|c| match c {
            Ctrl::Err(d) => Ctrl::Err(d.note("looking a table up with a runtime key needs DiamondFire types in its values, such as `DfNum` and `DfString` (Question 103)")),
            c => c,
        })?;
        let Ty::Union(uid) = key else { unreachable!() };
        let codes = self.unions[uid as usize].codes.clone().map(|c| c.1).unwrap_or_default();
        let keys: Vec<String> = codes
            .iter()
            .map(|c| match c {
                DfItem::Txt(t) => t.clone(),
                other => other.display(),
            })
            .collect();
        let name = self.const_table(&table, base, value, keys, span);
        // The key, as a variable whose text names the entry.
        let kv = self.elem_encode(kv, key, cx, span)?;
        let (k, _, _) = self.item_of(kv, cx, span)?;
        let k = match k {
            DfItem::Var { name, .. } => name,
            other => {
                let t = cx.temp();
                cx.action(set_var("=", vec![DfItem::line(t.clone()), other]));
                t
            }
        };
        let paths = self.leaf_paths(value, "");
        let vals: Vec<Val> = leaves
            .into_iter()
            .zip(paths)
            .map(|(leaf, path)| Val::rt(leaf, DfItem::Var { name: format!("~const/{name}/%var({k}){path}"), scope: crate::df::ir::Scope::Game }, false))
            .collect();
        Ok(self.rebuild(value, &mut vals.into_iter()))
    }

    /// The name of `table`'s stored copy, registering it the first time: the
    /// binding's name, made unique.
    fn const_table(&mut self, table: &Val, base: &Expr, value_ty: Ty, keys: Vec<String>, span: Span) -> String {
        let key = self.key(table);
        if let Some(t) = self.const_tables.iter().find(|t| t.key == key) {
            return t.name.clone();
        }
        let stem = match &base.kind {
            ExprKind::Ident(n) => n.clone(),
            ExprKind::Field(_, f) => f.name.clone(),
            _ => "table".to_owned(),
        };
        let mut name = stem.clone();
        let mut n = 2;
        while self.const_tables.iter().any(|t| t.name == name) {
            name = format!("{stem}{n}");
            n += 1;
        }
        let Val::List(_, items) = table else { unreachable!() };
        let entries = keys.into_iter().zip(items.iter().cloned()).collect();
        self.const_tables.push(ConstTable { key, name: name.clone(), value_ty, entries, span });
        name
    }

    /// Code that stores every registered table in its game variables, run
    /// first in the Plot Startup event (Question 111).
    pub(super) fn const_table_init(&mut self) -> Result<Vec<Op>, Diag> {
        let mut cx = Cx::rt(RetKind::EventRoot);
        let tables: Vec<_> = self.const_tables.iter().map(|t| (t.name.clone(), t.value_ty, t.entries.clone(), t.span)).collect();
        for (name, ty, entries, span) in tables {
            let paths = self.leaf_paths(ty, "");
            for (key, v) in entries {
                let mut items = Vec::new();
                self.flatten(v, ty, &mut items, &mut cx, span).map_err(|c| stray_diag(c, span))?;
                for (item, path) in items.into_iter().zip(&paths) {
                    let var = DfItem::Var { name: format!("~const/{name}/{key}{path}"), scope: crate::df::ir::Scope::Game };
                    cx.action(set_var("=", vec![var, item]));
                }
            }
        }
        Ok(cx.pop())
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

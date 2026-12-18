//! Hand-written recursive-descent parser with precedence climbing.

use std::rc::Rc;

use num_bigint::BigInt;

use crate::ast::*;
use crate::lexer::{Tok, lex};
use crate::source::{DResult, Diag, FileId, Span};

pub fn parse_file(file: FileId, text: &str) -> DResult<File> {
    let tokens = lex(file, text, 0)?;
    let end = Span::new(file, text.len(), text.len());
    let mut parser = Parser { tokens, pos: 0, end, file };
    let mut items = Vec::new();
    let mut impls = Vec::new();
    while !parser.at_end() {
        if parser.is(&Tok::Impl) {
            impls.push(Rc::new(parser.impl_decl(true)?));
        } else {
            items.push(parser.item()?);
        }
    }
    Ok(File { items, impls })
}

struct Parser {
    tokens: Vec<(Tok, Span)>,
    pos: usize,
    end: Span,
    file: FileId,
}

impl Parser {
    fn at_end(&self) -> bool {
        self.pos >= self.tokens.len()
    }
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos).map(|(t, _)| t)
    }
    fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.tokens.get(self.pos + n).map(|(t, _)| t)
    }
    fn span(&self) -> Span {
        self.tokens.get(self.pos).map(|(_, s)| *s).unwrap_or(self.end)
    }
    fn prev_span(&self) -> Span {
        self.tokens.get(self.pos.wrapping_sub(1)).map(|(_, s)| *s).unwrap_or(self.end)
    }
    fn is(&self, tok: &Tok) -> bool {
        self.peek() == Some(tok)
    }
    fn eat(&mut self, tok: &Tok) -> bool {
        if self.is(tok) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn bump(&mut self) -> (Tok, Span) {
        let token = self.tokens[self.pos].clone();
        self.pos += 1;
        token
    }
    fn describe(&self) -> String {
        match self.peek() {
            None => "end of file".into(),
            Some(tok) => format!("{tok:?}"),
        }
    }
    fn expect(&mut self, tok: Tok, what: &str) -> DResult<Span> {
        if self.is(&tok) {
            Ok(self.bump().1)
        } else {
            Err(Diag::error(self.span(), format!("expected {what}, found {}", self.describe())))
        }
    }
    fn ident(&mut self) -> DResult<Ident> {
        match self.peek() {
            Some(Tok::Ident(_)) => {
                let (Tok::Ident(name), span) = self.bump() else { unreachable!() };
                Ok(Ident { name, span })
            }
            _ => Err(Diag::error(self.span(), format!("expected identifier, found {}", self.describe()))),
        }
    }
    fn is_ident(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(name)) if name == word)
    }
    fn string_lit(&mut self) -> DResult<(String, Span)> {
        match self.peek() {
            Some(Tok::Str(_)) => {
                let (Tok::Str(raw), span) = self.bump() else { unreachable!() };
                Ok((unescape(&raw, span)?, span))
            }
            _ => Err(Diag::error(self.span(), format!("expected string literal, found {}", self.describe()))),
        }
    }

    // ---- items -------------------------------------------------------

    fn item(&mut self) -> DResult<Item> {
        let start = self.span();
        if self.is(&Tok::Fn) || (self.is(&Tok::Inline) && self.peek_at(1) == Some(&Tok::Fn)) {
            let inline = self.eat(&Tok::Inline);
            self.expect(Tok::Fn, "`fn`")?;
            let name = self.ident()?;
            let decl = self.fn_rest(Some(name.name.clone()), false, inline, start)?;
            let span = start.to(self.prev_span());
            return Ok(Item::Comp {
                name,
                ty: None,
                value: Expr { kind: ExprKind::Fn(Rc::new(decl)), span },
                span,
            });
        }
        if self.eat(&Tok::Comp) {
            if self.is(&Tok::Mut) {
                return Err(Diag::error(self.span(), "file-scoped `comp mut` state is not decided yet (Question 014)"));
            }
            let name = self.ident()?;
            let ty = if self.eat(&Tok::Colon) { Some(self.expr_no_struct()?) } else { None };
            // Rejected here, whether or not the binding is used: the sema
            // only evaluates a binding's type when something reads it.
            if let Some(t) = &ty
                && matches!(t.kind, ExprKind::ImplTrait(_))
            {
                return Err(Diag::error(
                    t.span,
                    "`comp name: impl Trait` is decided (Question 028) but not implemented yet; leave the type out, or name the concrete type",
                ));
            }
            self.expect(Tok::Eq, "`=`")?;
            let mut value = self.expr()?;
            // Give anonymous function bindings their binding name for diagnostics/output.
            name_anonymous_fn(&mut value, &name.name);
            if !self.eat(&Tok::Semi) && !ends_with_block(&value) {
                return Err(Diag::error(self.span(), "expected `;` after `comp` binding"));
            }
            let span = start.to(self.prev_span());
            return Ok(Item::Comp { name, ty, value, span });
        }
        Err(Diag::error(self.span(), format!("expected `fn` or `comp` declaration, found {}", self.describe())))
    }

    /// `impl Trait { ... }` (in a type's body) or `impl Trait for Type { ... }`
    /// (at file level), Question 089.
    fn impl_decl(&mut self, file_level: bool) -> DResult<ImplDecl> {
        let start = self.expect(Tok::Impl, "`impl`")?;
        let trait_expr = self.expr_no_struct()?;
        let self_ty = if file_level {
            self.expect(Tok::For, "`for` and the implementing type (`impl Trait for Type { ... }`)")?;
            Some(self.expr_no_struct()?)
        } else {
            if self.is(&Tok::For) {
                return Err(Diag::error(self.span(), "inside a type, `impl Trait { ... }` implements it for that type; write `impl Trait for Type` at file level"));
            }
            None
        };
        self.expect(Tok::LBrace, "`{`")?;
        let mut items = Vec::new();
        while !self.is(&Tok::RBrace) {
            if self.at_end() {
                return Err(Diag::error(start, "unclosed `impl` block"));
            }
            items.push(self.item()?);
        }
        self.expect(Tok::RBrace, "`}`")?;
        Ok(ImplDecl { trait_expr, self_ty, items, span: start.to(self.prev_span()) })
    }

    /// `trait(Param: type = Default) { fn member(...) -> T; ... }`
    fn trait_body(&mut self, start: Span) -> DResult<TraitDecl> {
        let mut params = Vec::new();
        if self.eat(&Tok::LParen) {
            while !self.is(&Tok::RParen) {
                let name = self.ident()?;
                if self.eat(&Tok::Colon) {
                    let ty = self.expr_no_struct()?;
                    if !matches!(&ty.kind, ExprKind::Ident(n) if n == "type") {
                        return Err(Diag::error(ty.span, "trait parameters are types: write `Name: type`"));
                    }
                }
                let default = if self.eat(&Tok::Eq) { Some(self.expr_no_struct()?) } else { None };
                params.push((name, default));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RParen, "`)`")?;
        }
        let mut supers = Vec::new();
        if self.eat(&Tok::Colon) {
            loop {
                supers.push(self.postfix(true)?);
                if !self.eat(&Tok::Plus) {
                    break;
                }
            }
        }
        self.expect(Tok::LBrace, "`{`")?;
        let mut members = Vec::new();
        let mut assoc = Vec::new();
        while !self.is(&Tok::RBrace) {
            if self.eat(&Tok::Comp) {
                // `comp Out: type = Default;`
                let name = self.ident()?;
                self.expect(Tok::Colon, "`: type` (an associated type)")?;
                let ty = self.expr_no_struct()?;
                if !matches!(&ty.kind, ExprKind::Ident(n) if n == "type") {
                    return Err(Diag::error(ty.span, "a trait's `comp` member is an associated type: write `comp Name: type;`"));
                }
                let default = if self.eat(&Tok::Eq) { Some(self.expr_no_struct()?) } else { None };
                self.expect(Tok::Semi, "`;`")?;
                assoc.push((name, default));
                continue;
            }
            let mstart = self.span();
            let inline = self.eat(&Tok::Inline);
            self.expect(Tok::Fn, "`fn` (a trait declares functions)")?;
            let name = self.ident()?;
            let (params, ret, ret_mut) = self.fn_sig()?;
            let (body, has_default) = if self.eat(&Tok::Semi) {
                (Block { stmts: Vec::new(), tail: None, span: self.prev_span() }, false)
            } else {
                (self.block()?, true)
            };
            let decl = FnDecl {
                name: Some(name.name.clone()),
                params,
                ret,
                body,
                comp_only: false,
                inline,
                ret_mut,
                span: mstart.to(self.prev_span()),
            };
            members.push(TraitMember { name, decl: Rc::new(decl), has_default });
        }
        self.expect(Tok::RBrace, "`}`")?;
        Ok(TraitDecl { params, supers, assoc, members, span: start.to(self.prev_span()) })
    }

    fn fn_rest(&mut self, name: Option<String>, comp_only: bool, inline: bool, start: Span) -> DResult<FnDecl> {
        let (params, ret, ret_mut) = self.fn_sig()?;
        let body = self.block()?;
        Ok(FnDecl { name, params, ret, body, comp_only, inline, ret_mut, span: start.to(self.prev_span()) })
    }

    fn fn_sig(&mut self) -> DResult<(Vec<Param>, Option<Expr>, bool)> {
        self.expect(Tok::LParen, "`(`")?;
        let mut params = Vec::new();
        while !self.is(&Tok::RParen) {
            let comp = self.eat(&Tok::Comp);
            let mutable = self.eat(&Tok::Mut);
            let name = self.ident()?;
            self.expect(Tok::Colon, "`:` and a parameter type")?;
            let ty = self.expr_no_struct()?;
            params.push(Param { name, ty, comp, mutable });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "`)`")?;
        let (ret, ret_mut) = if self.eat(&Tok::Arrow) {
            let ret_mut = self.eat(&Tok::Mut);
            (Some(self.expr_no_struct()?), ret_mut)
        } else {
            (None, false)
        };
        Ok((params, ret, ret_mut))
    }

    // ---- blocks and statements --------------------------------------

    fn block(&mut self) -> DResult<Block> {
        let start = self.expect(Tok::LBrace, "`{`")?;
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.is(&Tok::RBrace) {
            if self.at_end() {
                return Err(Diag::error(start, "unclosed block"));
            }
            let stmt_start = self.span();
            if self.is(&Tok::Let) || (self.is(&Tok::Comp) && !matches!(self.peek_at(1), Some(Tok::Fn))) {
                let comp = self.eat(&Tok::Comp);
                if !comp {
                    self.bump();
                }
                let mutable = self.eat(&Tok::Mut);
                let name = self.ident()?;
                let ty = if self.eat(&Tok::Colon) { Some(self.expr_no_struct()?) } else { None };
                self.expect(Tok::Eq, "`=`")?;
                let value = self.expr()?;
                self.expect(Tok::Semi, "`;`")?;
                stmts.push(Stmt::Let { name, mutable, comp, ty, value, span: stmt_start.to(self.prev_span()) });
                continue;
            }
            if self.is(&Tok::Underscore) && self.peek_at(1) == Some(&Tok::Eq) {
                self.pos += 2;
                let value = self.expr()?;
                self.expect(Tok::Semi, "`;`")?;
                stmts.push(Stmt::Discard(value));
                continue;
            }
            if self.starts_block_like() {
                // Like Rust, a statement-position `if`/`while`/`for`/`match`/block
                // ends at its closing brace.
                let expr = self.primary(false)?;
                if self.eat(&Tok::Semi) || !self.is(&Tok::RBrace) {
                    stmts.push(Stmt::Expr(expr));
                } else {
                    tail = Some(Box::new(expr));
                }
                continue;
            }
            let expr = self.expr()?;
            let op = match self.peek() {
                Some(Tok::Eq) => Some(None),
                Some(Tok::PlusEq) => Some(Some(BinOp::Add)),
                Some(Tok::MinusEq) => Some(Some(BinOp::Sub)),
                Some(Tok::StarEq) => Some(Some(BinOp::Mul)),
                Some(Tok::SlashEq) => Some(Some(BinOp::Div)),
                _ => None,
            };
            if let Some(op) = op {
                self.bump();
                let value = self.expr()?;
                self.expect(Tok::Semi, "`;`")?;
                stmts.push(Stmt::Assign { target: expr, op, value, span: stmt_start.to(self.prev_span()) });
                continue;
            }
            if self.eat(&Tok::Semi) {
                stmts.push(Stmt::Expr(expr));
            } else if self.is(&Tok::RBrace) {
                tail = Some(Box::new(expr));
            } else if is_block_like(&expr) {
                stmts.push(Stmt::Expr(expr));
            } else {
                return Err(Diag::error(self.span(), format!("expected `;` or `}}`, found {}", self.describe())));
            }
        }
        let end = self.expect(Tok::RBrace, "`}`")?;
        Ok(Block { stmts, tail, span: start.to(end) })
    }

    // ---- expressions -------------------------------------------------

    fn expr(&mut self) -> DResult<Expr> {
        self.binary(0, false)
    }
    fn expr_no_struct(&mut self) -> DResult<Expr> {
        self.binary(0, true)
    }

    fn binary(&mut self, min_prec: u8, no_struct: bool) -> DResult<Expr> {
        let mut left = self.unary(no_struct)?;
        loop {
            let Some((op, prec)) = self.peek().and_then(binop) else { break };
            if prec < min_prec {
                break;
            }
            self.bump();
            let right = self.binary(prec + 1, no_struct)?;
            let span = left.span.to(right.span);
            left = Expr { kind: ExprKind::Binary(op, Box::new(left), Box::new(right)), span };
        }
        Ok(left)
    }

    fn unary(&mut self, no_struct: bool) -> DResult<Expr> {
        let start = self.span();
        let op = match self.peek() {
            Some(Tok::Minus) => Some(UnOp::Neg),
            Some(Tok::Bang) => Some(UnOp::Not),
            _ => None,
        };
        if self.is(&Tok::Impl) {
            // `impl Trait + Other` (Question 113).
            self.bump();
            let mut bounds = vec![self.postfix(true)?];
            while self.eat(&Tok::Plus) {
                bounds.push(self.postfix(true)?);
            }
            let span = start.to(self.prev_span());
            return Ok(Expr { kind: ExprKind::ImplTrait(bounds), span });
        }
        if let Some(op) = op {
            self.bump();
            let value = self.unary(no_struct)?;
            let span = start.to(value.span);
            return Ok(Expr { kind: ExprKind::Unary(op, Box::new(value)), span });
        }
        self.postfix(no_struct)
    }

    fn postfix(&mut self, no_struct: bool) -> DResult<Expr> {
        let mut expr = self.primary(no_struct)?;
        loop {
            if self.is(&Tok::Dot) && self.peek_at(1) == Some(&Tok::LParen) {
                // `value.(Trait).member` (Question 033)
                self.pos += 2;
                let tr = self.expr_no_struct()?;
                self.expect(Tok::RParen, "`)`")?;
                self.expect(Tok::Dot, "`.` and a member name after `.(Trait)`")?;
                let field = self.ident()?;
                let span = expr.span.to(field.span);
                expr = Expr { kind: ExprKind::QualField(Box::new(expr), Box::new(tr), field), span };
            } else if self.is(&Tok::Dot) {
                self.bump();
                let field = self.ident()?;
                let span = expr.span.to(field.span);
                expr = Expr { kind: ExprKind::Field(Box::new(expr), field), span };
            } else if self.is(&Tok::Question) {
                self.bump();
                let span = expr.span.to(self.prev_span());
                expr = Expr { kind: ExprKind::Try(Box::new(expr)), span };
            } else if self.is(&Tok::LBracket) {
                self.bump();
                let index = self.expr()?;
                self.expect(Tok::RBracket, "`]`")?;
                let span = expr.span.to(self.prev_span());
                expr = Expr { kind: ExprKind::Index(Box::new(expr), Box::new(index)), span };
            } else if self.is(&Tok::LParen) {
                let args = self.call_args()?;
                let span = expr.span.to(self.prev_span());
                expr = Expr { kind: ExprKind::Call(Box::new(expr), args), span };
            } else if !no_struct && self.is(&Tok::LBrace) && is_path(&expr) && matches!((self.peek_at(1), self.peek_at(2)), (Some(Tok::Ident(_)), Some(Tok::Colon))) {
                return Err(self.struct_colon_error());
            } else if !no_struct && self.is(&Tok::LBrace) && is_path(&expr) && self.struct_lit_ahead() {
                self.bump();
                let mut fields = Vec::new();
                while !self.is(&Tok::RBrace) {
                    let name = self.ident()?;
                    self.expect(Tok::Eq, "`=` in struct field initializer")?;
                    let value = self.expr()?;
                    fields.push((name, value));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBrace, "`}`")?;
                let span = expr.span.to(self.prev_span());
                expr = Expr { kind: ExprKind::StructLit(Box::new(expr), fields), span };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    /// `Name { field: value }`: written like a declaration. The quick fix
    /// turns every top-level `field:` of the literal into `field =`.
    fn struct_colon_error(&self) -> Diag {
        let first = self.tokens[self.pos + 2].1;
        let mut d = Diag::error(first, "a struct literal sets fields with `=`, not `:`")
            .note("write `Name { field = value, ... }`; `field: Type` is how a struct declares a field (Question 076)");
        let mut depth = 0usize;
        let mut i = self.pos;
        while let Some((tok, span)) = self.tokens.get(i) {
            match tok {
                Tok::LBrace | Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RBrace | Tok::RParen | Tok::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Colon if depth == 1 && matches!(self.tokens.get(i - 1), Some((Tok::Ident(_), _))) => {
                    d = d.fix("Use `=` for struct fields", *span, " =");
                }
                _ => {}
            }
            i += 1;
        }
        d
    }

    fn struct_lit_ahead(&self) -> bool {
        match (self.peek_at(1), self.peek_at(2)) {
            (Some(Tok::RBrace), _) => true,
            (Some(Tok::Ident(_)), Some(Tok::Eq)) => true,
            _ => false,
        }
    }

    fn call_args(&mut self) -> DResult<Vec<Expr>> {
        self.expect(Tok::LParen, "`(`")?;
        let mut args = Vec::new();
        while !self.is(&Tok::RParen) {
            if self.is(&Tok::Mut) {
                let start = self.bump().1;
                let place = self.expr()?;
                let span = start.to(place.span);
                args.push(Expr { kind: ExprKind::MutArg(Box::new(place)), span });
            } else {
                args.push(self.expr()?);
            }
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "`)`")?;
        Ok(args)
    }

    fn primary(&mut self, no_struct: bool) -> DResult<Expr> {
        let start = self.span();
        let Some(tok) = self.peek().cloned() else {
            return Err(Diag::error(start, "expected expression, found end of file"));
        };
        let kind = match tok {
            Tok::Int(text) => {
                self.bump();
                ExprKind::Int(text.parse::<BigInt>().map_err(|_| Diag::error(start, "invalid integer"))?)
            }
            Tok::Float(text) => {
                self.bump();
                ExprKind::Float(text.parse().map_err(|_| Diag::error(start, "invalid float"))?)
            }
            Tok::Str(raw) => {
                self.bump();
                ExprKind::Str(self.string_parts(&raw, start)?)
            }
            Tok::True => {
                self.bump();
                ExprKind::Bool(true)
            }
            Tok::False => {
                self.bump();
                ExprKind::Bool(false)
            }
            Tok::Ident(name) => {
                self.bump();
                ExprKind::Ident(name)
            }
            Tok::SelfType => {
                self.bump();
                ExprKind::SelfType
            }
            Tok::LParen => {
                self.bump();
                let inner = self.expr()?;
                self.expect(Tok::RParen, "`)`")?;
                return Ok(Expr { kind: inner.kind, span: start.to(self.prev_span()) });
            }
            Tok::LBrace => ExprKind::Block(self.block()?),
            Tok::If => return self.if_expr(false),
            Tok::While => {
                self.bump();
                let cond = self.expr_no_struct()?;
                let body = self.block()?;
                ExprKind::While { cond: Box::new(cond), body }
            }
            Tok::For => return self.for_expr(false),
            Tok::LBracket => {
                self.bump();
                let mut items = Vec::new();
                let mut pairs = Vec::new();
                while !self.is(&Tok::RBracket) {
                    let item = self.expr()?;
                    // `key => value` makes the literal an enum table (Question 110).
                    if self.eat(&Tok::FatArrow) {
                        if !items.is_empty() {
                            return Err(Diag::error(item.span, "a list cannot mix values and `key => value` entries"));
                        }
                        pairs.push((item, self.expr()?));
                    } else if !pairs.is_empty() {
                        return Err(Diag::error(item.span, "expected `=>` and a value: every entry of a table is `key => value`"));
                    } else {
                        items.push(item);
                    }
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBracket, "`]`")?;
                if pairs.is_empty() { ExprKind::ListLit(items) } else { ExprKind::TableLit(pairs) }
            }
            Tok::Match => {
                self.bump();
                let scrutinee = self.expr_no_struct()?;
                self.expect(Tok::LBrace, "`{`")?;
                let mut arms = Vec::new();
                while !self.is(&Tok::RBrace) {
                    let pattern = self.pattern()?;
                    self.expect(Tok::FatArrow, "`=>`")?;
                    let body = if self.starts_block_like() { self.primary(false)? } else { self.expr()? };
                    let had_comma = self.eat(&Tok::Comma);
                    arms.push(MatchArm { pattern, body });
                    if !had_comma && !is_block_like(&arms.last().unwrap().body) && !self.is(&Tok::RBrace) {
                        return Err(Diag::error(self.span(), "expected `,` between match arms"));
                    }
                }
                self.expect(Tok::RBrace, "`}`")?;
                ExprKind::Match { scrutinee: Box::new(scrutinee), arms }
            }
            Tok::Break => {
                self.bump();
                let value = if self.starts_expr() { Some(Box::new(self.expr()?)) } else { None };
                ExprKind::Break(value)
            }
            Tok::Continue => {
                self.bump();
                ExprKind::Continue
            }
            Tok::Return => {
                self.bump();
                let value = if self.starts_expr() { Some(Box::new(self.expr()?)) } else { None };
                ExprKind::Return(value)
            }
            Tok::Fn | Tok::Inline | Tok::Comp => {
                let comp_only = self.eat(&Tok::Comp);
                let inline = self.eat(&Tok::Inline);
                self.expect(Tok::Fn, "`fn`")?;
                ExprKind::Fn(Rc::new(self.fn_rest(None, comp_only, inline, start)?))
            }
            Tok::Trait => {
                self.bump();
                ExprKind::TraitType(Rc::new(self.trait_body(start)?))
            }
            Tok::Struct => {
                self.bump();
                ExprKind::StructType(Rc::new(self.struct_body(start)?))
            }
            Tok::Union => {
                self.bump();
                self.expect(Tok::LBrace, "`{`")?;
                let mut variants = Vec::new();
                while !self.is(&Tok::RBrace) {
                    let name = self.ident()?;
                    let payload = if self.eat(&Tok::Colon) { Some(self.expr()?) } else { None };
                    variants.push((name, payload));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBrace, "`}`")?;
                ExprKind::UnionType(Rc::new(UnionDecl { variants, span: start.to(self.prev_span()) }))
            }
            // `enum T { Name = value; ... }`: options separated by `;` or `,`.
            Tok::Enum => {
                self.bump();
                let base = self.expr_no_struct()?;
                self.expect(Tok::LBrace, "`{`")?;
                let mut options = Vec::new();
                while !self.is(&Tok::RBrace) {
                    let name = self.ident()?;
                    self.expect(Tok::Eq, "`=` and the option's value")?;
                    let value = self.expr()?;
                    options.push((name, value));
                    if !self.eat(&Tok::Semi) && !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBrace, "`}`")?;
                ExprKind::EnumType(Rc::new(EnumDecl { base, options, span: start.to(self.prev_span()) }))
            }
            Tok::Dot => {
                self.bump();
                let name = self.ident()?;
                let payload = if self.is(&Tok::LParen) {
                    self.bump();
                    let value = self.expr()?;
                    self.expect(Tok::RParen, "`)`")?;
                    Some(Box::new(value))
                } else {
                    None
                };
                ExprKind::Variant(name, payload)
            }
            Tok::Builtin(name) => {
                self.bump();
                let ident = Ident { name: name.clone(), span: start };
                match name.as_str() {
                    "if" => {
                        self.pos -= 1;
                        return self.if_expr(true);
                    }
                    "for" => {
                        self.pos -= 1;
                        return self.for_expr(true);
                    }
                    "dfir" => ExprKind::Dfir(Box::new(self.dfir()?)),
                    _ => {
                        let args = if self.is(&Tok::LParen) { self.call_args()? } else { Vec::new() };
                        ExprKind::Builtin(ident, args)
                    }
                }
            }
            _ => {
                let _ = no_struct;
                return Err(Diag::error(start, format!("expected expression, found {}", self.describe())));
            }
        };
        Ok(Expr { kind, span: start.to(self.prev_span()) })
    }

    fn starts_block_like(&self) -> bool {
        matches!(self.peek(), Some(Tok::If | Tok::While | Tok::For | Tok::Match | Tok::LBrace))
            || matches!(self.peek(), Some(Tok::Builtin(name)) if name == "if")
    }

    fn starts_expr(&self) -> bool {
        !matches!(self.peek(), None | Some(Tok::Semi | Tok::RBrace | Tok::Comma | Tok::RParen))
    }

    /// `for x in a..b { }`, `for x in xs { }`, or `@for ...` (`comp`).
    fn for_expr(&mut self, comp: bool) -> DResult<Expr> {
        let start = self.span();
        self.bump(); // `for` or `@for`
        let var = self.ident()?;
        self.expect(Tok::In, "`in`")?;
        let first = self.expr_no_struct()?;
        let iter = if self.eat(&Tok::DotDot) {
            ForIter::Range(Box::new(first), Box::new(self.expr_no_struct()?))
        } else {
            ForIter::Expr(Box::new(first))
        };
        let body = self.block()?;
        Ok(Expr { kind: ExprKind::For { var, iter, body, comp }, span: start.to(self.prev_span()) })
    }

    fn if_expr(&mut self, comp: bool) -> DResult<Expr> {
        let start = self.span();
        self.bump(); // `if` or `@if`
        let cond = self.expr_no_struct()?;
        let then = self.block()?;
        let otherwise = if self.eat(&Tok::Else) {
            if self.is(&Tok::If) {
                Some(Box::new(self.if_expr(false)?))
            } else if matches!(self.peek(), Some(Tok::Builtin(name)) if name == "if") {
                Some(Box::new(self.if_expr(true)?))
            } else {
                let block = self.block()?;
                let span = block.span;
                Some(Box::new(Expr { kind: ExprKind::Block(block), span }))
            }
        } else {
            None
        };
        let span = start.to(self.prev_span());
        Ok(Expr { kind: ExprKind::If { cond: Box::new(cond), then, otherwise, comp }, span })
    }

    fn struct_body(&mut self, start: Span) -> DResult<StructDecl> {
        self.expect(Tok::LBrace, "`{`")?;
        let mut fields = Vec::new();
        let mut defaults = Vec::new();
        let mut decls = Vec::new();
        let mut impls = Vec::new();
        while !self.is(&Tok::RBrace) {
            if self.is(&Tok::Impl) {
                impls.push(Rc::new(self.impl_decl(false)?));
                continue;
            }
            if self.is(&Tok::Fn) || self.is(&Tok::Comp) || self.is(&Tok::Inline) {
                decls.push(self.item()?);
                continue;
            }
            let name = self.ident()?;
            self.expect(Tok::Colon, "`:` and a field type")?;
            let ty = self.expr()?;
            fields.push((name, ty));
            defaults.push(if self.eat(&Tok::Eq) { Some(self.expr()?) } else { None });
            if !self.eat(&Tok::Comma) && !self.is(&Tok::RBrace) {
                return Err(Diag::error(self.span(), "expected `,` after struct field"));
            }
        }
        self.expect(Tok::RBrace, "`}`")?;
        Ok(StructDecl { fields, defaults, decls, impls, span: start.to(self.prev_span()) })
    }

    fn pattern(&mut self) -> DResult<Pattern> {
        if self.eat(&Tok::Underscore) {
            return Ok(Pattern::Wildcard(self.prev_span()));
        }
        if self.eat(&Tok::Dot) {
            let name = self.ident()?;
            let binding = if self.eat(&Tok::LParen) {
                let binding = if self.eat(&Tok::Underscore) { None } else { Some(self.ident()?) };
                self.expect(Tok::RParen, "`)`")?;
                binding
            } else {
                None
            };
            return Ok(Pattern::Variant { name, binding });
        }
        Ok(Pattern::Literal(self.unary(true)?))
    }

    /// `@dfir <block> "<Action>" [target "<T>"] [not] [args(...)] [tags(...)]`
    fn dfir(&mut self) -> DResult<DfirExpr> {
        let block = self.ident()?;
        let (action, action_span) = self.string_lit()?;
        let mut target = None;
        let mut negated = false;
        let mut args = Vec::new();
        let mut tags = Vec::new();
        let mut default_tags = false;
        loop {
            if self.is_ident("target") {
                self.bump();
                target = Some(self.string_lit()?.0);
            } else if self.is_ident("not") {
                self.bump();
                negated = true;
            } else if self.is_ident("args") {
                self.bump();
                args = self.call_args()?;
            } else if self.is_ident("tags") {
                self.bump();
                self.expect(Tok::LParen, "`(`")?;
                while !self.is(&Tok::RParen) {
                    if self.eat(&Tok::DotDot) {
                        let word = self.ident()?;
                        if word.name != "default" {
                            return Err(Diag::error(word.span, "expected `..default`"));
                        }
                        default_tags = true;
                    } else {
                        let (name, span) = self.string_lit()?;
                        self.expect(Tok::Eq, "`=`")?;
                        // A literal option, or any expression naming one.
                        let value = if matches!(self.peek(), Some(Tok::Str(_))) {
                            let (option, end) = self.string_lit()?;
                            (TagValue::Option(option), end)
                        } else {
                            let e = self.expr()?;
                            let end = e.span;
                            (TagValue::Expr(e), end)
                        };
                        tags.push((name, value.0, span.to(value.1)));
                    }
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RParen, "`)`")?;
            } else {
                break;
            }
        }
        Ok(DfirExpr { block, action, action_span, target, negated, args, tags, default_tags })
    }

    /// Split a raw string literal into literal text and `{expr}` parts.
    fn string_parts(&mut self, raw: &str, span: Span) -> DResult<Vec<StrPart>> {
        let base = span.lo as usize + 1;
        let mut parts = Vec::new();
        let mut text = String::new();
        let bytes: Vec<(usize, char)> = raw.char_indices().collect();
        let mut i = 0;
        while i < bytes.len() {
            let (at, c) = bytes[i];
            match c {
                '\\' => {
                    let Some(&(_, next)) = bytes.get(i + 1) else {
                        return Err(Diag::error(span, "unterminated escape"));
                    };
                    text.push(escape(next).ok_or_else(|| {
                        Diag::error(Span::new(self.file, base + at, base + at + 2), format!("unknown escape `\\{next}`"))
                    })?);
                    i += 2;
                }
                '{' => {
                    let mut depth = 1;
                    let mut j = i + 1;
                    while j < bytes.len() && depth > 0 {
                        match bytes[j].1 {
                            '{' => depth += 1,
                            '}' => depth -= 1,
                            _ => {}
                        }
                        j += 1;
                    }
                    if depth != 0 {
                        return Err(Diag::error(Span::new(self.file, base + at, base + at + 1), "unclosed `{` in string; write `\\{` for a literal brace"));
                    }
                    let inner_start = at + 1;
                    let inner_end = bytes[j - 1].0;
                    let inner = &raw[inner_start..inner_end];
                    let tokens = lex(self.file, inner, base + inner_start)?;
                    if tokens.is_empty() {
                        return Err(Diag::error(Span::new(self.file, base + at, base + inner_end + 1), "empty interpolation `{}`"));
                    }
                    let end = Span::new(self.file, base + inner_end, base + inner_end);
                    let mut sub = Parser { tokens, pos: 0, end, file: self.file };
                    let expr = sub.expr()?;
                    if !sub.at_end() {
                        return Err(Diag::error(sub.span(), "unexpected token in string interpolation"));
                    }
                    if !text.is_empty() {
                        parts.push(StrPart::Lit(std::mem::take(&mut text)));
                    }
                    parts.push(StrPart::Expr(expr));
                    i = j;
                }
                '}' => {
                    return Err(Diag::error(Span::new(self.file, base + at, base + at + 1), "unmatched `}` in string; write `\\}` for a literal brace"));
                }
                _ => {
                    text.push(c);
                    i += 1;
                }
            }
        }
        if !text.is_empty() || parts.is_empty() {
            parts.push(StrPart::Lit(text));
        }
        Ok(parts)
    }
}

fn escape(c: char) -> Option<char> {
    Some(match c {
        'n' => '\n',
        't' => '\t',
        '\\' => '\\',
        '"' => '"',
        '{' => '{',
        '}' => '}',
        '0' => '\0',
        _ => return None,
    })
}

fn unescape(raw: &str, span: Span) -> DResult<String> {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let next = chars.next().ok_or_else(|| Diag::error(span, "unterminated escape"))?;
            out.push(escape(next).ok_or_else(|| Diag::error(span, format!("unknown escape `\\{next}`")))?);
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn binop(tok: &Tok) -> Option<(BinOp, u8)> {
    Some(match tok {
        Tok::OrOr => (BinOp::Or, 1),
        Tok::AndAnd => (BinOp::And, 2),
        Tok::EqEq => (BinOp::Eq, 3),
        Tok::NotEq => (BinOp::Ne, 3),
        Tok::Lt => (BinOp::Lt, 3),
        Tok::Le => (BinOp::Le, 3),
        Tok::Gt => (BinOp::Gt, 3),
        Tok::Ge => (BinOp::Ge, 3),
        Tok::Plus => (BinOp::Add, 4),
        Tok::Minus => (BinOp::Sub, 4),
        Tok::Star => (BinOp::Mul, 5),
        Tok::Slash => (BinOp::Div, 5),
        Tok::Percent => (BinOp::Rem, 5),
        _ => return None,
    })
}

fn is_path(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Ident(_) | ExprKind::SelfType => true,
        ExprKind::Field(base, _) => is_path(base),
        ExprKind::Call(callee, _) => is_path(callee),
        _ => false,
    }
}

fn is_block_like(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::If { .. } | ExprKind::While { .. } | ExprKind::For { .. } | ExprKind::Match { .. } | ExprKind::Block(_)
    )
}

fn ends_with_block(expr: &Expr) -> bool {
    matches!(expr.kind, ExprKind::Fn(_) | ExprKind::StructType(_) | ExprKind::UnionType(_) | ExprKind::EnumType(_) | ExprKind::TraitType(_)) || is_block_like(expr)
}

fn clone_fn(decl: &FnDecl) -> FnDecl {
    FnDecl {
        name: decl.name.clone(),
        params: decl.params.clone(),
        ret: decl.ret.clone(),
        body: decl.body.clone(),
        comp_only: decl.comp_only,
        inline: decl.inline,
        ret_mut: decl.ret_mut,
        span: decl.span,
    }
}

/// Name an anonymous function bound by `comp name = ...` after its binding,
/// also when a builtin wraps it (`comp Option = @lang("Option", comp fn ...)`),
/// so that the types it makes are named `Option(DfNum)` (Question 125).
fn name_anonymous_fn(value: &mut Expr, name: &str) {
    match &mut value.kind {
        ExprKind::Fn(decl) if decl.name.is_none() => {
            let mut renamed = clone_fn(decl);
            renamed.name = Some(name.to_owned());
            value.kind = ExprKind::Fn(Rc::new(renamed));
        }
        ExprKind::Builtin(_, args) => {
            if let Some(last) = args.last_mut() {
                name_anonymous_fn(last, name);
            }
        }
        _ => {}
    }
}

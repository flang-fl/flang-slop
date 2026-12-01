use super::Diagnostic;
use super::ast::{
    BinaryOp, Binding, Block, Expr, ExprKind, Function, Item, Name, Parameter, Program, Statement,
    StructField, TypeName, UnaryOp,
};
use super::lexer::{Kind, Token};

pub fn parse(tokens: Vec<Token>) -> Result<Program, Diagnostic> {
    let mut parser = Parser {
        tokens,
        index: 0,
        allow_empty_struct_literal: true,
    };
    let mut items = Vec::new();
    while !parser.at(&Kind::End) {
        items.push(parser.item()?);
    }
    Ok(Program { items })
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
    allow_empty_struct_literal: bool,
}

impl Parser {
    fn item(&mut self) -> Result<Item, Diagnostic> {
        if self.at(&Kind::Fn) {
            let start = self.bump().span.start;
            let name = self.name()?;
            let function = self.function(start, false)?;
            let span = start..function.span.end;
            Ok(Item::Function {
                name,
                function,
                span,
            })
        } else if self.at(&Kind::Comp) || self.at(&Kind::Let) {
            let binding = self.binding(false)?;
            let span = binding.span.clone();
            Ok(Item::Binding { binding, span })
        } else {
            Err(self.error("expected a function or binding"))
        }
    }

    fn binding(&mut self, local: bool) -> Result<Binding, Diagnostic> {
        let keyword = self.bump();
        let compile_time = keyword.kind == Kind::Comp;
        let mutable = self.take(&Kind::Mut);
        let name = self.name()?;
        self.expect(&Kind::Equal, "'='")?;
        let value = self.expr(0)?;
        let end = if self.take(&Kind::Semicolon) {
            self.previous().span.end
        } else if !local && matches!(value.kind, ExprKind::Function(_) | ExprKind::StructType(_)) {
            value.span.end
        } else {
            return Err(self.error("expected ';' after binding"));
        };
        Ok(Binding {
            name,
            mutable,
            compile_time,
            value,
            span: keyword.span.start..end,
        })
    }

    fn function(&mut self, start: usize, compile_time_only: bool) -> Result<Function, Diagnostic> {
        self.expect(&Kind::LeftParen, "'('")?;
        let mut parameters = Vec::new();
        if !self.at(&Kind::RightParen) {
            loop {
                let parameter_start = self.current().span.start;
                let compile_time = self.take(&Kind::Comp);
                let name = self.name()?;
                self.expect(&Kind::Colon, "':'")?;
                let ty = self.type_name()?;
                let end = ty.name.span.end;
                parameters.push(Parameter {
                    name,
                    ty,
                    compile_time,
                    span: parameter_start..end,
                });
                if !self.take(&Kind::Comma) {
                    break;
                }
                if self.at(&Kind::RightParen) {
                    break;
                }
            }
        }
        self.expect(&Kind::RightParen, "')'")?;
        let result = if self.take(&Kind::Arrow) {
            Some(self.type_name()?)
        } else {
            None
        };
        let body = self.block()?;
        let end = body.span.end;
        Ok(Function {
            compile_time_only,
            parameters,
            result,
            body,
            span: start..end,
        })
    }

    fn type_name(&mut self) -> Result<TypeName, Diagnostic> {
        Ok(TypeName { name: self.name()? })
    }

    fn block(&mut self) -> Result<Block, Diagnostic> {
        let start = self.expect(&Kind::LeftBrace, "'{'")?.span.start;
        let mut statements = Vec::new();
        let mut tail = None;
        while !self.at(&Kind::RightBrace) {
            if self.at(&Kind::End) {
                return Err(self.error("expected '}' before end of file"));
            }
            if self.at(&Kind::Let)
                || (self.at(&Kind::Comp) && !matches!(&self.next().kind, Kind::If | Kind::Fn))
            {
                statements.push(Statement::Binding(self.binding(true)?));
                continue;
            }
            if self.at(&Kind::Return) {
                let start = self.bump().span.start;
                let value = if self.at(&Kind::Semicolon) {
                    None
                } else {
                    Some(self.expr(0)?)
                };
                let end = self.expect(&Kind::Semicolon, "';'")?.span.end;
                statements.push(Statement::Return {
                    value,
                    span: start..end,
                });
                continue;
            }
            let expression = self.expr(0)?;
            if self.take(&Kind::Semicolon) {
                statements.push(Statement::Expr(expression));
            } else if self.at(&Kind::RightBrace) {
                tail = Some(Box::new(expression));
                break;
            } else {
                return Err(self.error("expected ';' after expression"));
            }
        }
        let end = self.expect(&Kind::RightBrace, "'}'")?.span.end;
        Ok(Block {
            statements,
            tail,
            span: start..end,
        })
    }

    fn expr(&mut self, min_precedence: u8) -> Result<Expr, Diagnostic> {
        let mut left = self.prefix()?;
        loop {
            if self.at(&Kind::LeftBrace) && matches!(&left.kind, ExprKind::Name(_)) {
                let named_field = matches!(
                    self.tokens.get(self.index + 1).map(|token| &token.kind),
                    Some(Kind::Identifier(_))
                ) && matches!(
                    self.tokens.get(self.index + 2).map(|token| &token.kind),
                    Some(Kind::Equal)
                );
                if named_field
                    || (self.allow_empty_struct_literal
                        && matches!(
                            self.tokens.get(self.index + 1).map(|token| &token.kind),
                            Some(Kind::RightBrace)
                        ))
                {
                    let ExprKind::Name(ty) = left.kind else {
                        unreachable!()
                    };
                    self.bump();
                    let mut fields = Vec::new();
                    while !self.at(&Kind::RightBrace) {
                        let name = self.name()?;
                        self.expect(&Kind::Equal, "'='")?;
                        let value = self.nested_expr()?;
                        fields.push((name, value));
                        if !self.take(&Kind::Comma) {
                            break;
                        }
                    }
                    let end = self.expect(&Kind::RightBrace, "'}'")?.span.end;
                    left = Expr {
                        kind: ExprKind::StructLiteral { ty, fields },
                        span: left.span.start..end,
                    };
                    continue;
                }
            }
            if self.at(&Kind::LeftParen) {
                if 8 < min_precedence {
                    break;
                }
                self.bump();
                let mut arguments = Vec::new();
                if !self.at(&Kind::RightParen) {
                    loop {
                        arguments.push(self.nested_expr()?);
                        if !self.take(&Kind::Comma) {
                            break;
                        }
                        if self.at(&Kind::RightParen) {
                            break;
                        }
                    }
                }
                let end = self.expect(&Kind::RightParen, "')'")?.span.end;
                let start = left.span.start;
                left = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(left),
                        arguments,
                    },
                    span: start..end,
                };
                continue;
            }
            if self.at(&Kind::Dot) {
                if 8 < min_precedence {
                    break;
                }
                self.bump();
                let member = self.name()?;
                let start = left.span.start;
                let end = member.span.end;
                left = Expr {
                    kind: ExprKind::Member {
                        object: Box::new(left),
                        member,
                    },
                    span: start..end,
                };
                continue;
            }
            let Some((precedence, operator)) = binary(&self.current().kind) else {
                break;
            };
            if precedence < min_precedence {
                break;
            }
            self.bump();
            let right = self.expr(precedence + 1)?;
            let span = left.span.start..right.span.end;
            left = Expr {
                kind: ExprKind::Binary {
                    operator,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn prefix(&mut self) -> Result<Expr, Diagnostic> {
        let token = self.bump();
        match token.kind {
            Kind::Hash => self.dfir_expr(token.span.start),
            Kind::Struct => {
                self.expect(&Kind::LeftBrace, "'{' after struct")?;
                let mut fields = Vec::new();
                while !self.at(&Kind::RightBrace) {
                    let name = self.name()?;
                    self.expect(&Kind::Colon, "':'")?;
                    let ty = self.type_name()?;
                    let span = name.span.start..ty.name.span.end;
                    fields.push(StructField { name, ty, span });
                    if !self.take(&Kind::Comma) {
                        break;
                    }
                }
                let end = self.expect(&Kind::RightBrace, "'}'")?.span.end;
                Ok(Expr {
                    kind: ExprKind::StructType(fields),
                    span: token.span.start..end,
                })
            }
            Kind::Integer(value) => Ok(Expr {
                kind: ExprKind::Integer(value),
                span: token.span,
            }),
            Kind::String(value) => Ok(Expr {
                kind: ExprKind::String(value),
                span: token.span,
            }),
            Kind::True | Kind::False => Ok(Expr {
                kind: ExprKind::Boolean(token.kind == Kind::True),
                span: token.span,
            }),
            Kind::Identifier(text) => Ok(Expr {
                kind: ExprKind::Name(Name {
                    text,
                    span: token.span.clone(),
                }),
                span: token.span,
            }),
            Kind::Dot => {
                let name = self.name()?;
                let end = name.span.end;
                Ok(Expr {
                    kind: ExprKind::Variant(name),
                    span: token.span.start..end,
                })
            }
            Kind::LeftParen => {
                let mut expression = self.nested_expr()?;
                let end = self.expect(&Kind::RightParen, "')'")?.span.end;
                expression.span = token.span.start..end;
                Ok(expression)
            }
            Kind::LeftBrace => {
                self.index -= 1;
                let block = self.block()?;
                let span = block.span.clone();
                Ok(Expr {
                    kind: ExprKind::Block(block),
                    span,
                })
            }
            Kind::If => self.if_expr(token.span.start, false),
            Kind::Comp if self.take(&Kind::If) => self.if_expr(token.span.start, true),
            Kind::Comp if self.take(&Kind::Fn) => {
                let function = self.function(token.span.start, true)?;
                let span = function.span.clone();
                Ok(Expr {
                    kind: ExprKind::Function(Box::new(function)),
                    span,
                })
            }
            Kind::Fn => {
                let function = self.function(token.span.start, false)?;
                let span = function.span.clone();
                Ok(Expr {
                    kind: ExprKind::Function(Box::new(function)),
                    span,
                })
            }
            Kind::Minus | Kind::Bang => {
                let operator = if token.kind == Kind::Minus {
                    UnaryOp::Negate
                } else {
                    UnaryOp::Not
                };
                let value = self.expr(7)?;
                let span = token.span.start..value.span.end;
                Ok(Expr {
                    kind: ExprKind::Unary {
                        operator,
                        value: Box::new(value),
                    },
                    span,
                })
            }
            _ => Err(Diagnostic {
                span: token.span,
                message: format!("expected expression, found {}", label(&token.kind)),
            }),
        }
    }

    fn dfir_expr(&mut self, start: usize) -> Result<Expr, Diagnostic> {
        let marker = self.name()?;
        if marker.text != "dfir" {
            return Err(Diagnostic {
                span: marker.span,
                message: "expected '#dfir'".to_owned(),
            });
        }
        let block = self.name()?;
        let action = match self.bump() {
            Token {
                kind: Kind::String(text),
                ..
            } => text,
            token => {
                return Err(Diagnostic {
                    span: token.span,
                    message: "expected DF action string".to_owned(),
                });
            }
        };
        let args = self.name()?;
        if args.text != "args" {
            return Err(Diagnostic {
                span: args.span,
                message: "expected args(...)".to_owned(),
            });
        }
        self.expect(&Kind::LeftParen, "'('")?;
        let mut arguments = Vec::new();
        while !self.at(&Kind::RightParen) {
            arguments.push(self.expr(0)?);
            if !self.take(&Kind::Comma) {
                break;
            }
        }
        let mut end = self.expect(&Kind::RightParen, "')'")?.span.end;
        let mut tags = Vec::new();
        let mut default_tags = false;
        if matches!(&self.current().kind, Kind::Identifier(text) if text == "tags") {
            self.bump();
            self.expect(&Kind::LeftParen, "'('")?;
            while !self.at(&Kind::RightParen) {
                if self.take(&Kind::DotDot) {
                    let name = self.name()?;
                    if name.text != "default" {
                        return Err(Diagnostic {
                            span: name.span,
                            message: "expected '..default'".to_owned(),
                        });
                    }
                    default_tags = true;
                } else {
                    let name = self.string_literal()?;
                    self.expect(&Kind::Equal, "'='")?;
                    let option = self.string_literal()?;
                    tags.push((name, option));
                }
                if !self.take(&Kind::Comma) {
                    break;
                }
            }
            end = self.expect(&Kind::RightParen, "')'")?.span.end;
        }
        Ok(Expr {
            kind: ExprKind::DfIr {
                block,
                action,
                arguments,
                tags,
                default_tags,
            },
            span: start..end,
        })
    }

    fn string_literal(&mut self) -> Result<String, Diagnostic> {
        let token = self.bump();
        if let Kind::String(text) = token.kind {
            Ok(text)
        } else {
            Err(Diagnostic {
                span: token.span,
                message: "expected string literal".to_owned(),
            })
        }
    }

    fn if_expr(&mut self, start: usize, compile_time: bool) -> Result<Expr, Diagnostic> {
        let previous = self.allow_empty_struct_literal;
        self.allow_empty_struct_literal = false;
        let condition = self.expr(0);
        self.allow_empty_struct_literal = previous;
        let condition = condition?;
        let then_block = self.block()?;
        let else_block = if self.take(&Kind::Else) {
            Some(self.block()?)
        } else {
            None
        };
        let end = else_block
            .as_ref()
            .map_or(then_block.span.end, |block| block.span.end);
        Ok(Expr {
            kind: ExprKind::If {
                compile_time,
                condition: Box::new(condition),
                then_block,
                else_block,
            },
            span: start..end,
        })
    }

    fn nested_expr(&mut self) -> Result<Expr, Diagnostic> {
        let previous = self.allow_empty_struct_literal;
        self.allow_empty_struct_literal = true;
        let result = self.expr(0);
        self.allow_empty_struct_literal = previous;
        result
    }

    fn name(&mut self) -> Result<Name, Diagnostic> {
        let token = self.bump();
        if let Kind::Identifier(text) = token.kind {
            Ok(Name {
                text,
                span: token.span,
            })
        } else {
            Err(Diagnostic {
                span: token.span,
                message: format!("expected identifier, found {}", label(&token.kind)),
            })
        }
    }

    fn current(&self) -> &Token {
        &self.tokens[self.index]
    }

    fn next(&self) -> &Token {
        &self.tokens[self.index + 1]
    }

    fn previous(&self) -> &Token {
        &self.tokens[self.index - 1]
    }

    fn at(&self, kind: &Kind) -> bool {
        std::mem::discriminant(&self.current().kind) == std::mem::discriminant(kind)
    }

    fn take(&mut self, kind: &Kind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn bump(&mut self) -> Token {
        let token = self.current().clone();
        if !self.at(&Kind::End) {
            self.index += 1;
        }
        token
    }

    fn expect(&mut self, kind: &Kind, expected: &str) -> Result<Token, Diagnostic> {
        if self.at(kind) {
            Ok(self.bump())
        } else {
            Err(self.error(&format!(
                "expected {expected}, found {}",
                label(&self.current().kind)
            )))
        }
    }

    fn error(&self, message: &str) -> Diagnostic {
        Diagnostic {
            span: self.current().span.clone(),
            message: message.to_owned(),
        }
    }
}

fn binary(kind: &Kind) -> Option<(u8, BinaryOp)> {
    Some(match kind {
        Kind::EqualEqual => (1, BinaryOp::Equal),
        Kind::BangEqual => (1, BinaryOp::NotEqual),
        Kind::Less => (2, BinaryOp::Less),
        Kind::LessEqual => (2, BinaryOp::LessEqual),
        Kind::Greater => (2, BinaryOp::Greater),
        Kind::GreaterEqual => (2, BinaryOp::GreaterEqual),
        Kind::Plus => (3, BinaryOp::Add),
        Kind::Minus => (3, BinaryOp::Subtract),
        Kind::Star => (4, BinaryOp::Multiply),
        Kind::Slash => (4, BinaryOp::Divide),
        _ => return None,
    })
}

fn label(kind: &Kind) -> String {
    match kind {
        Kind::Identifier(name) => format!("identifier '{name}'"),
        Kind::Integer(value) => format!("integer '{value}'"),
        Kind::String(_) => "string literal".to_owned(),
        Kind::End => "end of file".to_owned(),
        Kind::LeftParen => "'('".to_owned(),
        Kind::RightParen => "')'".to_owned(),
        Kind::LeftBrace => "'{'".to_owned(),
        Kind::RightBrace => "'}'".to_owned(),
        Kind::Comma => "','".to_owned(),
        Kind::Colon => "':'".to_owned(),
        Kind::Semicolon => "';'".to_owned(),
        Kind::Dot => "'.'".to_owned(),
        other => format!("'{other:?}'"),
    }
}

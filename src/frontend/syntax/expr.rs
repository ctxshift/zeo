use super::lexer::reserved;
use super::parser::Parser;
use super::{
    Block, Diagnostic, Expression, ExpressionKind, GenericArgument, Result, Token, TypeExpr,
    TypeKind,
};

impl Parser {
    pub(super) fn expression(&mut self, minimum: u8) -> Result<Expression> {
        let mut left = self.prefix()?;
        let mut compared = false;
        loop {
            let precedence = match self.tokens[self.index].text.as_str() {
                "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=" => 1,
                "||" => 2,
                "&&" => 3,
                "==" | "!=" | "<" | "<=" | ">" | ">=" => 4,
                "|" => 5,
                "^" => 6,
                "&" => 7,
                "<<" | ">>" => 8,
                "+" | "-" => 9,
                "*" | "/" | "%" => 10,
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            let token = self.take();
            if precedence == 4 && compared {
                return Err(Diagnostic::new(
                    token.offset,
                    "comparisons cannot chain; use parentheses",
                ));
            }
            compared |= precedence == 4;
            let right = self.expression(if precedence == 1 { 1 } else { precedence + 1 })?;
            let kind = if token.text == "=" {
                ExpressionKind::Assign(Box::new(left), Box::new(right))
            } else if matches!(
                token.text.as_str(),
                "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
            ) {
                ExpressionKind::CompoundAssign(Box::new(left), Box::new(right))
            } else {
                ExpressionKind::Binary(Box::new(left), Box::new(right))
            };
            left = Expression { token, kind };
        }
        Ok(left)
    }

    fn prefix(&mut self) -> Result<Expression> {
        let token = self.take();
        #[cfg(feature = "host")]
        let grouped_start = (token.text == "(").then_some(token.offset);
        let mut expression = match token.text.as_str() {
            "closure" | "test" if self.at(".") => Expression {
                token,
                kind: ExpressionKind::Name,
            },
            "closure" => {
                self.expect("[")?;
                let mut captures = Vec::new();
                while !self.at("]") {
                    if !self.at("&") && !self.at("move") {
                        return Err(Diagnostic::new(
                            self.tokens[self.index].offset,
                            "captures require explicit & or move",
                        ));
                    }
                    captures.push(self.expression_allow_struct()?);
                    if !self.at(",") {
                        break;
                    }
                    self.take();
                }
                self.expect("]")?;
                let mut function = self.path()?;
                function.text = format!("$closure.{}", function.text);
                Expression {
                    token,
                    kind: ExpressionKind::Call(
                        Box::new(Expression {
                            token: function,
                            kind: ExpressionKind::Name,
                        }),
                        captures,
                    ),
                }
            }
            "dyn" => {
                let owned = self.at("own");
                if owned {
                    self.take();
                }
                let mut interface = self.path()?;
                interface.text = format!(
                    "${}.{}",
                    if owned { "owner_view" } else { "view" },
                    interface.text
                );
                self.expect("(")?;
                let value = self.expression_allow_struct()?;
                self.expect(")")?;
                Expression {
                    token,
                    kind: ExpressionKind::Call(
                        Box::new(Expression {
                            token: interface,
                            kind: ExpressionKind::Name,
                        }),
                        vec![value],
                    ),
                }
            }
            "comptime" if self.at("if") => {
                self.take();
                self.parse_if_expr(token, true)?
            }
            "if" => self.parse_if_expr(token, false)?,
            "match" => self.parse_match_expr(token)?,
            "try" => Expression {
                token,
                kind: ExpressionKind::Try(Box::new(self.prefix()?)),
            },
            "move" => Expression {
                token,
                kind: ExpressionKind::Move(Box::new(self.prefix()?)),
            },
            "await" => Expression {
                token,
                kind: ExpressionKind::Await(Box::new(self.prefix()?)),
            },
            "&" => {
                let mutable = self.at("mut");
                if mutable {
                    self.take();
                }
                Expression {
                    token,
                    kind: ExpressionKind::Borrow {
                        inner: Box::new(self.prefix()?),
                        mutable,
                    },
                }
            }
            "*" => Expression {
                token,
                kind: ExpressionKind::Deref(Box::new(self.prefix()?)),
            },
            "[" => {
                let mut values = Vec::new();
                while !self.at("]") {
                    values.push(self.expression_allow_struct()?);
                    if values.len() == 1 && self.at(";") {
                        break;
                    }
                    if !self.comma()? {
                        break;
                    }
                }
                let kind = if self.at(";") {
                    self.take();
                    ExpressionKind::Repeat(Box::new(values.pop().unwrap()), self.length_token()?)
                } else {
                    ExpressionKind::Array(values)
                };
                let end = self.expect("]")?.end;
                Expression {
                    token: Token { end, ..token },
                    kind,
                }
            }
            "!" => Expression {
                token,
                kind: ExpressionKind::Not(Box::new(self.prefix()?)),
            },
            "-" if self.tokens[self.index]
                .text
                .starts_with(|c: char| c.is_ascii_digit()) =>
            {
                let number = self.take();
                if !number.text.starts_with(|c: char| c.is_ascii_digit()) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "runtime negation is not supported in the bootstrap",
                    ));
                }
                Expression {
                    token: Token {
                        text: format!("-{}", number.text),
                        offset: token.offset,
                        end: number.end,
                    },
                    kind: ExpressionKind::Literal,
                }
            }
            "-" | "~" => Expression {
                token,
                kind: ExpressionKind::Unary(Box::new(self.prefix()?)),
            },
            "(" => {
                let mut inner = if self.at(")") {
                    Expression {
                        token,
                        kind: ExpressionKind::Void,
                    }
                } else {
                    self.expression_allow_struct()?
                };
                if self.at(",") {
                    self.take();
                    let mut values = vec![inner];
                    while !self.at(")") {
                        values.push(self.expression_allow_struct()?);
                        if !self.comma()? {
                            break;
                        }
                    }
                    inner = Expression {
                        token: self.tokens[self.index].clone(),
                        kind: ExpressionKind::Tuple(values),
                    };
                }
                let close = self.expect(")")?;
                if matches!(inner.kind, ExpressionKind::Void | ExpressionKind::Tuple(_)) {
                    inner.token.end = close.end;
                }
                inner
            }
            "true" | "false" => Expression {
                token,
                kind: ExpressionKind::Literal,
            },
            text if text.starts_with('"') || text.starts_with("b\"") || text.starts_with("b'") => {
                Expression {
                    token,
                    kind: ExpressionKind::Literal,
                }
            }
            text if text.starts_with(|c: char| c.is_ascii_digit()) => Expression {
                token,
                kind: ExpressionKind::Literal,
            },
            text if text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && (!reserved(text) || text == "comptime") =>
            {
                Expression {
                    token,
                    kind: ExpressionKind::Name,
                }
            }
            _ => return Err(Diagnostic::new(token.offset, "expected expression").end(token.end)),
        };
        loop {
            if self.at(".") {
                self.take();
                let next = if self.tokens[self.index]
                    .text
                    .starts_with(|c: char| c.is_ascii_digit())
                    || matches!(
                        self.tokens[self.index].text.as_str(),
                        "comptime" | "test" | "closure" | "var"
                    ) {
                    self.take()
                } else {
                    self.name()?
                };
                if matches!(expression.kind, ExpressionKind::Name) {
                    expression.token.text.push('.');
                    expression.token.text.push_str(&next.text);
                    expression.token.end = next.end;
                } else {
                    for part in next.text.split('.') {
                        let field = Token {
                            text: part.into(),
                            ..next.clone()
                        };
                        expression = Expression {
                            token: field.clone(),
                            kind: ExpressionKind::Field(Box::new(expression), field),
                        };
                    }
                }
            } else if matches!(expression.kind, ExpressionKind::Name)
                && expression.token.text == "Callback"
                && self.at("<")
            {
                self.expect("<")?;
                let mut arguments = Vec::new();
                loop {
                    arguments.push(GenericArgument::Type(self.type_expr()?));
                    if self.at_angle_close() {
                        self.expect_angle_close()?;
                        break;
                    }
                    self.expect(",")?;
                }
                expression = Expression {
                    token: expression.token.clone(),
                    kind: ExpressionKind::Specialize(Box::new(expression), arguments),
                };
            } else if self.at(":")
                && self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|t| t.text == ":")
            {
                self.take();
                self.take();
                self.expect("<")?;
                let mut arguments = Vec::new();
                loop {
                    arguments.push(if self.at("comptime") {
                        self.take();
                        GenericArgument::Value(self.prefix()?)
                    } else if self.at("true") || self.at("false") {
                        GenericArgument::Type(TypeExpr {
                            token: self.take(),
                            kind: TypeKind::Name,
                        })
                    } else {
                        GenericArgument::Type(self.type_expr()?)
                    });
                    if self.at_angle_close() {
                        self.expect_angle_close()?;
                        break;
                    }
                    self.expect(",")?;
                }
                expression = Expression {
                    token: expression.token.clone(),
                    kind: ExpressionKind::Specialize(Box::new(expression), arguments),
                };
            } else if self.at("[") {
                let mut token = self.take();
                let index = self.expression_allow_struct()?;
                token.end = self.expect("]")?.end;
                expression = Expression {
                    token,
                    kind: ExpressionKind::Index(Box::new(expression), Box::new(index)),
                };
            } else if self.at("(") {
                let mut token = self.take();
                let mut arguments = Vec::new();
                while !self.at(")") {
                    arguments.push(self.expression_allow_struct()?);
                    if !self.comma()? {
                        break;
                    }
                }
                token.end = self.expect(")")?.end;
                #[cfg(feature = "host")]
                if let Some(start) = grouped_start {
                    self.grouped_callee_starts.insert(token.offset, start);
                }
                expression = Expression {
                    token,
                    kind: ExpressionKind::Call(Box::new(expression), arguments),
                };
            } else if self.allow_struct_literal && self.at("{") {
                let Some(ty_expr) = record_type_expr(&expression) else {
                    break;
                };
                self.take();
                let mut fields = Vec::new();
                while !self.at("}") {
                    let field = self.name()?;
                    let value = if self.at(":") {
                        self.take();
                        self.expression_allow_struct()?
                    } else {
                        Expression {
                            token: field.clone(),
                            kind: ExpressionKind::Name,
                        }
                    };
                    fields.push((field, value));
                    if !self.comma()? {
                        break;
                    }
                }
                let end = self.expect("}")?.end;
                let offset = ty_expr.token.offset;
                expression = Expression {
                    token: Token {
                        text: ty_expr.token.text.clone(),
                        offset,
                        end,
                    },
                    kind: ExpressionKind::Record(ty_expr, fields),
                };
            } else {
                break;
            }
        }
        Ok(expression)
    }

    pub(super) fn at_comptime_if(&self) -> bool {
        self.at("comptime")
            && self
                .tokens
                .get(self.index + 1)
                .is_some_and(|t| t.text == "if")
    }

    pub(super) fn parse_if_stmt(&mut self, comptime: bool) -> Result<super::Statement> {
        let condition = self.expression_no_struct()?;
        let yes = self.block()?;
        let no = if self.at("else") {
            self.take();
            if self.at("if") {
                self.take();
                vec![self.parse_if_stmt(comptime)?]
            } else if self.at_comptime_if() {
                self.take();
                self.take();
                vec![self.parse_if_stmt(true)?]
            } else {
                self.block()?
            }
        } else {
            Vec::new()
        };
        Ok(super::Statement::If {
            comptime,
            condition,
            yes,
            no,
        })
    }

    pub(super) fn parse_if_else_block(&mut self, comptime: bool) -> Result<Block> {
        if self.at("if") {
            let else_if_token = self.take();
            let nested = self.parse_if_expr(else_if_token, comptime)?;
            Ok(Block {
                statements: Vec::new(),
                tail: Some(Box::new(nested)),
            })
        } else if self.at_comptime_if() {
            let else_if_token = self.take();
            self.take();
            let nested = self.parse_if_expr(else_if_token, true)?;
            Ok(Block {
                statements: Vec::new(),
                tail: Some(Box::new(nested)),
            })
        } else {
            self.expr_block()
        }
    }

    pub(super) fn parse_block_if(
        &mut self,
        token: Token,
        comptime: bool,
        statements: &mut Vec<super::Statement>,
    ) -> Result<Option<Expression>> {
        let condition = self.expression_no_struct()?;
        let yes = self.expr_block()?;
        if self.at("else") {
            self.take();
            let no = self.parse_if_else_block(comptime)?;
            let end = self.tokens[self.index.saturating_sub(1)].end;
            let expr = Expression {
                token: Token { end, ..token },
                kind: ExpressionKind::If {
                    comptime,
                    condition: Box::new(condition),
                    yes,
                    no,
                },
            };
            if self.at("}") {
                return Ok(Some(expr));
            }
            if self.at(";") {
                self.take();
            }
            statements.push(super::Statement::Expression(expr));
        } else {
            if let Some(t) = yes.tail {
                return Err(Diagnostic::new(t.token.offset, "expected ';'"));
            }
            statements.push(super::Statement::If {
                comptime,
                condition,
                yes: yes.statements,
                no: Vec::new(),
            });
        }
        Ok(None)
    }

    pub(super) fn parse_if_expr(&mut self, token: Token, comptime: bool) -> Result<Expression> {
        let condition = self.expression_no_struct()?;
        let yes = self.expr_block()?;
        self.expect("else")?;
        let no = self.parse_if_else_block(comptime)?;
        let end = self.tokens[self.index.saturating_sub(1)].end;
        Ok(Expression {
            token: Token { end, ..token },
            kind: ExpressionKind::If {
                comptime,
                condition: Box::new(condition),
                yes,
                no,
            },
        })
    }

    pub(super) fn parse_match_expr(&mut self, token: Token) -> Result<Expression> {
        let value = self.expression_no_struct()?;
        let (arms, end) = self.parse_match_arms()?;
        Ok(Expression {
            token: Token { end, ..token },
            kind: ExpressionKind::Match {
                value: Box::new(value),
                arms,
            },
        })
    }
}

fn record_type_expr(expression: &Expression) -> Option<TypeExpr> {
    match &expression.kind {
        ExpressionKind::Name => Some(TypeExpr {
            token: expression.token.clone(),
            kind: TypeKind::Name,
        }),
        ExpressionKind::Specialize(inner, args) if matches!(inner.kind, ExpressionKind::Name) => {
            let mut type_args = Vec::with_capacity(args.len());
            for arg in args {
                match arg {
                    GenericArgument::Type(ty) => type_args.push(ty.clone()),
                    GenericArgument::Value(expr)
                        if matches!(expr.kind, ExpressionKind::Name | ExpressionKind::Literal) =>
                    {
                        type_args.push(TypeExpr {
                            token: expr.token.clone(),
                            kind: TypeKind::Name,
                        });
                    }
                    GenericArgument::Value(_) => return None,
                }
            }
            Some(TypeExpr {
                token: inner.token.clone(),
                kind: TypeKind::Applied(type_args),
            })
        }
        _ => None,
    }
}

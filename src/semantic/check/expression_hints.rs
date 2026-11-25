//! Record construction and bidirectional expression type hints.
use super::{
    Checker, Diagnostic, E, Expression, ExpressionKind, Integer, Mode, Number, Result, Token, Type,
    syntax,
};

impl Checker<'_> {
    pub(super) fn record_value(
        &mut self,
        ty: Type,
        fields: &[(Token, syntax::Expression)],
        token: &Token,
    ) -> Result<Expression> {
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                token.offset,
                "record construction requires a record type",
            ));
        };
        let crate::aggregate::Shape::Record {
            fields: declared,
            tuple,
            ..
        } = self.types.get(key)
        else {
            return Err(Diagnostic::new(
                token.offset,
                "record construction requires a record type",
            ));
        };
        if *tuple {
            return Err(Diagnostic::new(
                token.offset,
                "tuple struct requires positional construction Type(...)",
            ));
        }
        let count = declared.len();
        let mut values = Vec::new();
        for (name, value) in fields {
            let (index, expected) = self.types.field(self.project, self.file, ty, name)?;
            if values.iter().any(|(i, _)| *i == index) {
                return Err(Diagnostic::new(name.offset, "duplicate field initializer"));
            }
            let checked = self.expression_with(value, Some(expected))?;
            self.require(checked.ty, expected, value.span())?;
            values.push((index, checked));
        }
        if values.len() != count {
            return Err(Diagnostic::new(
                token.offset,
                "record construction must initialize every field",
            ));
        }
        self.reference_value(Expression {
            ty,
            kind: ExpressionKind::Aggregate(values),
        })
    }

    pub(super) fn tuple_record_value(
        &mut self,
        ty: Type,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                token.offset,
                "tuple struct construction requires a record type",
            ));
        };
        let crate::aggregate::Shape::Record {
            fields: declared,
            tuple,
            ..
        } = self.types.get(key)
        else {
            return Err(Diagnostic::new(
                token.offset,
                "tuple struct construction requires a record type",
            ));
        };
        if !*tuple {
            return Err(Diagnostic::new(
                token.offset,
                "named struct requires brace construction Type { fields }",
            ));
        }
        let count = declared.len();
        if args.len() != count {
            return Err(Diagnostic::new(
                token.offset,
                format!("expected {count} arguments, found {}", args.len()),
            )
            .code("E0302"));
        }
        let mut values = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let field_token = Token {
                text: index.to_string(),
                offset: token.offset,
                end: token.end,
            };
            let (_, expected) = self
                .types
                .field(self.project, self.file, ty, &field_token)?;
            let checked = self.expression_with(arg, Some(expected))?;
            self.require(checked.ty, expected, arg.span())?;
            values.push((index, checked));
        }
        self.reference_value(Expression {
            ty,
            kind: ExpressionKind::Aggregate(values),
        })
    }

    pub(super) fn expression(&mut self, value: &syntax::Expression) -> Result<Expression> {
        self.expression_with(value, None)
    }

    pub(super) fn deref_type(&self, mut ty: Type) -> Type {
        while let Some((inner, _)) = self.types.reference_parts(ty) {
            ty = inner;
        }
        ty
    }

    pub(super) fn hint(&self, value: &syntax::Expression) -> Option<Type> {
        match &value.kind {
            E::Name => {
                if let Some((id, fields)) = self.static_name(&value.token.text) {
                    let mut ty = self.statics[id].ty;
                    for name in fields {
                        ty = self.deref_type(ty);
                        ty = self
                            .types
                            .field(
                                self.project,
                                self.file,
                                ty,
                                &Token {
                                    text: name.into(),
                                    ..value.token.clone()
                                },
                            )
                            .ok()?
                            .1;
                    }
                    return Some(ty);
                }
                let mut names = value.token.text.split('.');
                let root = Token {
                    text: names.next()?.into(),
                    ..value.token.clone()
                };
                let mut ty = self.lookup(&root)?.ty;
                for name in names {
                    ty = self.deref_type(ty);
                    ty = self
                        .types
                        .field(
                            self.project,
                            self.file,
                            ty,
                            &Token {
                                text: name.into(),
                                ..value.token.clone()
                            },
                        )
                        .ok()?
                        .1;
                }
                Some(ty)
            }
            E::Field(base, token) => self
                .types
                .field(
                    self.project,
                    self.file,
                    self.deref_type(self.hint(base)?),
                    token,
                )
                .ok()
                .map(|(_, ty)| ty),
            E::Index(base, _) => {
                let raw_base = self.hint(base)?;
                if let Some(element) = self.types.raw_ptr_element(raw_base) {
                    return Some(element);
                }
                let base_ty = self.deref_type(raw_base);
                if matches!(
                    self.types.memory_kind(base_ty),
                    Some(crate::memory::Kind::Slice | crate::memory::Kind::SliceMut)
                ) {
                    return Some(Type::Integer(Integer {
                        signed: false,
                        bits: 8,
                        index: false,
                    }));
                }
                self.array_element(base_ty, &value.token)
                    .ok()
                    .map(|(ty, _)| ty)
            }
            E::Deref(inner) => {
                let inner_ty = self.hint(inner)?;
                self.types
                    .raw_ptr_element(inner_ty)
                    .or_else(|| self.types.reference_parts(inner_ty).map(|(ty, _)| ty))
            }
            E::Try(inner) => self
                .map_err_hint(inner)
                .map(|(success, _)| success)
                .or_else(|| {
                    self.hint(inner).and_then(|ty| {
                        self.types
                            .result_parts(ty)
                            .map(|(ty, _)| ty)
                            .or_else(|| self.types.option_parts(ty))
                    })
                }),
            E::If {
                comptime,
                condition,
                yes,
                no,
            } => {
                if *comptime
                    && let Ok(Some(taken)) =
                        crate::constants::try_eval_comptime_bool(self.project, self.file, condition)
                {
                    let branch = if taken { yes } else { no };
                    return branch.tail.as_deref().and_then(|tail| self.hint(tail));
                }
                yes.tail
                    .as_deref()
                    .and_then(|tail| self.hint(tail))
                    .or_else(|| no.tail.as_deref().and_then(|tail| self.hint(tail)))
            }
            E::Match { arms, .. } => arms
                .iter()
                .find_map(|arm| arm.tail.as_deref().and_then(|tail| self.hint(tail))),
            E::Call(callee, args) => self
                .signatures
                .get(&callee.token.text)
                .map(|signature| signature.task.unwrap_or(signature.result))
                .or_else(|| {
                    let (success, error) = self.map_err_hint(value)?;
                    self.types.find_result(success, error)
                })
                .or_else(|| {
                    let intrinsic = self.intrinsic_name(&callee.token.text);
                    if self.numeric_builtins && intrinsic.starts_with("num.") {
                        let name = &intrinsic[4..];
                        if let Some(op) = crate::arithmetic::bitops::Operation::parse(name) {
                            return if op.counts() {
                                Some(crate::arithmetic::bitops::COUNT_TYPE)
                            } else {
                                self.hint(args.first()?)
                            };
                        }
                        if name == "from_bits" {
                            return Type::parse(
                                &args.first()?.token,
                                self.project.settings.pointer_bits,
                            )
                            .ok();
                        }
                        if name == "to_bits" {
                            let Type::Float(format) = self.hint(args.first()?)? else {
                                return None;
                            };
                            return Some(Type::Integer(Integer {
                                signed: false,
                                bits: format.bits(),
                                index: false,
                            }));
                        }
                        if let Some(mode) = Mode::parse(name) {
                            let target = Number::from_type(
                                Type::parse(
                                    &args.first()?.token,
                                    self.project.settings.pointer_bits,
                                )
                                .ok()?,
                            )?;
                            return if mode.checked() {
                                self.types.find_optional(target.ty())
                            } else {
                                Some(target.ty())
                            };
                        }
                        if matches!(name, "is_ok" | "is_nan" | "is_inf" | "signbit") {
                            return Some(Type::Bool);
                        }
                        if name == "value_or" {
                            return args
                                .first()
                                .and_then(|arg| {
                                    self.hint(arg)
                                        .and_then(|ty| self.types.option_parts(ty))
                                        .or_else(|| self.checked_numeric_hint(arg))
                                })
                                .or_else(|| args.get(1).and_then(|arg| self.hint(arg)));
                        }
                        let ty = if name.ends_with("_shl") || name.ends_with("_shr") {
                            args.first().and_then(|arg| self.hint(arg))
                        } else {
                            args.iter().find_map(|arg| self.hint(arg))
                        }?;
                        if name.starts_with("checked_") {
                            self.types.find_optional(ty)
                        } else {
                            Some(ty)
                        }
                    } else if crate::constants::is_comptime_bool_property(intrinsic.as_ref()) {
                        Some(Type::Bool)
                    } else if matches!(intrinsic.as_ref(), "mem.size_of" | "mem.align_of") {
                        Some(Type::Integer(Integer {
                            signed: false,
                            bits: self.project.settings.pointer_bits,
                            index: true,
                        }))
                    } else if matches!(intrinsic.as_ref(), "storage.get" | "storage.get_mut")
                        && crate::aggregate::Types::builtin_generic(
                            self.project,
                            self.file,
                            "storage",
                        )
                        && !self.intrinsic_shadowed("storage", &callee.token)
                    {
                        let first = args.first()?;
                        let mut vec_arg = first;
                        if let E::Borrow { inner, .. } = &first.kind {
                            vec_arg = inner;
                        }
                        let vec_ty = self.deref_type(self.hint(vec_arg)?);
                        let (crate::memory::objects::Kind::Vector, element) =
                            self.types.object_parts(vec_ty)?
                        else {
                            return None;
                        };
                        self.types
                            .find_reference(element, intrinsic.as_ref() == "storage.get_mut")
                    } else {
                        None
                    }
                }),
            E::Binary(left, right) => self.hint(left).or_else(|| {
                if matches!(value.token.text.as_str(), "<<" | ">>") {
                    None
                } else {
                    self.hint(right)
                }
            }),
            E::Move(inner) | E::Unary(inner) => self.hint(inner),
            _ => None,
        }
    }

    fn map_err_hint(&self, value: &syntax::Expression) -> Option<(Type, Type)> {
        let E::Call(callee, arguments) = &value.kind else {
            return None;
        };
        let receiver = self.map_err_receiver(callee)?;
        let [mapper] = arguments.as_slice() else {
            return None;
        };
        let (success, _) = self
            .map_err_hint(&receiver)
            .or_else(|| self.types.result_parts(self.hint(&receiver)?))?;
        Some((success, self.map_err_mapper(mapper)?.result))
    }

    fn checked_numeric_hint(&self, value: &syntax::Expression) -> Option<Type> {
        let syntax::ExpressionKind::Call(callee, args) = &value.kind else {
            return None;
        };
        let intrinsic = self.intrinsic_name(&callee.token.text);
        let name = intrinsic.strip_prefix("num.")?;
        if let Some(mode) = Mode::parse(name)
            && mode.checked()
        {
            return Type::parse(&args.first()?.token, self.project.settings.pointer_bits).ok();
        }
        if name.starts_with("checked_") {
            let shift = name.ends_with("_shl") || name.ends_with("_shr");
            return if shift {
                args.first().and_then(|arg| self.hint(arg))
            } else {
                args.iter().find_map(|arg| self.hint(arg))
            };
        }
        None
    }
}

use super::{
    Checker, Diagnostic, E, Expression, ExpressionKind, Integer, Mode, Number, Result, Rounding,
    Token, Type, declarations::Signature, syntax,
};

impl Checker<'_> {
    pub(super) fn intrinsic_name<'a>(&self, name: &'a str) -> std::borrow::Cow<'a, str> {
        crate::intrinsics::qualified(name, &self.project.sources[self.file].imports)
    }

    pub(super) fn intrinsic_shadowed(&self, namespace: &str, token: &Token) -> bool {
        if self.intrinsic_name(&token.text) != token.text {
            return false;
        }
        self.lookup(&Token {
            text: namespace.into(),
            ..token.clone()
        })
        .is_some()
    }

    pub(super) fn reject_bare_intrinsic(&self, token: &Token) -> Result<()> {
        let Some((namespace, _)) = token.text.split_once('.') else {
            return Ok(());
        };
        if !crate::intrinsics::is_namespace(namespace)
            || self.project.sources[self.file]
                .imports
                .contains_key(namespace)
            || self
                .lookup(&Token {
                    text: namespace.into(),
                    ..token.clone()
                })
                .is_some()
        {
            return Ok(());
        }
        Err(Diagnostic::new(
            token.offset,
            format!(
                "unqualified intrinsic namespace '{namespace}'; write 'use intrinsic;' and call 'intrinsic.{}'",
                token.text
            ),
        )
        .end(token.end)
        .code("E0302"))
    }

    pub(super) fn intrinsic_call(
        &mut self,
        callee: &syntax::Expression,
        arguments: &[syntax::Expression],
        value_token: &Token,
        expected: Option<Type>,
    ) -> Result<Option<Expression>> {
        let offset = value_token.offset;
        let imported = crate::intrinsics::imported_operation(
            &callee.token.text,
            &self.project.sources[self.file].imports,
        );
        let intrinsic = imported.as_deref().unwrap_or(&callee.token.text);
        if let Some(operation) = intrinsic.strip_prefix("text.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "text")
            && !self.intrinsic_shadowed("text", &callee.token)
        {
            return Ok(Some(self.text_operation(
                operation,
                arguments,
                &callee.token,
                expected,
            )?));
        }
        if let Some((namespace, operation)) = intrinsic.split_once('.')
            && matches!(namespace, "atomic" | "cell")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, namespace)
            && !self.intrinsic_shadowed(namespace, &callee.token)
        {
            return Ok(Some(self.interior_operation(
                if namespace == "atomic" {
                    crate::interior::Kind::Atomic(crate::interior::AtomicKind::I32)
                } else {
                    crate::interior::Kind::Cell
                },
                operation,
                arguments,
                &callee.token,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("sync.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "sync")
            && !self.intrinsic_shadowed("sync", &callee.token)
        {
            return Ok(Some(self.sync_operation(
                operation,
                arguments,
                &callee.token,
                expected,
            )?));
        }
        if let Some((namespace, operation)) = intrinsic.split_once('.')
            && matches!(namespace, "env" | "io" | "fs" | "time" | "os")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, namespace)
            && !self.intrinsic_shadowed(namespace, &callee.token)
        {
            return Ok(Some(self.host_os_operation(
                namespace,
                operation,
                arguments,
                &callee.token,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("net.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "net")
            && !self.intrinsic_shadowed("net", &callee.token)
        {
            return Ok(Some(self.net_operation(
                operation,
                arguments,
                &callee.token,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("poll.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "poll")
            && !self.intrinsic_shadowed("poll", &callee.token)
        {
            return Ok(Some(self.poll_operation(
                operation,
                arguments,
                &callee.token,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("cpu.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "cpu")
            && !self.intrinsic_shadowed("cpu", &callee.token)
        {
            return Ok(Some(self.cpu_operation(
                operation,
                arguments,
                &callee.token,
                false,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("thread.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "thread")
            && !self.intrinsic_shadowed("thread", &callee.token)
        {
            return Ok(Some(self.permission(
                operation,
                arguments,
                &callee.token,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("cancel.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "cancel")
            && !self.intrinsic_shadowed("cancel", &callee.token)
        {
            return Ok(Some(self.cancellation_operation(
                operation,
                arguments,
                &callee.token,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("task.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "task")
            && !self.intrinsic_shadowed("task", &callee.token)
        {
            return Ok(Some(self.task_operation(
                operation,
                arguments,
                &callee.token,
                expected,
            )?));
        }
        if let Some(function) = callee.token.text.strip_prefix("$closure.") {
            return Ok(Some(self.make_closure(
                &Token {
                    text: function.into(),
                    ..callee.token.clone()
                },
                arguments,
            )?));
        }
        if intrinsic == "closure.call" {
            return Ok(Some(self.call_closure(arguments, &callee.token)?));
        }
        if let Some(interface) = callee.token.text.strip_prefix("$owner_view.") {
            return Ok(Some(self.owned_dynamic_view(
                &Token {
                    text: interface.into(),
                    ..callee.token.clone()
                },
                arguments,
            )?));
        }
        if let Some(operation) = intrinsic.strip_prefix("view.")
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "view")
            && !self.intrinsic_shadowed("view", &callee.token)
        {
            return Ok(Some(self.owned_view_operation(
                operation,
                arguments,
                &callee.token,
            )?));
        }
        if let Some(interface) = callee.token.text.strip_prefix("$view.") {
            return Ok(Some(self.dynamic_view(
                &Token {
                    text: interface.into(),
                    ..callee.token.clone()
                },
                arguments,
            )?));
        }
        if let Some(text) =
            crate::constants::comptime_property_literal(self.project, intrinsic, offset)?
        {
            if !arguments.is_empty() {
                return Err(Diagnostic::new(
                    offset,
                    "comptime property expects no arguments",
                ));
            }
            return Ok(Some(self.expression_with(
                &syntax::Expression {
                    token: Token {
                        text,
                        ..value_token.clone()
                    },
                    kind: E::Literal,
                },
                expected,
            )?));
        }
        if intrinsic == "comptime.eval" {
            if arguments.len() != 1 {
                return Err(Diagnostic::new(
                    offset,
                    "comptime.eval expects one expression",
                ));
            }
            let barrier_base = self.folded_verification_barriers.len();
            let inner = self.expression_with(&arguments[0], expected)?;
            self.folded_verification_barriers.truncate(barrier_base);
            if !crate::comptime::is_comptime_eval_type(self.types, inner.ty) {
                return Err(Diagnostic::new(
                    offset,
                    "comptime currently returns an integer, float, boolean, raw pointer, callback, or fixed-size array",
                ));
            }
            return Ok(Some(Expression {
                source_offset: None,
                ty: inner.ty,
                kind: ExpressionKind::Comptime(Box::new(inner), offset),
            }));
        }
        if let Some(name) = intrinsic.strip_prefix("arena.")
            && self.project.sources[self.file]
                .imports
                .get("arena")
                .is_none_or(|module| module.starts_with("builtin:"))
        {
            return Ok(Some(self.region_operation(
                true,
                name,
                arguments,
                value_token,
            )?));
        }
        if let Some(name) = intrinsic.strip_prefix("region.")
            && self.project.sources[self.file]
                .imports
                .get("region")
                .is_none_or(|module| module.starts_with("builtin:"))
        {
            return Ok(Some(self.region_operation(
                false,
                name,
                arguments,
                value_token,
            )?));
        }
        if let Some(name) = imported.as_deref().and_then(|op| op.strip_prefix("mem.")) {
            return Ok(Some(self.memory_operation(name, arguments, value_token)?));
        }
        if let Some(name) = imported
            .as_deref()
            .and_then(|op| op.strip_prefix("storage."))
        {
            return Ok(Some(self.vector_operation(
                name,
                arguments,
                value_token,
                expected,
            )?));
        }
        if let Some(name) = intrinsic.strip_prefix("map.")
            && self.project.sources[self.file]
                .imports
                .get("map")
                .is_none_or(|module| module.starts_with("builtin:"))
        {
            return Ok(Some(self.map_operation(
                name,
                arguments,
                value_token,
                expected,
            )?));
        }
        Ok(None)
    }

    fn call_argument(
        &mut self,
        argument: &syntax::Expression,
        expected: Type,
    ) -> Result<Expression> {
        if Self::is_place(argument)
            && matches!(self.types.reference_parts(expected), Some((_, true)))
            && self
                .hint(argument)
                .is_some_and(|ty| matches!(self.types.reference_parts(ty), Some((_, true))))
        {
            let depth = self.pending_values.len();
            let loan_depth = self.temporary_loans.len();
            let deref = syntax::Expression {
                token: argument.token.clone(),
                kind: E::Deref(Box::new(argument.clone())),
            };
            let checked = self.borrow_place(&deref, true, &argument.token)?;
            let checked = self.reference_value(checked)?;
            self.pending_values.truncate(depth);
            self.temporary_loans.truncate(loan_depth);
            if let Some(loan) = self.reference_origin(&checked) {
                self.temporary_loans.push(loan);
            }
            return Ok(checked);
        }
        self.expression_with(argument, Some(expected))
    }

    pub(super) fn call_arguments(
        &mut self,
        arguments: &[syntax::Expression],
        parameters: &[Type],
        callee: Option<&Expression>,
        signature: Option<&Signature>,
    ) -> Result<Vec<Expression>> {
        let mut operands = arguments.iter().zip(parameters.iter().copied()).enumerate();
        let mut checked = Vec::with_capacity(arguments.len());
        if !callee.is_some_and(Expression::diverges) {
            for (index, (argument, ty)) in operands.by_ref() {
                let value = self.check_call_argument(argument, ty, signature, index)?;
                // Task construction has separate lowering from an eager call.
                let diverges =
                    value.diverges() && signature.is_none_or(|signature| signature.task.is_none());
                checked.push(value);
                if diverges {
                    break;
                }
            }
        }
        if operands.len() != 0 {
            self.check_unreachable_call_arguments(operands, signature)?;
        }
        Ok(checked)
    }

    fn check_call_argument(
        &mut self,
        argument: &syntax::Expression,
        ty: Type,
        signature: Option<&Signature>,
        index: usize,
    ) -> Result<Expression> {
        let value = self.call_argument(argument, ty)?;
        self.require(value.ty, ty, argument.span()).map_err(|e| {
            if let Some(signature) = signature {
                e.related(self.project.sources[signature.file].label(
                    signature.parameter_offsets[index],
                    "parameter type declared here",
                ))
            } else {
                e
            }
        })?;
        Ok(value)
    }

    fn check_unreachable_call_arguments<'s>(
        &mut self,
        mut operands: impl Iterator<Item = (usize, (&'s syntax::Expression, Type))>,
        signature: Option<&Signature>,
    ) -> Result<()> {
        self.check_unreachable(|checker| {
            operands.try_for_each(|(index, (argument, ty))| {
                checker
                    .check_call_argument(argument, ty, signature, index)
                    .map(|_| ())
            })
        })
    }

    pub(super) fn function_call(
        &mut self,
        callee: &syntax::Expression,
        arguments: &[syntax::Expression],
        offset: usize,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let imported = crate::intrinsics::imported_operation(
            &callee.token.text,
            &self.project.sources[self.file].imports,
        );
        let intrinsic = imported.as_deref().unwrap_or(&callee.token.text);
        if !matches!(callee.kind, E::Name)
            || self
                .lookup(&Token {
                    text: callee.token.text.split('.').next().unwrap().into(),
                    offset: callee.token.offset,
                    end: callee.token.end,
                })
                .is_some()
        {
            let callee_expr = self.expression(callee)?;
            if let Type::Aggregate(key) = callee_expr.ty
                && let crate::aggregate::Shape::Callback { parameters, result } =
                    self.types.get(key).clone()
            {
                if arguments.len() != parameters.len() {
                    return Err(Diagnostic::new(
                        offset,
                        format!(
                            "expected {} arguments, found {}",
                            parameters.len(),
                            arguments.len()
                        ),
                    )
                    .code("E0302"));
                }
                let checked =
                    self.call_arguments(arguments, &parameters, Some(&callee_expr), None)?;
                return Ok(Expression {
                    source_offset: None,
                    ty: result,
                    kind: ExpressionKind::CallbackCall {
                        callee: Box::new(callee_expr),
                        arguments: checked,
                    },
                });
            }
            return Err(
                Diagnostic::new(callee.token.offset, "expected a function or callback")
                    .end(callee.token.end),
            );
        }
        if intrinsic == "test.expect"
            && !self.project.sources[self.file].imports.contains_key("test")
        {
            return self.test_expect(arguments, &callee.token);
        }
        if self.numeric_builtins
            && let Some(name) = intrinsic.strip_prefix("num.")
        {
            return self.numeric(name, arguments, expected, &callee.token);
        }
        match imported.as_deref() {
            Some("ffi.callback") => return self.callback(arguments, &callee.token),
            Some("ffi.callback_null") => return self.callback_null(arguments, &callee.token),
            _ => {}
        }
        if crate::aggregate::Types::builtin_generic(self.project, self.file, "ownership")
            && let Some(name) = intrinsic.strip_prefix("ownership.")
        {
            return self.ownership_operation(name, arguments, &callee.token);
        }
        if !self.signatures.contains_key(&callee.token.text)
            && let Some(value) = self.variant_call(&callee.token, arguments, expected)?
        {
            return Ok(value);
        }
        if !self.signatures.contains_key(&callee.token.text)
            && !self.forbidden.contains_key(&callee.token.text)
            && let Some(value) = self.tuple_record_call(&callee.token, arguments, expected)?
        {
            return Ok(value);
        }
        let signature = self.signatures.get(&callee.token.text).ok_or_else(|| {
            if let Some((message, file, offset, label)) = self.forbidden.get(&callee.token.text) {
                Diagnostic::new(callee.token.offset, message.clone())
                    .end(callee.token.end)
                    .code("E0203")
                    .related(self.project.sources[*file].label(*offset, label))
            } else {
                Self::unknown(
                    &callee.token,
                    "function",
                    self.signatures.keys().map(String::as_str),
                )
            }
        })?;
        self.record_function_reference(&callee.token, signature);
        if (signature.boundary == Some(syntax::Boundary::Import) || signature.unsafe_call)
            && self.unsafe_depth == 0
        {
            return Err(Diagnostic::new(
                callee.token.offset,
                "foreign calls require an unsafe block and a reviewed C safety contract",
            ));
        }
        if arguments.len() != signature.parameters.len() {
            return Err(Diagnostic::new(
                offset,
                format!(
                    "expected {} arguments, found {}",
                    signature.parameters.len(),
                    arguments.len()
                ),
            )
            .code("E0302")
            .related(
                self.project.sources[signature.file]
                    .label(signature.offset, "function declared here"),
            ));
        }
        let checked =
            self.call_arguments(arguments, &signature.parameters, None, Some(signature))?;
        #[cfg(feature = "host")]
        if !self.abstract_validation
            && let Some(targets) = &self.project.call_targets
        {
            targets
                .lock()
                .expect("call targets lock poisoned")
                .entry((self.file, offset))
                .or_default()
                .insert((signature.file, signature.offset));
        }
        if let Some(task) = signature.task {
            return Ok(self.task_value(task, signature.id, checked));
        }
        Ok(Expression {
            source_offset: Some(callee.token.offset),
            ty: signature.result,
            kind: ExpressionKind::Call(signature.id, checked),
        })
    }

    pub(super) fn record_function_reference(
        &self,
        token: &Token,
        signature: &super::declarations::Signature,
    ) {
        if self.project.symbols.is_some() {
            let target = self
                .project
                .function_reference_token(signature.file, signature.offset);
            self.project.record_symbol(
                self.file,
                token,
                (signature.file, &target),
                crate::symbols::SymbolKind::Function,
                self.project.function_detail(
                    signature.file,
                    target.offset,
                    &signature
                        .parameters
                        .iter()
                        .map(|ty| self.types.name(*ty))
                        .collect::<Vec<_>>(),
                    &self.types.name(signature.result),
                ),
            );
        }
    }

    pub(super) fn variant_call(
        &mut self,
        name: &Token,
        args: &[syntax::Expression],
        expected: Option<Type>,
    ) -> Result<Option<Expression>> {
        let inferred = if name.text == "Option.Some"
            && expected.is_none()
            && args.len() == 1
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "Option")
        {
            let value = self.expression(&args[0])?;
            let ty = self.types.optional(value.ty, name)?;
            Some((ty, value))
        } else {
            None
        };
        let Some((ty, tag, variant)) = self.types.variant(
            self.project,
            self.file,
            name,
            expected.or(inferred.as_ref().map(|(ty, _)| *ty)),
        )?
        else {
            return Ok(None);
        };
        let payload = if let Some(payload) = variant.payload {
            let Type::Aggregate(key) = payload else {
                unreachable!()
            };
            let crate::aggregate::Shape::Tuple(types) = self.types.get(key) else {
                return Err(Diagnostic::new(
                    name.offset,
                    "named variant payload requires Type.Variant { fields }",
                ));
            };
            let types = types.clone();
            if args.len() != types.len() {
                return Err(Diagnostic::new(
                    name.offset,
                    "wrong number of variant payload arguments",
                ));
            }
            let mut values = Vec::new();
            if let Some((_, value)) = inferred {
                values.push((0, value));
            } else {
                for (index, (value, ty)) in args.iter().zip(types).enumerate() {
                    let checked = self.expression_with(value, Some(ty))?;
                    self.require(checked.ty, ty, value.span())?;
                    values.push((index, checked));
                }
            }
            Some(Box::new(self.reference_value(Expression {
                source_offset: None,
                ty: payload,
                kind: ExpressionKind::Aggregate(values),
            })?))
        } else {
            if !args.is_empty() {
                return Err(Diagnostic::new(
                    name.offset,
                    "unit variant does not take payload arguments",
                ));
            }
            None
        };
        self.types
            .record_variant_symbol(self.project, self.file, name, ty, &variant);
        Ok(Some(Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Variant(tag, payload),
        }))
    }

    pub(super) fn tuple_record_call(
        &mut self,
        name: &Token,
        args: &[syntax::Expression],
        expected: Option<Type>,
    ) -> Result<Option<Expression>> {
        let (candidates, inaccessible) =
            crate::aggregate::lookup_declaration(self.project, self.file, name);
        let is_record = match candidates.as_slice() {
            [(_, crate::aggregate::Declaration::Record(_))] => true,
            [] => matches!(
                inaccessible,
                Some((_, crate::aggregate::Declaration::Record(_)))
            ),
            _ => false,
        };
        if !is_record {
            return Ok(None);
        }
        let ty = match self.types.named(self.project, self.file, name) {
            Ok(ty) => ty,
            Err(err) => {
                if let [(_, crate::aggregate::Declaration::Record(rec))] = candidates.as_slice()
                    && let Some(expected_ty @ Type::Aggregate(key)) = expected
                    && let Some((inst_file, inst_name, _, _)) =
                        self.types.instantiated_from.get(&key.c_name())
                    && candidates[0].0 == *inst_file
                    && inst_name == &rec.name.text
                {
                    expected_ty
                } else {
                    return Err(err);
                }
            }
        };
        Ok(Some(self.tuple_record_value(ty, args, name)?))
    }

    pub(super) fn test_expect(
        &mut self,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if arguments.len() != 1 {
            return Err(Diagnostic::new(
                token.offset,
                format!("expected 1 argument, found {}", arguments.len()),
            ));
        }
        let condition = self.condition(&arguments[0])?;
        let label = self.project.sources[self.file].label(token.offset, "assertion failed");
        Ok(Expression {
            source_offset: None,
            ty: Type::Void,
            kind: ExpressionKind::TestExpect(
                Box::new(condition),
                format!("{}:{}:{}", label.path, label.line, label.column),
            ),
        })
    }

    pub(super) fn numeric(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        expected: Option<Type>,
        token: &Token,
    ) -> Result<Expression> {
        let invalid = |message: &str| {
            Diagnostic::new(token.offset, message)
                .end(token.end)
                .code("E0302")
        };
        if let Some(op) = crate::arithmetic::bitops::Operation::parse(name) {
            if args.len() != 1 + usize::from(op.rotates()) {
                return Err(invalid("wrong unsigned bit operation argument count"));
            }
            let operand_type = self
                .hint(&args[0])
                .or_else(|| expected.filter(|_| !op.counts()));
            let value = self.expression_with(&args[0], operand_type)?;
            if !matches!(
                value.ty,
                Type::Integer(Integer {
                    signed: false,
                    bits: 8 | 16 | 32 | 64,
                    ..
                })
            ) {
                return Err(invalid(
                    "bit operations require u8, u16, u32, u64, or usize",
                ));
            }
            let count = crate::arithmetic::bitops::COUNT_TYPE;
            let ty = if op.counts() { count } else { value.ty };
            let mut arguments = vec![value];
            if op.rotates() {
                let shift = self.expression_with(&args[1], Some(count))?;
                self.require(shift.ty, count, args[1].span())?;
                arguments.push(shift);
            }
            return Ok(Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Numeric(name.into(), arguments),
            });
        }
        if name == "to_bits" {
            if args.len() != 1 {
                return Err(invalid("to_bits expects one floating value"));
            }
            let value = self.expression(&args[0])?;
            let Type::Float(format) = value.ty else {
                return Err(invalid("to_bits requires f32 or f64"));
            };
            return Ok(Expression {
                source_offset: None,
                ty: Type::Integer(Integer {
                    signed: false,
                    bits: format.bits(),
                    index: false,
                }),
                kind: ExpressionKind::Numeric(name.into(), vec![value]),
            });
        }
        if name == "from_bits" {
            if args.len() != 2 || !matches!(args[0].kind, E::Name) {
                return Err(invalid(
                    "from_bits expects f32 or f64 and its unsigned bits",
                ));
            }
            let Type::Float(format) =
                Type::parse(&args[0].token, self.project.settings.pointer_bits)?
            else {
                return Err(invalid("from_bits destination must be f32 or f64"));
            };
            let bits = Type::Integer(Integer {
                signed: false,
                bits: format.bits(),
                index: false,
            });
            let value = self.expression_with(&args[1], Some(bits))?;
            self.require(value.ty, bits, args[1].span())?;
            return Ok(Expression {
                source_offset: None,
                ty: Type::Float(format),
                kind: ExpressionKind::Numeric(name.into(), vec![value]),
            });
        }
        if let Some(mut mode) = Mode::parse(name) {
            let arity = if name == "round" { 3 } else { 2 };
            if args.len() != arity {
                return Err(invalid(
                    "conversion expects a destination type, a value, and an explicit mode for round",
                ));
            }
            if !matches!(args[0].kind, E::Name) {
                return Err(invalid("conversion destination must be a numeric type"));
            }
            let target = Number::from_type(Type::parse(
                &args[0].token,
                self.project.settings.pointer_bits,
            )?)
            .ok_or_else(|| invalid("numeric conversion destination required"))?;
            if name == "round" {
                if !matches!(args[2].kind, E::Name) {
                    return Err(invalid("explicit rounding mode required"));
                }
                self.reject_bare_intrinsic(&args[2].token)?;
                mode = Mode::Round(
                    Rounding::parse(&self.intrinsic_name(&args[2].token.text))
                        .ok_or_else(|| invalid("unknown rounding mode"))?,
                );
            }
            if let Some(spelling) = literal_spelling(&args[1]) {
                let (value, error) = crate::arithmetic::number_literal::convert(
                    &spelling, target, mode,
                )
                .map_err(|message| {
                    Diagnostic::new(args[1].token.offset, message).end(args[1].token.end)
                })?;
                return Ok(Expression {
                    source_offset: None,
                    ty: if mode.checked() {
                        self.types.optional(target.ty(), &args[0].token)?
                    } else {
                        target.ty()
                    },
                    kind: ExpressionKind::ConvertedLiteral(
                        mode,
                        Box::new(value),
                        error,
                        !crate::arithmetic::float::is_literal(&spelling),
                    ),
                });
            }
            let value = self.expression(&args[1])?;
            let source = Number::from_type(value.ty)
                .ok_or_else(|| invalid("numeric conversion source required"))?;
            if mode == Mode::Truncate
                && (!matches!(source, Number::Integer(_)) || !matches!(target, Number::Integer(_)))
            {
                return Err(invalid("truncate requires integer source and destination"));
            }
            return Ok(Expression {
                source_offset: None,
                ty: if mode.checked() {
                    self.types.optional(target.ty(), &args[0].token)?
                } else {
                    target.ty()
                },
                kind: ExpressionKind::Convert(mode, target, Box::new(value)),
            });
        }
        if matches!(name, "fma" | "is_nan" | "is_inf" | "signbit") {
            let arity = if name == "fma" { 3 } else { 1 };
            if args.len() != arity {
                return Err(invalid(&format!(
                    "expected {arity} arguments, found {}",
                    args.len()
                )));
            }
            let context = args
                .iter()
                .find_map(|arg| self.hint(arg))
                .or(expected.filter(|ty| matches!(ty, Type::Float(_))))
                .unwrap_or(Type::Float(crate::arithmetic::float::Format::F64));
            let Type::Float(_) = context else {
                return Err(invalid("floating operands required"));
            };
            let mut checked = Vec::new();
            for arg in args {
                let value = self.expression_with(arg, Some(context))?;
                self.require(value.ty, context, arg.span())?;
                checked.push(value);
            }
            return Ok(Expression {
                source_offset: None,
                ty: if name == "fma" { context } else { Type::Bool },
                kind: ExpressionKind::Numeric(name.into(), checked),
            });
        }
        let arity = if name == "is_ok" || name.ends_with("_neg") {
            1
        } else {
            2
        };
        let operation = name.split_once('_');
        if !matches!(name, "is_ok" | "value_or")
            && !operation.is_some_and(|(mode, op)| {
                matches!(mode, "checked" | "wrapping" | "saturating")
                    && matches!(
                        op,
                        "add" | "sub" | "mul" | "div" | "rem" | "neg" | "shl" | "shr"
                    )
            })
        {
            return Err(invalid("unknown numeric primitive"));
        }
        if args.len() != arity {
            return Err(invalid(&format!(
                "expected {arity} arguments, found {}",
                args.len()
            )));
        }
        if matches!(name, "is_ok" | "value_or") {
            let context = if name == "value_or" {
                self.hint(&args[1])
                    .or(expected)
                    .and_then(Number::from_type)
                    .map(|number| self.types.optional(number.ty(), &args[0].token))
                    .transpose()?
            } else {
                None
            };
            let value = self.expression_with(&args[0], context)?;
            let Some(number) = self
                .types
                .option_parts(value.ty)
                .and_then(Number::from_type)
            else {
                return Err(invalid("expected a checked numeric result"));
            };
            let mut checked = vec![value];
            let ty = if name == "is_ok" {
                Type::Bool
            } else {
                let fallback = self.expression_with(&args[1], Some(number.ty()))?;
                self.require(fallback.ty, number.ty(), args[1].span())?;
                checked.push(fallback);
                number.ty()
            };
            return Ok(Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Numeric(name.into(), checked),
            });
        }
        let shift = name.ends_with("_shl") || name.ends_with("_shr");
        let context = self
            .hint(&args[0])
            .or_else(|| {
                if shift {
                    None
                } else {
                    args.get(1).and_then(|arg| self.hint(arg))
                }
            })
            .or(expected.map(|ty| self.types.option_parts(ty).unwrap_or(ty)));
        let first = self.expression_with(&args[0], context)?;
        let Type::Integer(integer) = first.ty else {
            return Err(invalid("integer operands required"));
        };
        let mut checked = vec![first];
        if let Some(arg) = args.get(1) {
            let second = self.expression_with(
                arg,
                if shift {
                    None
                } else {
                    Some(Type::Integer(integer))
                },
            )?;
            if !matches!(second.ty, Type::Integer(_)) {
                return Err(invalid("integer operands required"));
            }
            if !shift {
                self.require(second.ty, Type::Integer(integer), arg.span())?;
            }
            checked.push(second);
        }
        Ok(Expression {
            source_offset: None,
            ty: if name.starts_with("checked_") {
                self.types
                    .optional(Type::Integer(integer), &args[0].token)?
            } else {
                Type::Integer(integer)
            },
            kind: ExpressionKind::Numeric(name.into(), checked),
        })
    }
}

fn literal_spelling(value: &syntax::Expression) -> Option<String> {
    match &value.kind {
        E::Literal if value.token.text.starts_with(|c: char| c.is_ascii_digit()) => {
            Some(value.token.text.clone())
        }
        E::Unary(inner) if value.token.text == "-" => {
            let spelling = literal_spelling(inner)?;
            Some(
                spelling
                    .strip_prefix('-')
                    .map_or_else(|| format!("-{spelling}"), str::to_owned),
            )
        }
        _ => None,
    }
}

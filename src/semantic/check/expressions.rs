use super::*;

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
            fields: declared, ..
        } = self.types.get(key)
        else {
            return Err(Diagnostic::new(
                token.offset,
                "record construction requires a record type",
            ));
        };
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

    pub(super) fn expression(&mut self, value: &syntax::Expression) -> Result<Expression> {
        self.expression_with(value, None)
    }

    pub(super) fn hint(&self, value: &syntax::Expression) -> Option<Type> {
        match &value.kind {
            E::Name => {
                if let Some((id, fields)) = self.static_name(&value.token.text) {
                    let mut ty = self.statics[id].ty;
                    for name in fields {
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
                .field(self.project, self.file, self.hint(base)?, token)
                .ok()
                .map(|(_, ty)| ty),
            E::Index(base, _) => self
                .array_element(self.hint(base)?, &value.token)
                .ok()
                .map(|(ty, _)| ty),
            E::Deref(inner) => {
                let Type::Aggregate(key) = self.hint(inner)? else {
                    return None;
                };
                if let crate::aggregate::Shape::Reference { inner: ty, .. } = self.types.get(key) {
                    Some(*ty)
                } else {
                    None
                }
            }
            E::Try(inner) => self
                .hint(inner)
                .and_then(|ty| self.types.result_parts(ty).map(|(ty, _)| ty)),
            E::Call(callee, args) => self
                .signatures
                .get(&callee.token.text)
                .map(|signature| signature.task.unwrap_or(signature.result))
                .or_else(|| {
                    let intrinsic = self.intrinsic_name(&callee.token.text);
                    if self.numeric_builtins && intrinsic.starts_with("num.") {
                        let name = &intrinsic[4..];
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
            E::Unary(inner) => self.hint(inner),
            _ => None,
        }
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

    pub(super) fn expression_with(
        &mut self,
        value: &syntax::Expression,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let depth = self.pending_values.len();
        let loan_depth = self.temporary_loans.len();
        let checked = self.expression_inner(value, expected)?;
        let checked = self.reference_value(checked)?;
        self.pending_values.truncate(depth);
        self.temporary_loans.truncate(loan_depth);
        if let Some(loan) = self.reference_origin(&checked) {
            self.temporary_loans.push(loan);
        }
        if self.types.contains_result(checked.ty) || self.types.owns_resources(checked.ty) {
            self.pending_values.push((checked.ty, value.token.offset));
        }
        Ok(checked)
    }

    fn expression_inner(
        &mut self,
        value: &syntax::Expression,
        expected: Option<Type>,
    ) -> Result<Expression> {
        if matches!(value.kind, E::Binary(_, _)) && matches!(value.token.text.as_str(), "&&" | "||")
        {
            return self.logical_chain(value);
        }
        self.complete_expression(value);
        let offset = value.token.offset;
        if let E::Call(callee, _) = &value.kind {
            self.reject_bare_intrinsic(&callee.token)?;
        } else if matches!(value.kind, E::Name) {
            self.reject_bare_intrinsic(&value.token)?;
        }
        if let E::Call(callee, arguments) = &value.kind
            && let Some(expr) = self.intrinsic_call(callee, arguments, &value.token, expected)?
        {
            return Ok(expr);
        }
        if let Some(call) = self.dynamic_call(value)? {
            return Ok(call);
        }
        if let Some(call) = self.method_call(value)? {
            return self.expression_inner(&call, expected);
        }
        if let Some(call) = self.cpp_method_call(value)? {
            return self.expression_inner(&call, expected);
        }
        if let Some(call) = self.operator_call(value)? {
            return self.expression_inner(&call, expected);
        }
        if matches!(value.kind, E::Name)
            && self
                .lookup(&Token {
                    text: value.token.text.split('.').next().unwrap().into(),
                    ..value.token.clone()
                })
                .is_none()
            && let Some((ty, tag, variant)) =
                self.types
                    .variant(self.project, self.file, &value.token, expected)?
        {
            if variant.payload.is_some() {
                return Err(Diagnostic::new(
                    offset,
                    "variant requires payload construction",
                ));
            }
            return Ok(Expression {
                ty,
                kind: ExpressionKind::Variant(tag, None),
            });
        }
        if Self::is_place(value) {
            return self.read_place(value, true);
        }
        let (ty, kind) = match &value.kind {
            E::Specialize(..) => {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "generic specialization requires a direct function call",
                ));
            }
            E::Move(inner) => return self.move_value(inner),
            E::Try(inner) => {
                if self.in_deferred {
                    return Err(Diagnostic::new(
                        offset,
                        "deferred code must handle errors locally; try cannot propagate",
                    ));
                }
                let (_, expected_error) =
                    self.types.result_parts(self.result).ok_or_else(|| {
                        Diagnostic::new(offset, "try requires a function returning Result")
                    })?;
                let inner_expected = expected
                    .map(|ty| self.types.result(ty, expected_error, &value.token))
                    .transpose()?;
                let inner = self.expression_with(inner, inner_expected)?;
                let (ty, error) = self
                    .types
                    .result_parts(inner.ty)
                    .ok_or_else(|| Diagnostic::new(offset, "try requires a Result value"))?;
                self.require(error, expected_error, value.span())?;
                // The tried Result is handled by this branch. Earlier operands
                // remain live until their enclosing call/construction executes.
                self.pending_values.pop();
                if let Some((ty, offset)) = self.pending_values.first() {
                    return Err(Diagnostic::new(
                        *offset,
                        if self.types.owns_resources(*ty) {
                            "resource temporary would be lost on propagation; finish its transfer before evaluating a later try"
                        } else {
                            "unhandled Result temporary on propagation; bind and handle it before evaluating a later try"
                        },
                    ));
                }
                let state = self.flow.clone();
                let borrowed = self.borrowed.clone();
                // Propagation abandons reference temporaries from the current
                // expression; the successful payload does not exist on Err.
                let temporary_loans = std::mem::take(&mut self.temporary_loans);
                let protected_loans = std::mem::take(&mut self.protected_loans);
                let cleanup = self.exit_cleanup(0, true)?;
                self.temporary_loans = temporary_loans;
                self.protected_loans = protected_loans;
                self.check_exit_obligations(0)?;
                self.flow = state;
                self.borrowed = borrowed;
                (
                    ty,
                    ExpressionKind::Try(
                        Box::new(inner),
                        self.result,
                        cleanup,
                        self.test_entry.then(|| {
                            let label =
                                self.project.sources[self.file].label(offset, "test failure");
                            format!("{}:{}:{}", label.path, label.line, label.column)
                        }),
                    ),
                )
            }
            E::Await(inner) => {
                return self.await_task(inner, &value.token);
            }

            E::Record(name, fields) => {
                if matches!(name.kind, crate::syntax::TypeKind::Name)
                    && let Some((ty, tag, variant)) =
                        self.types
                            .variant(self.project, self.file, &name.token, expected)?
                {
                    let payload = variant.payload.ok_or_else(|| {
                        Diagnostic::new(offset, "unit variant has no named payload")
                    })?;
                    let payload = self.record_value(payload, fields, &value.token)?;
                    return Ok(Expression {
                        ty,
                        kind: ExpressionKind::Variant(tag, Some(Box::new(payload))),
                    });
                }
                let ty = self.types.resolve(self.project, self.file, name)?;
                return self.record_value(ty, fields, &value.token);
            }
            E::Tuple(values) | E::Array(values) => {
                let tuple = matches!(value.kind, E::Tuple(_));
                let mut checked = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    let context = expected
                        .and_then(|ty| {
                            let Type::Aggregate(key) = ty else {
                                return None;
                            };
                            match self.types.get(key) {
                                crate::aggregate::Shape::Tuple(elements) if tuple => {
                                    elements.get(index).copied()
                                }
                                crate::aggregate::Shape::Array { element, .. } if !tuple => {
                                    Some(*element)
                                }
                                _ => None,
                            }
                        })
                        .or_else(|| {
                            if tuple {
                                None
                            } else {
                                checked.first().map(|(_, v): &(usize, Expression)| v.ty)
                            }
                        });
                    let item = self.expression_with(value, context)?;
                    if let Some(context) = context {
                        self.require(item.ty, context, value.span())?;
                    }
                    checked.push((index, item));
                }
                let ty = if tuple {
                    self.types
                        .tuple(checked.iter().map(|(_, v)| v.ty).collect(), &value.token)?
                } else {
                    let element = checked
                        .first()
                        .map(|(_, v)| v.ty)
                        .or_else(|| {
                            expected.and_then(|ty| {
                                self.array_element(ty, &value.token).ok().map(|(ty, _)| ty)
                            })
                        })
                        .ok_or_else(|| {
                            Diagnostic::new(
                                offset,
                                "empty array requires a contextual element type",
                            )
                        })?;
                    self.types.array(element, checked.len(), &value.token)?
                };
                (ty, ExpressionKind::Aggregate(checked))
            }
            E::Repeat(inner, count) => {
                let length = self.constant_length(count)?;
                let context = expected
                    .and_then(|ty| self.array_element(ty, &value.token).ok().map(|(ty, _)| ty));
                let inner = self.expression_with(inner, context)?;
                if length == 0 && self.types.contains_result(inner.ty) {
                    return Err(Diagnostic::new(
                        offset,
                        "zero-length repetition would discard an unhandled Result",
                    ));
                }
                let ty = self.types.array(inner.ty, length, &value.token)?;
                if self.types.noncopy(inner.ty) && length != 1 {
                    return Err(Diagnostic::new(
                        offset,
                        "resource repetition requires exactly one element; owners cannot be copied or discarded",
                    ));
                }
                (ty, ExpressionKind::Repeat(Box::new(inner), length))
            }
            E::Field(base, token) => {
                let base = self.expression(base)?;
                let (index, ty) = self.types.field(self.project, self.file, base.ty, token)?;
                if self.types.is_resource(base.ty)
                    || (0..self.types.children(base.ty).0).any(|i| {
                        i != index && self.types.owns_resources(self.types.child(base.ty, i))
                    })
                {
                    return Err(Diagnostic::new(
                        offset,
                        "field selection would discard a resource owner; bind the aggregate first",
                    ));
                }
                if (0..self.types.children(base.ty).0)
                    .any(|i| i != index && self.types.contains_result(self.types.child(base.ty, i)))
                {
                    return Err(Diagnostic::new(
                        offset,
                        "field selection would discard an unhandled Result; bind the aggregate first",
                    ));
                }
                (ty, ExpressionKind::Field(Box::new(base), index))
            }
            E::Index(base, index) => {
                let base = self.expression(base)?;
                let (ty, length) = self.array_element(base.ty, &value.token)?;
                if length > 1 && self.types.owns_resources(ty) {
                    return Err(Diagnostic::new(
                        offset,
                        "index selection would discard resource owners; bind the array first",
                    ));
                }
                if length > 1 && self.types.contains_result(ty) {
                    return Err(Diagnostic::new(
                        offset,
                        "index selection would discard an unhandled Result; bind the array first",
                    ));
                }
                let index = self.index(index, length)?;
                (
                    ty,
                    ExpressionKind::Index(Box::new(base), Box::new(index), length),
                )
            }
            E::Borrow { inner, mutable } => {
                return self.borrow_place(inner, *mutable, &value.token);
            }
            E::Deref(_) => unreachable!(),
            E::Literal => match value.token.text.as_str() {
                "true" | "false" => (Type::Bool, ExpressionKind::Bool(value.token.text == "true")),
                text if text.starts_with("b'") => (
                    Type::Integer(Integer {
                        signed: false,
                        bits: 8,
                        index: false,
                    }),
                    ExpressionKind::Integer(
                        syntax::decode_byte_character(&value.token)?.to_string(),
                    ),
                ),
                text if text.starts_with('"') || text.starts_with("b\"") => {
                    let bytes = syntax::decode_string(&value.token)?;
                    (
                        self.types.memory(if text.starts_with("b\"") {
                            crate::memory::Kind::Slice
                        } else {
                            crate::memory::Kind::Text
                        }),
                        ExpressionKind::String(bytes),
                    )
                }
                text => {
                    if matches!(expected, Some(Type::Float(_)))
                        || crate::arithmetic::float::is_literal(text)
                    {
                        let bits = match expected {
                            Some(Type::Float(bits)) => bits,
                            _ => crate::arithmetic::float::Format::F64,
                        };
                        let encoded =
                            crate::arithmetic::float::literal(text, bits).map_err(|message| {
                                Diagnostic::new(offset, message).end(value.token.end)
                            })?;
                        return Ok(Expression {
                            ty: Type::Float(bits),
                            kind: ExpressionKind::Float(encoded),
                        });
                    }
                    let ty = expected
                        .filter(|ty| matches!(ty, Type::Integer(_)))
                        .unwrap_or(Type::I32);
                    let Type::Integer(int) = ty else {
                        unreachable!()
                    };
                    (
                        ty,
                        ExpressionKind::Integer(
                            integer(text, offset, int)
                                .map_err(|error| error.end(value.token.end))?,
                        ),
                    )
                }
            },
            E::Void => (Type::Void, ExpressionKind::Void),
            E::Name => unreachable!("places checked before values"),
            E::Not(inner) => (
                Type::Bool,
                ExpressionKind::Not(Box::new(self.condition(inner)?)),
            ),
            E::Unary(inner) => {
                let inner = self.expression_with(inner, expected)?;
                if !(matches!(inner.ty, Type::Integer(_))
                    || matches!(inner.ty, Type::Float(_)) && value.token.text == "-")
                {
                    return Err(Diagnostic::new(offset, "integer operand required"));
                }
                (
                    inner.ty,
                    ExpressionKind::Unary(value.token.text.clone(), Box::new(inner)),
                )
            }
            E::Binary(left, right) => {
                let left_span = left.span();
                let right_span = right.span();
                let op = &value.token.text;
                let comparison = matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=");
                let shift = matches!(op.as_str(), "<<" | ">>");
                let context = self
                    .hint(left)
                    .or_else(|| if shift { None } else { self.hint(right) })
                    .or(if comparison { None } else { expected });
                let left = self.expression_with(left, context)?;
                let before_right = self.flow.clone();
                let right =
                    self.expression_with(right, if shift { None } else { Some(left.ty) })?;
                if matches!(op.as_str(), "&&" | "||") {
                    self.flow = before_right.merge(&self.flow);
                }
                match op.as_str() {
                    "&&" | "||" => {
                        self.require(left.ty, Type::Bool, left_span)?;
                        self.require(right.ty, Type::Bool, right_span)?;
                    }
                    "==" | "!="
                        if matches!(left.ty, Type::Bool | Type::Integer(_) | Type::Float(_)) =>
                    {
                        self.require(right.ty, left.ty, right_span).map_err(|e| {
                            e.local(
                                left_span.start,
                                "left operand establishes the comparison type",
                            )
                        })?
                    }
                    "<" | "<=" | ">" | ">=" => {
                        if !matches!(left.ty, Type::Integer(_) | Type::Float(_)) {
                            return Err(Diagnostic::new(offset, "integer operands required"));
                        }
                        self.require(right.ty, left.ty, right_span)?;
                    }
                    "==" | "!=" => {
                        return Err(Diagnostic::new(
                            offset,
                            "cannot compare void or checked-result values",
                        ));
                    }
                    _ => {
                        if matches!(left.ty, Type::Float(_))
                            && matches!(op.as_str(), "+" | "-" | "*" | "/")
                        {
                            self.require(right.ty, left.ty, right_span)?;
                        } else {
                            if !matches!(left.ty, Type::Integer(_))
                                || !matches!(right.ty, Type::Integer(_))
                            {
                                return Err(Diagnostic::new(offset, "integer operands required"));
                            }
                            if !shift {
                                self.require(right.ty, left.ty, right_span)?;
                            }
                        }
                    }
                }
                (
                    if comparison || matches!(op.as_str(), "&&" | "||") {
                        Type::Bool
                    } else {
                        left.ty
                    },
                    ExpressionKind::Binary(op.clone(), Box::new(left), Box::new(right)),
                )
            }
            E::Call(callee, arguments) => {
                return self.function_call(callee, arguments, offset, expected);
            }
            E::Assign(target, value) => {
                if matches!(target.kind, E::Name)
                    && target.token.text == "_"
                    && self.lookup(&target.token).is_none()
                {
                    let value = self.expression(value)?;
                    if self.types.owns_resources(value.ty) {
                        return Err(Diagnostic::new(
                            offset,
                            "cannot discard a resource owner; release, transfer, or explicitly leak it",
                        ));
                    }
                    return Ok(Expression {
                        ty: Type::Void,
                        kind: ExpressionKind::Discard(Box::new(value)),
                    });
                }
                let target_place = self.place(target)?;
                if target_place.borrowed.is_some() {
                    return self.assign_borrowed(target_place, value, &target.token);
                }
                let origins = self.place_origins(&target_place);
                let through_binding = None;
                self.check_access(&origins, None, borrow::Access::Write, offset)?;
                self.record_loop_access(&origins, borrow::Access::Write, through_binding, offset);
                let target_reads = self.target_reads(&target_place);
                let Place {
                    expression: place,
                    binding,
                    path,
                    dynamic,
                    ..
                } = target_place;
                if !binding.mutable
                    && (self.static_index(binding.id).is_some()
                        || dynamic
                        || self.flow.overlaps(binding.id, &path)
                        || self
                            .loops
                            .last()
                            .is_some_and(|frame| binding.id < frame.locals))
                {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot assign to a const binding or parameter",
                    ).code("E0302").local(binding.offset, "immutable binding declared here").note("If this value is intended to change, declare a mutable local with var; parameters cannot be reassigned."));
                }
                if !path.is_empty() || dynamic {
                    self.check_moved(binding, &path, offset)?;
                }
                let protected_depth = self.protected_loans.len();
                if !path.is_empty() || dynamic {
                    let protected_loan = self.new_loan(origins.clone(), false, Default::default());
                    self.protected_loans.push(protected_loan);
                }
                self.protect_target_reads(&target_reads);
                let checked = self.expression_with(value, Some(place.ty));
                self.protected_loans.truncate(protected_depth);
                let checked = checked?;
                self.require(checked.ty, place.ty, value.span())
                    .map_err(|e| e.local(binding.type_offset, "binding type established here"))?;
                self.verify_target_reads(&target_reads, offset)?;
                if !path.is_empty() || dynamic {
                    self.check_moved(binding, &path, offset)?;
                }
                self.check_access(&origins, None, borrow::Access::Write, offset)?;
                self.record_loop_access(&origins, borrow::Access::Write, through_binding, offset);
                if self.types.carries_borrow(checked.ty) {
                    if dynamic {
                        return Err(Diagnostic::new(
                            offset,
                            "assigning borrowed values through dynamic indexing is not supported",
                        ));
                    }
                    let loan = self
                        .reference_origin(&checked)
                        .expect("reassigned borrow origin");
                    if path.is_empty()
                        && let Some(declared) = self.binding_lifetimes.get(&binding.id).cloned()
                    {
                        self.check_local_lifetime(&declared, &checked)?;
                    }
                    let combined = if path.is_empty() {
                        loan
                    } else if let Some(existing) = self.borrowed.get(&binding.id).cloned() {
                        self.combine_loans(
                            vec![existing, loan],
                            self.types.exclusive_reference(binding.ty),
                        )
                    } else {
                        loan
                    };
                    self.borrowed.insert(binding.id, combined);
                    self.active_bindings.insert(binding.id);
                }
                if self
                    .flow
                    .has_result(binding.id, &path, binding.ty, self.types)
                {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot overwrite an unhandled Result",
                    )
                    .local(binding.offset, "Result binding declared here"));
                }
                if self
                    .flow
                    .has_owner(binding.id, &path, binding.ty, self.types)
                {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot overwrite an unreleased resource owner",
                    )
                    .local(binding.offset, "owner declared here"));
                }
                if dynamic && self.types.owns_resources(place.ty) {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "resource assignment requires a statically known field or index",
                    ));
                }
                if !dynamic {
                    self.flow
                        .initialize(binding.id, &path, binding.ty, self.types);
                } else if self.types.contains_result(place.ty) {
                    self.flow
                        .store_result(binding.id, &path, binding.ty, self.types);
                }
                (
                    Type::Void,
                    ExpressionKind::Assign(Box::new(place), Box::new(checked)),
                )
            }
        };
        Ok(Expression { ty, kind })
    }

    fn logical_chain(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let operator = value.token.text.as_str();
        let mut tail = value;
        let mut right_operands = Vec::new();
        while let E::Binary(left, right) = &tail.kind {
            if tail.token.text != operator {
                break;
            }
            right_operands.push(right.as_ref());
            tail = left;
        }
        let mut checked = self.condition(tail)?;
        for right in right_operands.into_iter().rev() {
            let before_right = self.flow.clone();
            let next = self.condition(right)?;
            self.flow = before_right.merge(&self.flow);
            checked = Expression {
                ty: Type::Bool,
                kind: ExpressionKind::Binary(operator.into(), Box::new(checked), Box::new(next)),
            };
        }
        Ok(checked)
    }
}

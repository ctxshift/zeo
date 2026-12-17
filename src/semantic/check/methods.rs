use super::{
    Arm, Checker, Diagnostic, DispatchBinding, E, Expression, ExpressionKind, Integer, Result,
    Statement, Token, Type, declarations::Signature, syntax,
};

enum MethodReceiver {
    Value(syntax::Expression),
    UnitVariant(syntax::Expression),
}

impl Checker<'_> {
    pub(super) fn map_err_receiver(
        &self,
        callee: &syntax::Expression,
    ) -> Option<syntax::Expression> {
        let is_map_err = match &callee.kind {
            E::Name => callee.token.text.ends_with(".map_err"),
            E::Field(_, name) => name.text == "map_err",
            _ => false,
        };
        if is_map_err {
            self.member(callee).map(|(receiver, _)| receiver)
        } else {
            None
        }
    }

    pub(super) fn map_err_mapper(&self, mapper: &syntax::Expression) -> Option<&Signature> {
        if !matches!(mapper.kind, E::Name)
            || self
                .lookup(&Token {
                    text: mapper.token.text.split('.').next()?.into(),
                    ..mapper.token.clone()
                })
                .is_some()
        {
            return None;
        }
        self.signatures.get(&mapper.token.text)
    }

    pub(super) fn map_err_call(
        &mut self,
        value: &syntax::Expression,
    ) -> Result<Option<Expression>> {
        let E::Call(callee, arguments) = &value.kind else {
            return Ok(None);
        };
        let Some(receiver) = self.map_err_receiver(callee) else {
            return Ok(None);
        };
        if self
            .receiver_type(&receiver)
            .is_some_and(|ty| self.types.result_parts(ty).is_none())
        {
            return Ok(None);
        }
        let receiver = self.expression(&receiver)?;
        let Some((success, error)) = self.types.result_parts(receiver.ty) else {
            return Err(Diagnostic::new(
                callee.token.offset,
                "no visible method 'map_err' for this receiver",
            ));
        };
        self.pending_values.pop();
        let [mapper] = arguments.as_slice() else {
            return Err(Diagnostic::new(
                callee.token.offset,
                "Result.map_err expects one mapper",
            ));
        };
        let signature = self.map_err_mapper(mapper).ok_or_else(|| {
            Diagnostic::new(
                mapper.token.offset,
                "Result.map_err requires a visible function name",
            )
        })?;
        if signature.task.is_some() {
            return Err(Diagnostic::new(
                mapper.token.offset,
                "Result.map_err requires a synchronous mapper",
            ));
        }
        if (signature.unsafe_call || signature.boundary == Some(syntax::Boundary::Import))
            && self.unsafe_depth == 0
        {
            return Err(Diagnostic::new(
                mapper.token.offset,
                "unsafe Result.map_err mapper requires an unsafe block",
            ));
        }
        let parameters = if error == Type::Void {
            &[][..]
        } else {
            std::slice::from_ref(&error)
        };
        if signature.parameters != parameters {
            return Err(Diagnostic::new(
                mapper.token.offset,
                format!(
                    "Result.map_err mapper must take {}",
                    if error == Type::Void {
                        "no arguments".into()
                    } else {
                        format!("one argument of type {}", self.types.name(error))
                    }
                ),
            ));
        }
        if signature
            .lifetimes
            .return_sources
            .iter()
            .any(|&source| source != 0 || !self.types.carries_borrow(error))
        {
            return Err(Diagnostic::new(
                mapper.token.offset,
                "Result.map_err mapper return borrow must come from the error payload",
            ));
        }
        self.record_function_reference(&mapper.token, signature);
        let (id, mapped_error) = (signature.id, signature.result);
        let mapped_error_borrows_input = !signature.lifetimes.return_sources.is_empty();
        let ty = self.types.result(success, mapped_error, &value.token)?;
        let variants = self.types.variants(ty, &value.token)?;
        let payload_types = [variants[0].payload, variants[1].payload];
        let mut arms = Vec::new();
        for (tag, payload) in [(0, success), (1, error)] {
            let mut bindings = Vec::new();
            let mut payload = (payload != Type::Void).then(|| {
                let id = self.next_local;
                self.next_local += 1;
                bindings.push((id, 0, payload));
                Expression {
                    source_offset: None,
                    ty: payload,
                    kind: ExpressionKind::Local(id),
                }
            });
            let mut body = Vec::new();
            if tag == 1 {
                let mapped = Expression {
                    source_offset: None,
                    ty: mapped_error,
                    kind: ExpressionKind::Call(id, payload.take().into_iter().collect()),
                };
                if mapped_error == Type::Void {
                    body.push(Statement::Expression(mapped));
                } else {
                    payload = Some(mapped);
                }
            }
            arms.push(Arm {
                tag: Some(tag),
                literal: None,
                bindings,
                guard: None,
                body,
                tail: Some(Box::new(Expression {
                    source_offset: None,
                    ty,
                    kind: ExpressionKind::Variant(
                        tag,
                        payload_types[tag].map(|ty| {
                            Box::new(Expression {
                                source_offset: None,
                                ty,
                                kind: ExpressionKind::Aggregate(vec![(
                                    0,
                                    payload.expect("variant payload"),
                                )]),
                            })
                        }),
                    ),
                })),
                cleanup: Vec::new(),
            });
        }
        let loan = if self.types.carries_borrow(ty) {
            let source = if self.types.carries_borrow(receiver.ty) {
                Some(self.reference_origin(&receiver).ok_or_else(|| {
                    Diagnostic::new(
                        value.token.offset,
                        "mapped Result input has no borrow origin",
                    )
                })?)
            } else {
                None
            };
            let ok = self
                .types
                .carries_borrow(success)
                .then(|| self.variant_field_loan(&receiver, 0, 0, success))
                .flatten();
            let err = if self.types.carries_borrow(mapped_error)
                && mapped_error_borrows_input
                && let Some(mut err) = self.variant_field_loan(&receiver, 1, 0, error)
            {
                err.ancestors.insert(err.id);
                let origins = err.origins.iter().cloned().map(|mut origin| {
                    origin.opaque = true;
                    origin
                });
                let exclusive = self.types.exclusive_reference(mapped_error)
                    || self.types.owns_borrowed_resource(mapped_error);
                let mapped = self.loan_for_returned_origins(
                    origins.collect(),
                    exclusive,
                    err.ancestors.clone(),
                );
                self.record_derived_loans(mapped.id, vec![err]);
                Some(mapped)
            } else {
                None
            };
            let loans = ok.iter().chain(err.iter()).cloned().collect();
            let mut retained = self.combine_loans(loans, false);
            if let Some(source) = source {
                retained.ancestors.insert(source.id);
            }
            self.variant_loans
                .insert(retained.id, vec![vec![ok], vec![err]]);
            self.derived_loans.remove(&retained.id);
            Some(retained)
        } else {
            None
        };
        let mapped = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Match {
                value: Box::new(receiver),
                arms,
                diverges: false,
            },
        };
        Ok(Some(if let Some(loan) = loan {
            self.attach_loan(mapped, loan)
        } else {
            mapped
        }))
    }

    fn associated_method(&mut self, callee: &syntax::Expression) -> Option<syntax::Method> {
        if !matches!(callee.kind, E::Name)
            || self.member(callee).is_some()
            || self.signatures.contains_key(&callee.token.text)
            || self.forbidden.contains_key(&callee.token.text)
            || self
                .types
                .variant(self.project, self.file, &callee.token, None)
                .ok()
                .flatten()
                .is_some()
        {
            return None;
        }
        let (type_path, method_name) = callee.token.text.rsplit_once('.')?;
        let ty = self
            .types
            .resolve(
                self.project,
                self.file,
                &syntax::TypeExpr {
                    token: Token {
                        text: type_path.into(),
                        ..callee.token.clone()
                    },
                    kind: syntax::TypeKind::Name,
                },
            )
            .ok()?;
        let matches: Vec<_> = self
            .methods
            .iter()
            .filter(|method| {
                method.interface.is_none() && method.receiver == ty && method.name == method_name
            })
            .cloned()
            .collect();
        (matches.len() == 1).then(|| matches.into_iter().next().unwrap())
    }

    fn receiver_raw_type(&mut self, expression: &syntax::Expression) -> Option<Type> {
        match &expression.kind {
            E::Borrow { mutable, inner } => {
                let inner = self.receiver_raw_type(inner)?;
                self.types
                    .reference(inner, *mutable, &expression.token)
                    .ok()
            }
            E::Move(inner) => self.receiver_raw_type(inner),
            E::Record(name, _) | E::TupleRecord(name, _) => {
                self.types.resolve(self.project, self.file, name).ok()
            }
            E::Deref(inner) => {
                let inner_ty = self.receiver_raw_type(inner)?;
                self.types
                    .raw_ptr_element(inner_ty)
                    .or_else(|| self.types.reference_parts(inner_ty).map(|(ty, _)| ty))
            }
            E::Field(base, token) => {
                let raw_base = self.receiver_raw_type(base)?;
                let base_ty = self.deref_type(raw_base);
                self.types
                    .field(self.project, self.file, base_ty, token)
                    .ok()
                    .map(|(_, ty)| ty)
            }
            E::Index(base, _) => {
                let raw_base = self.receiver_raw_type(base)?;
                if let Some(element) = self.types.raw_ptr_element(raw_base) {
                    return Some(element);
                }
                let base_ty = self.deref_type(raw_base);
                if let Some((element, _)) = self.types.slice_parts(base_ty) {
                    return Some(element);
                }
                self.array_element(base_ty, &expression.token)
                    .ok()
                    .map(|(ty, _)| ty)
            }
            E::Call(callee, args) => {
                if let Some((method, _)) = self.resolve_method(callee).ok()? {
                    Some(self.signatures.get(&method.target.1)?.result)
                } else {
                    if matches!(callee.kind, E::Name) {
                        let intrinsic = self.intrinsic_name(&callee.token.text);
                        if matches!(intrinsic.as_ref(), "storage.get" | "storage.get_mut")
                            && crate::aggregate::Types::builtin_generic(
                                self.project,
                                self.file,
                                "storage",
                            )
                            && !self.intrinsic_shadowed("storage", &callee.token)
                        {
                            let vec_arg = args.first()?;
                            let raw_vec = self.receiver_raw_type(vec_arg)?;
                            let vec_ty = self.deref_type(raw_vec);
                            if let Some((crate::memory::objects::Kind::Vector, element)) =
                                self.types.object_parts(vec_ty)
                            {
                                return self
                                    .types
                                    .reference(
                                        element,
                                        intrinsic.as_ref() == "storage.get_mut",
                                        &expression.token,
                                    )
                                    .ok();
                            }
                        }
                    }
                    if matches!(callee.kind, E::Name)
                        && !self.signatures.contains_key(&callee.token.text)
                        && !self.forbidden.contains_key(&callee.token.text)
                        && self
                            .lookup(&Token {
                                text: callee.token.text.split('.').next().unwrap().into(),
                                ..callee.token.clone()
                            })
                            .is_none()
                        && let Ok(ty @ Type::Aggregate(key)) =
                            self.types.named(self.project, self.file, &callee.token)
                        && matches!(
                            self.types.get(key),
                            crate::aggregate::Shape::Record { tuple: true, .. }
                        )
                    {
                        return Some(ty);
                    }
                    self.hint(expression)
                }
            }
            _ => self.hint(expression),
        }
    }

    fn is_borrowable_place(&mut self, expression: &syntax::Expression) -> bool {
        if Self::is_place(expression) {
            return true;
        }
        match &expression.kind {
            E::Field(base, _) | E::Index(base, _) => {
                self.is_borrowable_place(base)
                    || self
                        .receiver_raw_type(base)
                        .is_some_and(|ty| self.types.reference_parts(ty).is_some())
            }
            _ => false,
        }
    }

    fn receiver_type(&mut self, expression: &syntax::Expression) -> Option<Type> {
        let ty = match &expression.kind {
            E::Borrow { inner, .. } | E::Move(inner) => return self.receiver_type(inner),
            _ => self.receiver_raw_type(expression)?,
        };
        Some(self.deref_type(ty))
    }

    fn method_candidates(
        &self,
        receiver: Type,
        matches: impl Fn(&syntax::Method) -> bool,
    ) -> Vec<syntax::Method> {
        let mut candidates: Vec<_> = self
            .methods
            .iter()
            .filter(|method| method.has_receiver && method.receiver == receiver && matches(method))
            .cloned()
            .collect();
        if candidates.iter().any(|method| method.interface.is_none()) {
            candidates.retain(|method| method.interface.is_none());
        }
        candidates.sort_by(|a, b| a.target.cmp(&b.target));
        candidates.dedup_by(|a, b| a.target == b.target);
        candidates
    }

    fn is_packed_place(&self, expr: &syntax::Expression) -> bool {
        match &expr.kind {
            E::Field(base, _) => {
                self.hint(base)
                    .map(|t| self.deref_type(t))
                    .is_some_and(|t| self.types.representation(t).is_some_and(|r| r.packed))
                    || self.is_packed_place(base)
            }
            E::Index(base, _) => self.is_packed_place(base),
            E::Name => {
                let mut parts = expr.token.text.split('.');
                let Some(root) = parts.next() else {
                    return false;
                };
                let rest: Vec<_> = parts.collect();
                if rest.is_empty() {
                    return false;
                }
                let Some(binding) = self.lookup(&Token {
                    text: root.into(),
                    ..expr.token.clone()
                }) else {
                    return false;
                };
                let mut ty = self.deref_type(binding.ty);
                for field_name in rest {
                    if self.types.representation(ty).is_some_and(|r| r.packed) {
                        return true;
                    }
                    let Ok((_, fty)) = self.types.field(
                        self.project,
                        self.file,
                        ty,
                        &Token {
                            text: field_name.into(),
                            ..expr.token.clone()
                        },
                    ) else {
                        break;
                    };
                    ty = self.deref_type(fty);
                }
                false
            }
            _ => false,
        }
    }

    pub(super) fn is_real_place(&mut self, expr: &syntax::Expression) -> bool {
        match &expr.kind {
            E::Name => {
                if self.static_name(&expr.token.text).is_some() {
                    return true;
                }
                let root = Token {
                    text: expr.token.text.split('.').next().unwrap().into(),
                    ..expr.token.clone()
                };
                self.lookup(&root).is_some()
            }
            E::Deref(_) => true,
            E::Field(base, _) | E::Index(base, _) => {
                self.is_real_place(base)
                    || self
                        .receiver_raw_type(base)
                        .is_some_and(|t| self.types.reference_parts(t).is_some())
            }
            _ => false,
        }
    }

    pub(super) fn compare_operand_type(&mut self, expr: &syntax::Expression) -> Option<Type> {
        match &expr.kind {
            E::Move(inner) => self.compare_operand_type(inner),
            E::Literal => match expr.token.text.as_str() {
                "true" | "false" => Some(Type::Bool),
                text if text.starts_with("b\"") => {
                    Some(self.types.memory(crate::memory::Kind::Slice))
                }
                text if text.starts_with('"') => Some(self.types.memory(crate::memory::Kind::Text)),
                text if text.starts_with("b'") => Some(Type::Integer(Integer {
                    signed: false,
                    bits: 8,
                    index: false,
                })),
                _ => None,
            },
            E::If {
                comptime,
                condition,
                yes,
                no,
            } => {
                if *comptime && let Ok(Some(taken)) = self.try_eval_comptime_bool(condition) {
                    let branch = if taken { yes } else { no };
                    return branch
                        .tail
                        .as_deref()
                        .and_then(|tail| self.compare_operand_type(tail));
                }
                yes.tail
                    .as_deref()
                    .and_then(|tail| self.compare_operand_type(tail))
                    .or_else(|| {
                        no.tail
                            .as_deref()
                            .and_then(|tail| self.compare_operand_type(tail))
                    })
            }
            E::Match { arms, .. } => arms.iter().find_map(|arm| {
                arm.tail
                    .as_deref()
                    .and_then(|tail| self.compare_operand_type(tail))
            }),
            E::Record(name, _) => self
                .types
                .resolve(self.project, self.file, name)
                .ok()
                .or_else(|| {
                    self.types
                        .variant(self.project, self.file, &name.token, None)
                        .ok()
                        .flatten()
                        .map(|(ty, _, _)| ty)
                }),
            E::Name => {
                let root = Token {
                    text: expr.token.text.split('.').next().unwrap().into(),
                    ..expr.token.clone()
                };
                if self.lookup(&root).is_some() || self.static_name(&expr.token.text).is_some() {
                    self.receiver_raw_type(expr)
                } else if let Ok(Some(constant)) =
                    crate::constants::lookup(self.project, self.file, &expr.token)
                {
                    match constant.ty {
                        crate::constants::Kind::Scalar(ty) => Some(ty),
                        crate::constants::Kind::Text => {
                            Some(self.types.memory(crate::memory::Kind::Text))
                        }
                        crate::constants::Kind::Pointer => {
                            let crate::constants::Data::PointerSentinel(ty, _) = constant.data
                            else {
                                unreachable!()
                            };
                            self.types.resolve(self.project, constant.file, &ty).ok()
                        }
                    }
                } else {
                    self.types
                        .variant(self.project, self.file, &expr.token, None)
                        .ok()
                        .flatten()
                        .map(|(ty, _, _)| ty)
                }
            }
            E::Call(callee, _) if matches!(callee.kind, E::Name) => {
                self.receiver_raw_type(expr).or_else(|| {
                    self.types
                        .variant(self.project, self.file, &callee.token, None)
                        .ok()
                        .flatten()
                        .map(|(ty, _, _)| ty)
                })
            }
            _ => self.receiver_raw_type(expr),
        }
    }

    pub(super) fn compare_reference_mode(
        &mut self,
        left: &syntax::Expression,
        right: &syntax::Expression,
    ) -> (Option<Type>, bool) {
        let left_raw = self.compare_operand_type(left);
        let right_raw = self.compare_operand_type(right);
        match (left_raw, right_raw) {
            (Some(l), Some(r)) => {
                let l_ref = self.types.reference_parts(l).map(|(inner, _)| inner);
                let r_ref = self.types.reference_parts(r).map(|(inner, _)| inner);
                match (l_ref, r_ref) {
                    (Some(li), Some(_)) => (Some(li), true),
                    (None, None) => (Some(l), false),
                    _ => (None, false),
                }
            }
            (Some(t), None) | (None, Some(t)) => {
                if let Some((inner, _)) = self.types.reference_parts(t) {
                    (Some(inner), true)
                } else {
                    (Some(t), false)
                }
            }
            (None, None) => (None, false),
        }
    }

    pub(super) fn adapt_compare_operand(
        &mut self,
        arg: &syntax::Expression,
        expected_ty: Type,
        ref_operands: bool,
        token: &Token,
    ) -> Result<Expression> {
        let ref_ty = self.types.reference(expected_ty, false, token)?;
        if ref_operands {
            let deref = syntax::Expression {
                token: arg.token.clone(),
                kind: E::Deref(Box::new(arg.clone())),
            };
            let borrowed = self.borrow_place(&deref, false, token)?;
            self.require(borrowed.ty, ref_ty, arg.span())?;
            return Ok(borrowed);
        }
        if self.is_real_place(arg) && !self.is_packed_place(arg) {
            let borrowed = self.borrow_place(arg, false, token)?;
            self.require(borrowed.ty, ref_ty, arg.span())?;
            return Ok(borrowed);
        }
        let checked = self.expression_with(arg, Some(expected_ty))?;
        self.require(checked.ty, expected_ty, arg.span())?;
        if self.types.owns_resources(checked.ty) {
            return Err(Diagnostic::new(
                arg.span().start,
                "cannot compare temporary resource value; bind it to a local first",
            ));
        }
        if self.types.contains_result(checked.ty) {
            return Err(Diagnostic::new(
                arg.span().start,
                "cannot compare void or checked-result values",
            ));
        }
        Ok(Expression {
            source_offset: None,
            ty: ref_ty,
            kind: ExpressionKind::BorrowTemp(Box::new(checked)),
        })
    }

    pub(super) fn check_compare_call(
        &mut self,
        op: &str,
        target_name: &str,
        left: &syntax::Expression,
        right: &syntax::Expression,
        token: &Token,
    ) -> Result<Expression> {
        let signature =
            self.signatures.get(target_name).cloned().ok_or_else(|| {
                Diagnostic::new(token.offset, "missing comparison implementation")
            })?;
        let Some((expected_ty, _)) = signature
            .parameters
            .first()
            .and_then(|param| self.types.reference_parts(*param))
        else {
            return Err(Diagnostic::new(
                token.offset,
                "invalid comparison implementation signature",
            ));
        };
        let (_, ref_operands) = self.compare_reference_mode(left, right);
        let loan_depth = self.temporary_loans.len();
        let left_ref = self.adapt_compare_operand(left, expected_ty, ref_operands, token)?;
        if let Some(loan) = self.reference_origin(&left_ref) {
            self.temporary_loans.push(loan);
        }
        let right_ref = self.adapt_compare_operand(right, expected_ty, ref_operands, token)?;
        self.temporary_loans.truncate(loan_depth);
        let call = Expression {
            source_offset: None,
            ty: signature.result,
            kind: ExpressionKind::Call(signature.id, vec![left_ref, right_ref]),
        };
        Ok(match op {
            "==" => call,
            "!=" => Expression {
                source_offset: None,
                ty: Type::Bool,
                kind: ExpressionKind::Not(Box::new(call)),
            },
            "<" | "<=" | ">" | ">=" => Expression {
                source_offset: None,
                ty: Type::Bool,
                kind: ExpressionKind::OrderTest(op.into(), Box::new(call)),
            },
            _ => unreachable!("comparison operator"),
        })
    }

    pub(super) fn comparison_operator_call(
        &mut self,
        op: &str,
        left: &syntax::Expression,
        right: &syntax::Expression,
        token: &Token,
    ) -> Result<Option<Expression>> {
        if !matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=") {
            return Ok(None);
        }
        let (Some(ty), _) = self.compare_reference_mode(left, right) else {
            return Ok(None);
        };
        if matches!(ty, Type::Bool | Type::Integer(_) | Type::Float(_))
            || matches!(
                self.types.memory_kind(ty),
                Some(crate::memory::Kind::Text | crate::memory::Kind::String)
            )
            || self.types.is_builtin_unit_enum(ty).is_some()
        {
            return Ok(None);
        }
        let required = if matches!(op, "==" | "!=") {
            "=="
        } else {
            "<=>"
        };
        let candidates = self.method_candidates(ty, |m| m.operator.as_deref() == Some(required));
        if candidates.is_empty() {
            return Ok(None);
        }
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                token.offset,
                "ambiguous Eq/Ord interface; call the qualified interface method",
            ));
        }
        if let Some(method) = &candidates[0].binding {
            self.dispatch_bindings.insert(
                (self.file, token.offset),
                DispatchBinding {
                    method: method.clone(),
                    receiver: false,
                    operator: Some(op.into()),
                },
            );
        }
        Ok(Some(self.check_compare_call(
            op,
            &candidates[0].target.1,
            left,
            right,
            token,
        )?))
    }

    pub(super) fn operator_call(
        &mut self,
        expression: &syntax::Expression,
    ) -> Result<Option<syntax::Expression>> {
        let E::Binary(left, right) = &expression.kind else {
            return Ok(None);
        };
        if expression.token.text != "+" {
            return Ok(None);
        }
        let Some(ty) = self.receiver_type(left) else {
            return Ok(None);
        };
        if matches!(ty, Type::Bool | Type::Integer(_) | Type::Float(_)) {
            return Ok(None);
        }
        let candidates =
            self.method_candidates(ty, |method| method.operator.as_deref() == Some("+"));
        if candidates.is_empty() {
            return Ok(None);
        }
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                expression.token.offset,
                "ambiguous Add interface; call the qualified interface method",
            ));
        }
        Ok(Some(self.direct_call(
            &candidates[0],
            &expression.token,
            &expression.token,
            vec![left.as_ref().clone(), right.as_ref().clone()],
            false,
        )))
    }

    fn direct_call(
        &mut self,
        selected: &syntax::Method,
        token: &Token,
        callee_token: &Token,
        arguments: Vec<syntax::Expression>,
        receiver: bool,
    ) -> syntax::Expression {
        if let Some(method) = &selected.binding {
            self.dispatch_bindings.insert(
                (self.file, token.offset),
                DispatchBinding {
                    method: method.clone(),
                    receiver,
                    operator: None,
                },
            );
        }
        syntax::Expression {
            token: token.clone(),
            kind: E::Call(
                Box::new(syntax::Expression {
                    token: Token {
                        text: selected.target.1.clone(),
                        ..callee_token.clone()
                    },
                    kind: E::Name,
                }),
                arguments,
            ),
        }
    }
    pub(super) fn member(
        &self,
        callee: &syntax::Expression,
    ) -> Option<(syntax::Expression, String)> {
        match &callee.kind {
            E::Field(receiver, name) => Some((receiver.as_ref().clone(), name.text.clone())),
            E::Name => {
                let (receiver, name) = callee.token.text.rsplit_once('.')?;
                self.lookup(&Token {
                    text: receiver.split('.').next()?.into(),
                    ..callee.token.clone()
                })?;
                Some((
                    syntax::Expression {
                        token: Token {
                            text: receiver.into(),
                            ..callee.token.clone()
                        },
                        kind: E::Name,
                    },
                    name.into(),
                ))
            }
            _ => None,
        }
    }

    fn adapt_method_receiver(
        &mut self,
        mut receiver: syntax::Expression,
        selected: &syntax::Method,
    ) -> syntax::Expression {
        let Some(expected_ty) = self
            .signatures
            .get(&selected.target.1)
            .and_then(|signature| signature.parameters.first().copied())
        else {
            return receiver;
        };
        let Some(mut cur_ty) = self.receiver_raw_type(&receiver) else {
            return receiver;
        };
        match self.types.reference_parts(expected_ty) {
            None => {
                while self.types.reference_parts(cur_ty).is_some() && cur_ty != expected_ty {
                    let (inner_ty, _) = self.types.reference_parts(cur_ty).unwrap();
                    let token = receiver.token.clone();
                    receiver = syntax::Expression {
                        token,
                        kind: E::Deref(Box::new(receiver)),
                    };
                    cur_ty = inner_ty;
                }
                receiver
            }
            Some((_, expected_mut)) => {
                while let Some((inner_ty, _)) = self.types.reference_parts(cur_ty)
                    && self.types.reference_parts(inner_ty).is_some()
                {
                    let token = receiver.token.clone();
                    receiver = syntax::Expression {
                        token,
                        kind: E::Deref(Box::new(receiver)),
                    };
                    cur_ty = inner_ty;
                }
                match self.types.reference_parts(cur_ty) {
                    Some((_, true)) if !expected_mut => {
                        let token = receiver.token.clone();
                        let deref = syntax::Expression {
                            token: token.clone(),
                            kind: E::Deref(Box::new(receiver)),
                        };
                        syntax::Expression {
                            token,
                            kind: E::Borrow {
                                mutable: false,
                                inner: Box::new(deref),
                            },
                        }
                    }
                    None if self.is_borrowable_place(&receiver) => {
                        let token = receiver.token.clone();
                        syntax::Expression {
                            token,
                            kind: E::Borrow {
                                mutable: expected_mut,
                                inner: Box::new(receiver),
                            },
                        }
                    }
                    _ => receiver,
                }
            }
        }
    }

    pub(super) fn method_call(
        &mut self,
        expression: &syntax::Expression,
    ) -> Result<Option<syntax::Expression>> {
        let E::Call(callee, arguments) = &expression.kind else {
            return Ok(None);
        };
        let Some((selected, receiver)) = self.resolve_method(callee)? else {
            return Ok(None);
        };
        let mut arguments = arguments.clone();
        let has_receiver = receiver.is_some();
        if let Some(receiver) = receiver {
            let receiver = match receiver {
                MethodReceiver::Value(value) => self.adapt_method_receiver(value, &selected),
                MethodReceiver::UnitVariant(value) => {
                    self.require_by_value_variant_receiver(&value, callee, &selected)?;
                    value
                }
            };
            arguments.insert(0, receiver);
        }
        Ok(Some(self.direct_call(
            &selected,
            &expression.token,
            &callee.token,
            arguments,
            has_receiver,
        )))
    }

    fn resolve_method(
        &mut self,
        callee: &syntax::Expression,
    ) -> Result<Option<(syntax::Method, Option<MethodReceiver>)>> {
        let (receiver, name, ty) = if let Some((receiver, name)) = self.member(callee) {
            let ty = self.receiver_type(&receiver).ok_or_else(|| {
                Diagnostic::new(callee.token.offset, "method receiver needs a known type")
            })?;
            (MethodReceiver::Value(receiver), name, ty)
        } else if let Some(selected) = self.associated_method(callee) {
            return Ok(Some((selected, None)));
        } else if let Some((receiver, name, ty)) = self.variant_member(callee)? {
            (MethodReceiver::UnitVariant(receiver), name.into(), ty)
        } else {
            return Ok(None);
        };
        let candidates = self.method_candidates(ty, |method| method.name == name);
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                callee.token.offset,
                if candidates.is_empty() {
                    format!("no visible method '{name}' for this receiver")
                } else {
                    format!("ambiguous interface method '{name}'; qualify the interface explicitly")
                },
            ));
        }
        let selected = candidates
            .into_iter()
            .next()
            .expect("exactly one candidate");
        Ok(Some((selected, Some(receiver))))
    }

    fn require_by_value_variant_receiver(
        &self,
        receiver: &syntax::Expression,
        callee: &syntax::Expression,
        selected: &syntax::Method,
    ) -> Result<()> {
        if let Some((_, mutable)) = self
            .signatures
            .get(&selected.target.1)
            .and_then(|signature| signature.parameters.first())
            .and_then(|&ty| self.types.reference_parts(ty))
        {
            let binding = if mutable { "var" } else { "const" };
            return Err(Diagnostic::new(
                callee.token.offset,
                "cannot borrow an enum variant temporary as a method receiver",
            )
            .end(callee.token.end)
            .code("E0302")
            .note(format!(
                "Bind the variant to a local first: `{binding} value = {};`, then call `value.{}(...)`.",
                receiver.token.text, selected.name
            )));
        }
        Ok(())
    }

    fn variant_member<'a>(
        &mut self,
        callee: &'a syntax::Expression,
    ) -> Result<Option<(syntax::Expression, &'a str, Type)>> {
        if !matches!(callee.kind, E::Name)
            || self.signatures.contains_key(&callee.token.text)
            || self.forbidden.contains_key(&callee.token.text)
        {
            return Ok(None);
        }
        let Some((receiver, name)) = callee.token.text.rsplit_once('.') else {
            return Ok(None);
        };
        let token = Token {
            text: receiver.into(),
            ..callee.token.clone()
        };
        let Some((ty, _, variant)) = self.types.variant(self.project, self.file, &token, None)?
        else {
            return Ok(None);
        };
        if variant.payload.is_some() {
            return Err(Diagnostic::new(
                token.offset,
                "variant requires payload construction",
            ));
        }
        Ok(Some((
            syntax::Expression {
                token,
                kind: E::Name,
            },
            name,
            ty,
        )))
    }

    pub(super) fn cpp_member_label<'a>(&self, file: usize, label: &'a str) -> Option<&'a str> {
        self.project
            .cpp_origins
            .contains_key(&(file, label.to_owned()))
            .then_some(())?;
        self.project.sources[file]
            .unit
            .records
            .iter()
            .filter_map(|record| {
                label
                    .strip_prefix(&record.name.text)?
                    .strip_prefix('_')
                    .map(|member| (record.name.text.len(), member))
            })
            .max_by_key(|(length, _)| *length)
            .map(|(_, member)| member)
    }

    pub(super) fn cpp_method_call(
        &mut self,
        expression: &syntax::Expression,
    ) -> Result<Option<syntax::Expression>> {
        let E::Call(callee, arguments) = &expression.kind else {
            return Ok(None);
        };
        let Some((alias, method)) = callee.token.text.split_once('.') else {
            return Ok(None);
        };
        if !matches!(callee.kind, E::Name)
            || !self.project.sources[self.file]
                .unit
                .cpp_imports
                .iter()
                .any(|import| import.alias.text == alias)
        {
            return Ok(None);
        }
        let direct = self.signatures.contains_key(&callee.token.text);
        let prefix = format!("{alias}.");
        let rewrite = |name: String| syntax::Expression {
            token: expression.token.clone(),
            kind: E::Call(
                Box::new(syntax::Expression {
                    token: Token {
                        text: name,
                        ..callee.token.clone()
                    },
                    kind: E::Name,
                }),
                arguments.clone(),
            ),
        };
        if let Some((class, member)) = method.split_once('.') {
            let label = format!("{class}_{member}");
            let target = format!("{alias}.{label}");
            return Ok(self
                .signatures
                .get(&target)
                .is_some_and(|signature| {
                    self.cpp_member_label(signature.file, &label) == Some(member)
                })
                .then(|| rewrite(target)));
        }
        let constructor = format!("{alias}.{method}_new");
        if let Some(signature) = self.signatures.get(&constructor)
            && self
                .project
                .cpp_origins
                .contains_key(&(signature.file, constructor[prefix.len()..].to_owned()))
            && self.project.sources[signature.file]
                .unit
                .records
                .iter()
                .any(|record| record.name.text == method)
        {
            if direct {
                return Err(Diagnostic::new(
                    callee.token.offset,
                    format!(
                        "ambiguous C++ call '{method}': a function and a class constructor match"
                    ),
                ));
            }
            return Ok(Some(rewrite(constructor)));
        }
        if method == "destroy" && !direct {
            let owner = arguments.first().ok_or_else(|| {
                Diagnostic::new(
                    callee.token.offset,
                    "C++ destroy needs an owned class value",
                )
            })?;
            let owner_type = self.receiver_type(owner).ok_or_else(|| {
                Diagnostic::new(owner.token.offset, "C++ destroy needs a known owner type")
            })?;
            let candidates = self
                .signatures
                .iter()
                .filter(|(name, signature)| {
                    name.starts_with(&prefix)
                        && name.ends_with("_release")
                        && self
                            .project
                            .cpp_origins
                            .contains_key(&(signature.file, name[prefix.len()..].to_owned()))
                        && self.project.sources[signature.file]
                            .unit
                            .records
                            .iter()
                            .any(|record| {
                                name[prefix.len()..].strip_suffix("_release")
                                    == Some(record.name.text.as_str())
                            })
                        && signature.parameters.first() == Some(&owner_type)
                })
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            return match candidates.as_slice() {
                [name] => Ok(Some(rewrite(name.clone()))),
                [] => Err(Diagnostic::new(
                    owner.token.offset,
                    "no imported C++ class matches this destroy owner",
                )),
                _ => Err(Diagnostic::new(
                    callee.token.offset,
                    "ambiguous C++ destroy owner type",
                )),
            };
        }
        let methods = self
            .signatures
            .iter()
            .filter_map(|(name, signature)| {
                let label = name.strip_prefix(&prefix)?;
                if self.cpp_member_label(signature.file, label) != Some(method) {
                    return None;
                }
                let (owner, _) = self.types.reference_parts(*signature.parameters.first()?)?;
                Some((name, owner))
            })
            .collect::<Vec<_>>();
        let import_file = self.project.sources[self.file]
            .imports
            .get(alias)
            .and_then(|module| self.project.modules.get(module))
            .and_then(|files| files.first());
        let unavailable = self
            .project
            .cpp_method_errors
            .iter()
            .filter(|((file, _, name), _)| Some(file) == import_file && name == method)
            .collect::<Vec<_>>();
        if methods.is_empty() && unavailable.is_empty() {
            return Ok(None);
        }
        if direct && arguments.is_empty() {
            return Ok(None);
        }
        let receiver = arguments.first().ok_or_else(|| {
            Diagnostic::new(
                callee.token.offset,
                format!("C++ method '{method}' needs a borrowed owner as its first argument"),
            )
        })?;
        let Some(receiver_type) = self.receiver_type(receiver) else {
            if direct {
                return Ok(None);
            }
            return Err(Diagnostic::new(
                receiver.token.offset,
                format!("no imported C++ method '{method}' for this receiver type"),
            ));
        };
        for ((_, class, _), error) in unavailable {
            let owner = Token {
                text: format!("{alias}.{class}"),
                ..callee.token.clone()
            };
            if self.types.named(self.project, self.file, &owner).ok() == Some(receiver_type) {
                return Err(Diagnostic::new(callee.token.offset, error.clone()).code("E0205"));
            }
        }
        let mut candidates = methods
            .into_iter()
            .filter(|(_, owner)| *owner == receiver_type)
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        if candidates.len() > 1 {
            return Err(Diagnostic::new(
                callee.token.offset,
                format!("ambiguous C++ method '{method}'; use the generated class-qualified name"),
            ));
        }
        if direct && !candidates.is_empty() {
            return Err(Diagnostic::new(
                callee.token.offset,
                format!(
                    "ambiguous C++ call '{method}': a free function and a method match; use the generated class-qualified method name or rename the free-function import"
                ),
            ));
        }
        let Some(name) = candidates.pop() else {
            if direct {
                return Ok(None);
            }
            return Err(Diagnostic::new(
                receiver.token.offset,
                format!("no imported C++ method '{method}' for this receiver type"),
            ));
        };
        Ok(Some(rewrite(name)))
    }
}

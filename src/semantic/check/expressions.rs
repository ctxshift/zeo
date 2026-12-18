use super::ir::ArrayIndex;
use super::{
    Checker, Diagnostic, E, ExprBlock, Expression, ExpressionKind, Integer, Place, Result,
    Statement, Token, Type, borrow, integer, syntax,
};
use std::collections::BTreeSet;

pub(super) enum ValueOrPlace {
    Place(Place),
    Value(Expression),
}

impl Checker<'_> {
    pub(super) fn value_or_place(&mut self, value: &syntax::Expression) -> Result<ValueOrPlace> {
        if Self::is_place(value) {
            return Ok(ValueOrPlace::Place(self.place(value)?));
        }
        match &value.kind {
            E::Field(base, token) => match self.value_or_place(base)? {
                ValueOrPlace::Place(place) => Ok(ValueOrPlace::Place(self.project_field_place(
                    place,
                    token,
                    value.token.offset,
                )?)),
                ValueOrPlace::Value(expr) if self.types.reference_parts(expr.ty).is_some() => {
                    let place = self.deref_checked_expr(expr, value.token.offset)?;
                    Ok(ValueOrPlace::Place(self.project_field_place(
                        place,
                        token,
                        value.token.offset,
                    )?))
                }
                ValueOrPlace::Value(base) => {
                    let (index, ty) = self.types.field(self.project, self.file, base.ty, token)?;
                    if self.types.is_resource(base.ty)
                        || (0..self.types.children(base.ty).0).any(|i| {
                            i != index && self.types.owns_resources(self.types.child(base.ty, i))
                        })
                    {
                        return Err(Diagnostic::new(
                            value.token.offset,
                            "field selection would discard a resource owner; bind the aggregate first",
                        ));
                    }
                    if (0..self.types.children(base.ty).0).any(|i| {
                        i != index && self.types.contains_result(self.types.child(base.ty, i))
                    }) {
                        return Err(Diagnostic::new(
                            value.token.offset,
                            "field selection would discard an unhandled Result; bind the aggregate first",
                        ));
                    }
                    Ok(ValueOrPlace::Value(Expression {
                        source_offset: None,
                        ty,
                        kind: ExpressionKind::Field(Box::new(base), index),
                    }))
                }
            },
            E::Index(base, index) => {
                match self.value_or_place(base)? {
                    ValueOrPlace::Place(place) => Ok(ValueOrPlace::Place(
                        self.project_index_place(place, index, &value.token)?,
                    )),
                    ValueOrPlace::Value(expr) if self.types.reference_parts(expr.ty).is_some() => {
                        let place = self.deref_checked_expr(expr, value.token.offset)?;
                        Ok(ValueOrPlace::Place(self.project_index_place(
                            place,
                            index,
                            &value.token,
                        )?))
                    }
                    ValueOrPlace::Value(base) => {
                        if self.types.slice_parts(base.ty).is_some() {
                            Ok(ValueOrPlace::Place(self.slice_expr_place_from(
                                base,
                                index,
                                &value.token,
                            )?))
                        } else if self.types.raw_ptr_element(base.ty).is_some() {
                            Ok(ValueOrPlace::Place(self.raw_ptr_index_place_from(
                                base,
                                index,
                                &value.token,
                            )?))
                        } else {
                            let (ty, length) = self.array_element(base.ty, &value.token)?;
                            if length > 1 && self.types.owns_resources(ty) {
                                return Err(Diagnostic::new(
                                    value.token.offset,
                                    "index selection would discard resource owners; bind the array first",
                                ));
                            }
                            if length > 1 && self.types.contains_result(ty) {
                                return Err(Diagnostic::new(
                                    value.token.offset,
                                    "index selection would discard an unhandled Result; bind the array first",
                                ));
                            }
                            let index = self.index(index, length)?;
                            let site = ArrayIndex {
                                length,
                                offset: value.token.offset,
                            };
                            Ok(ValueOrPlace::Value(Expression {
                                source_offset: None,
                                ty,
                                kind: ExpressionKind::Index(Box::new(base), Box::new(index), site),
                            }))
                        }
                    }
                }
            }
            _ => Ok(ValueOrPlace::Value(self.expression(value)?)),
        }
    }

    pub(super) fn expression_with(
        &mut self,
        value: &syntax::Expression,
        expected: Option<Type>,
    ) -> Result<Expression> {
        fn operation(expression: &mut Expression) -> &mut Expression {
            match &mut *expression {
                Expression {
                    kind: ExpressionKind::Reference(inner, _),
                    ..
                } => operation(inner),
                expression => expression,
            }
        }

        let depth = self.pending_values.len();
        let loan_depth = self.temporary_loans.len();
        let mut checked = self.expression_inner(value, expected)?;
        let operation = operation(&mut checked);
        if matches!(
            (&value.kind, &operation.kind),
            (E::Unary(_), ExpressionKind::Unary(..))
                | (E::Binary(..), ExpressionKind::Binary(..))
                | (E::CompoundAssign(..), ExpressionKind::CompoundAssign(..))
                | (
                    E::Call(..),
                    ExpressionKind::Numeric(..)
                        | ExpressionKind::Convert(..)
                        | ExpressionKind::ConvertedLiteral(..)
                        | ExpressionKind::Memory(..)
                        | ExpressionKind::Sync(..)
                        | ExpressionKind::CallbackCall { .. }
                )
        ) {
            operation.source_offset.get_or_insert(value.token.offset);
        }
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
        if let Some(mapped) = self.map_err_call(value)? {
            return Ok(mapped);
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
            && let Some(expr) = self.poll_constant(&value.token)?
        {
            return Ok(expr);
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
            self.types
                .record_variant_symbol(self.project, self.file, &value.token, ty, &variant);
            return Ok(Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Variant(tag, None),
            });
        }
        if matches!(value.kind, E::Name)
            && let Some(expected_ty) = expected
            && let Type::Aggregate(key) = expected_ty
            && matches!(
                self.types.get(key),
                crate::aggregate::Shape::Callback { .. }
            )
            && self
                .lookup(&Token {
                    text: value.token.text.split('.').next().unwrap().into(),
                    ..value.token.clone()
                })
                .is_none()
            && let Some(signature) = self.signatures.get(&value.token.text).cloned()
        {
            if signature.task.is_some() {
                return Err(Diagnostic::new(
                    offset,
                    "async functions cannot be used as C callbacks",
                ));
            }
            let cb_ty =
                self.types
                    .callback(signature.parameters, signature.result, &value.token)?;
            self.require(cb_ty, expected_ty, value.span())?;
            return Ok(Expression {
                source_offset: None,
                ty: cb_ty,
                kind: ExpressionKind::FunctionPointer(signature.id),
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
                let (inner, ty, error_loan) =
                    if let Some((_, expected_error)) = self.types.result_parts(self.result) {
                        let inner_expected = expected
                            .map(|ty| self.types.result(ty, expected_error, &value.token))
                            .transpose()?;
                        let inner = self.expression_with(inner, inner_expected)?;
                        let (ty, error) = self.types.result_parts(inner.ty).ok_or_else(|| {
                            Diagnostic::new(offset, "try requires a Result value")
                        })?;
                        self.require(error, expected_error, value.span())?;
                        let error_loan = if self.types.carries_borrow(error) {
                            self.variant_field_loan(&inner, 1, 0, error)
                        } else {
                            None
                        };
                        if let Some(loan) = &error_loan {
                            self.check_return_loan(loan, offset)?;
                        }
                        (inner, ty, error_loan)
                    } else if self.types.option_parts(self.result).is_some() {
                        let inner_expected = expected
                            .map(|ty| self.types.optional(ty, &value.token))
                            .transpose()?;
                        let inner = self.expression_with(inner, inner_expected)?;
                        let ty = self.types.option_parts(inner.ty).ok_or_else(|| {
                            Diagnostic::new(offset, "try requires an Option value")
                        })?;
                        (inner, ty, None)
                    } else {
                        return Err(Diagnostic::new(
                            offset,
                            "try requires a function returning Result or Option",
                        ));
                    };
                // The tried Result/Option is handled by this branch. Earlier
                // operands remain live until their enclosing call/construction
                // executes.
                if self.types.contains_result(inner.ty) || self.types.owns_resources(inner.ty) {
                    self.pending_values.pop();
                }
                if !self.checking_unreachable
                    && let Some((ty, offset)) = self.pending_values.first()
                {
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
                // expression; the successful payload does not exist on Err/None.
                let temporary_loans = std::mem::take(&mut self.temporary_loans);
                let protected_loans = std::mem::take(&mut self.protected_loans);
                self.protected_loans.extend(error_loan);
                let cleanup = self.exit_cleanup(0, true).and_then(|body| {
                    self.check_exit_obligations(0)?;
                    Ok(body)
                });
                self.temporary_loans = temporary_loans;
                self.protected_loans = protected_loans;
                self.flow = state;
                self.borrowed = borrowed;
                (
                    ty,
                    ExpressionKind::Try(
                        Box::new(inner),
                        self.result,
                        cleanup?,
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
                    self.types.record_variant_symbol(
                        self.project,
                        self.file,
                        &name.token,
                        ty,
                        &variant,
                    );
                    return Ok(Expression {
                        source_offset: None,
                        ty,
                        kind: ExpressionKind::Variant(tag, Some(Box::new(payload))),
                    });
                }
                let ty = self.types.resolve(self.project, self.file, name)?;
                return self.record_value(ty, fields, &value.token);
            }
            E::TupleRecord(name, args) => {
                let ty = self.types.resolve(self.project, self.file, name)?;
                return self.tuple_record_value(ty, args, &value.token);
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
            E::Field(..) | E::Index(..) => {
                return match self.value_or_place(value)? {
                    ValueOrPlace::Value(expr) => Ok(expr),
                    ValueOrPlace::Place(place) => self.finish_place_read(place, &value.token, true),
                };
            }
            E::Borrow { inner, mutable } => {
                self.complete_expression(inner);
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
                            source_offset: None,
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
            E::If {
                comptime,
                condition,
                yes,
                no,
            } => {
                let condition = if *comptime {
                    match self.eval_comptime_condition(condition)? {
                        super::statements::ComptimeCondition::Known(taken) => {
                            let (chosen_ir, chosen_exits) =
                                self.block_expr(if taken { yes } else { no }, expected)?;
                            if !chosen_exits
                                && Statement::runtime_is_empty(&chosen_ir.statements)
                                && chosen_ir.cleanup.is_empty()
                                && let Some(tail) = chosen_ir.tail
                            {
                                // Preserve the folded tail's ordinary checked form. Record
                                // the erased directives in its enclosing statement instead.
                                if !self.checking_unreachable {
                                    self.folded_verification_barriers
                                        .extend(chosen_ir.statements);
                                }
                                return Ok(*tail);
                            }
                            let ty = if chosen_exits {
                                expected.unwrap_or(Type::Void)
                            } else {
                                chosen_ir.tail.as_ref().map_or(Type::Void, |t| t.ty)
                            };
                            return Ok(Expression {
                                source_offset: None,
                                ty,
                                kind: ExpressionKind::If {
                                    comptime: false,
                                    selected: true,
                                    condition: Box::new(Expression {
                                        source_offset: None,
                                        ty: Type::Bool,
                                        kind: ExpressionKind::Bool(true),
                                    }),
                                    yes: chosen_ir,
                                    no: ExprBlock {
                                        statements: Vec::new(),
                                        tail: None,
                                        cleanup: Vec::new(),
                                    },
                                    diverges: chosen_exits,
                                },
                            });
                        }
                        super::statements::ComptimeCondition::Abstract(condition) => condition,
                    }
                } else {
                    self.condition(condition)?
                };
                if *comptime && self.abstract_validation {
                    use super::deferred_specializations::block_has_deferred_specialization;
                    let yes_deferred = block_has_deferred_specialization(yes);
                    let no_deferred = block_has_deferred_specialization(no);
                    if yes_deferred || no_deferred {
                        let (yes, yes_exits) = if yes_deferred {
                            (ExprBlock::default(), true)
                        } else {
                            self.block_expr(yes, expected)?
                        };
                        let (no, no_exits) = if no_deferred {
                            (ExprBlock::default(), true)
                        } else {
                            self.block_expr(no, expected)?
                        };
                        let diverges = yes_exits && no_exits;
                        let ty = if diverges {
                            expected.unwrap_or(Type::Void)
                        } else {
                            yes.tail
                                .as_ref()
                                .or(no.tail.as_ref())
                                .map_or(Type::Void, |tail| tail.ty)
                        };
                        let result = Expression {
                            source_offset: None,
                            ty,
                            kind: ExpressionKind::If {
                                comptime: true,
                                selected: false,
                                condition: Box::new(condition),
                                yes,
                                no,
                                diverges,
                            },
                        };
                        return self.reference_value(result);
                    }
                }
                let before = self.flow.clone();
                let before_borrowed = self.borrowed.clone();
                let (yes_ir, yes_exits) = self.block_expr(yes, expected)?;
                let after_yes = self.flow.clone();
                let after_yes_borrowed = self.borrowed.clone();
                self.flow = before;
                self.borrowed = before_borrowed.clone();
                let no_expected = expected.or_else(|| {
                    (!yes_exits).then(|| yes_ir.tail.as_ref().map_or(Type::Void, |t| t.ty))
                });
                let (no_ir, no_exits) = self.block_expr(no, no_expected)?;
                self.flow = match (yes_exits, no_exits) {
                    (true, false) => self.flow.clone(),
                    (false, true) => after_yes,
                    _ => after_yes.merge(&self.flow),
                };
                match (yes_exits, no_exits) {
                    (true, false) => {}
                    (false, true) => self.borrowed = after_yes_borrowed,
                    (false, false) => {
                        let after_no_borrowed = std::mem::take(&mut self.borrowed);
                        self.merge_borrowed(&[after_yes_borrowed, after_no_borrowed]);
                    }
                    (true, true) => self.borrowed = before_borrowed,
                }
                let diverges = yes_exits && no_exits;
                let ty = if diverges {
                    expected.unwrap_or(Type::Void)
                } else if !yes_exits && !no_exits {
                    let yes_ty = yes_ir.tail.as_ref().map_or(Type::Void, |t| t.ty);
                    let no_ty = no_ir.tail.as_ref().map_or(Type::Void, |t| t.ty);
                    let span = no.tail.as_ref().map_or(value.span(), |t| t.span());
                    self.require(no_ty, yes_ty, span)?;
                    yes_ty
                } else if !yes_exits {
                    yes_ir.tail.as_ref().map_or(Type::Void, |t| t.ty)
                } else {
                    no_ir.tail.as_ref().map_or(Type::Void, |t| t.ty)
                };
                (
                    ty,
                    ExpressionKind::If {
                        comptime: *comptime,
                        selected: false,
                        condition: Box::new(condition),
                        yes: yes_ir,
                        no: no_ir,
                        diverges,
                    },
                )
            }
            E::Match {
                value: subject,
                arms,
            } => {
                let (checked, arms, result_ty, diverges) =
                    self.check_match(false, subject, arms, expected, false)?;
                let ty = result_ty.unwrap_or_else(|| expected.unwrap_or(Type::Void));
                (
                    ty,
                    ExpressionKind::Match {
                        value: Box::new(checked),
                        arms,
                        diverges,
                    },
                )
            }
            E::Void => (Type::Void, ExpressionKind::Void),
            E::Type(_) => {
                return Err(Diagnostic::new(offset, "type cannot be used as a value"));
            }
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
            E::BoundCompare {
                op,
                target,
                left,
                right,
            } => {
                return self.check_compare_call(op, &target.text, left, right, &value.token);
            }
            E::Binary(left, right) => {
                let left_span = left.span();
                let right_span = right.span();
                let op = &value.token.text;
                let comparison = matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=");
                if comparison {
                    if let Some(expr) =
                        self.comparison_operator_call(op, left, right, &value.token)?
                    {
                        return Ok(expr);
                    }
                    let (operand_ty, ref_operands) = self.compare_reference_mode(left, right);
                    if let Some(string_ty) = operand_ty
                        .filter(|t| self.types.memory_kind(*t) == Some(crate::memory::Kind::String))
                    {
                        let loan_depth = self.temporary_loans.len();
                        let left_ref = self.adapt_compare_operand(
                            left,
                            string_ty,
                            ref_operands,
                            &value.token,
                        )?;
                        if let Some(loan) = self.reference_origin(&left_ref) {
                            self.temporary_loans.push(loan);
                        }
                        let right_ref = self.adapt_compare_operand(
                            right,
                            string_ty,
                            ref_operands,
                            &value.token,
                        )?;
                        self.temporary_loans.truncate(loan_depth);
                        return Ok(Expression {
                            source_offset: None,
                            ty: Type::Bool,
                            kind: ExpressionKind::Binary(
                                op.clone(),
                                Box::new(left_ref),
                                Box::new(right_ref),
                            ),
                        });
                    }
                }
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
                let is_text = self.types.memory_kind(left.ty) == Some(crate::memory::Kind::Text);
                let builtin_enum = self.types.is_builtin_unit_enum(left.ty);
                match op.as_str() {
                    "&&" | "||" => {
                        self.require(left.ty, Type::Bool, left_span)?;
                        self.require(right.ty, Type::Bool, right_span)?;
                    }
                    "==" | "!="
                        if matches!(left.ty, Type::Bool | Type::Integer(_) | Type::Float(_))
                            || is_text
                            || builtin_enum.is_some() =>
                    {
                        self.require(right.ty, left.ty, right_span).map_err(|e| {
                            e.local(
                                left_span.start,
                                "left operand establishes the comparison type",
                            )
                        })?;
                    }
                    "<" | "<=" | ">" | ">=" => {
                        if matches!(left.ty, Type::Bool | Type::Integer(_) | Type::Float(_))
                            || is_text
                            || builtin_enum == Some(crate::aggregate::EnumerationKind::Order)
                        {
                            self.require(right.ty, left.ty, right_span)?;
                        } else if left.ty == Type::Void
                            || self.types.result_parts(left.ty).is_some()
                        {
                            return Err(Diagnostic::new(
                                offset,
                                "cannot compare void or checked-result values",
                            ));
                        } else {
                            return Err(Diagnostic::new(
                                offset,
                                "type does not implement Ord; add derive(Ord) or impl Ord",
                            ));
                        }
                    }
                    "==" | "!=" => {
                        return Err(Diagnostic::new(
                            offset,
                            if left.ty == Type::Void || self.types.result_parts(left.ty).is_some() {
                                "cannot compare void or checked-result values"
                            } else {
                                "type does not implement Eq; add derive(Eq) or impl Eq"
                            },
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
                    if !value.diverges() && self.types.owns_resources(value.ty) {
                        return Err(Diagnostic::new(
                            offset,
                            "cannot discard a resource owner; release, transfer, or explicitly leak it",
                        ));
                    }
                    return Ok(Expression {
                        source_offset: None,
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
                    let protected_loan = self.new_loan(origins.clone(), false, BTreeSet::default());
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
                    let existing = self.borrowed.get(&binding.id).cloned();
                    let combined = self.update_field_loan(binding.ty, existing, &path, loan);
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
            E::CompoundAssign(target, rhs) => {
                let operator = value.token.text.strip_suffix('=').unwrap().to_owned();
                let target_place = self.place(target)?;
                if target_place.borrowed.is_some() {
                    return self.compound_assign_borrowed(
                        target_place,
                        &operator,
                        rhs,
                        &target.token,
                    );
                }
                let origins = self.place_origins(&target_place);
                let through_binding = None;
                self.check_access(&origins, None, borrow::Access::Read, offset)?;
                self.check_access(&origins, None, borrow::Access::Write, offset)?;
                self.record_loop_access(&origins, borrow::Access::Read, through_binding, offset);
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
                    )
                    .code("E0302")
                    .local(binding.offset, "immutable binding declared here")
                    .note("If this value is intended to change, declare a mutable local with var; parameters cannot be reassigned."));
                }
                self.check_moved(binding, &path, offset)?;
                let protected_depth = self.protected_loans.len();
                if !path.is_empty() || dynamic {
                    let protected_loan = self.new_loan(origins.clone(), false, BTreeSet::default());
                    self.protected_loans.push(protected_loan);
                }
                self.protect_target_reads(&target_reads);
                let shift = matches!(operator.as_str(), "<<" | ">>");
                let checked = self.expression_with(rhs, if shift { None } else { Some(place.ty) });
                self.protected_loans.truncate(protected_depth);
                let checked = checked?;
                self.check_compound_assign_operands(
                    &operator,
                    place.ty,
                    &checked,
                    rhs.span(),
                    offset,
                )
                .map_err(|e| e.local(binding.type_offset, "binding type established here"))?;
                self.verify_target_reads(&target_reads, offset)?;
                self.check_moved(binding, &path, offset)?;
                self.check_access(&origins, None, borrow::Access::Write, offset)?;
                self.record_loop_access(&origins, borrow::Access::Write, through_binding, offset);
                (
                    Type::Void,
                    ExpressionKind::CompoundAssign(operator, Box::new(place), Box::new(checked)),
                )
            }
        };
        Ok(Expression {
            source_offset: None,
            ty,
            kind,
        })
    }

    pub(super) fn check_compound_assign_operands(
        &self,
        op: &str,
        lhs_ty: Type,
        rhs: &Expression,
        rhs_span: std::ops::Range<usize>,
        offset: usize,
    ) -> Result<()> {
        if matches!(lhs_ty, Type::Float(_)) && matches!(op, "+" | "-" | "*" | "/") {
            self.require(rhs.ty, lhs_ty, rhs_span)?;
        } else {
            if !matches!(lhs_ty, Type::Integer(_)) || !matches!(rhs.ty, Type::Integer(_)) {
                return Err(Diagnostic::new(offset, "integer operands required"));
            }
            if !matches!(op, "<<" | ">>") {
                self.require(rhs.ty, lhs_ty, rhs_span)?;
            }
        }
        Ok(())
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
                source_offset: None,
                ty: Type::Bool,
                kind: ExpressionKind::Binary(operator.into(), Box::new(checked), Box::new(next)),
            };
        }
        Ok(checked)
    }
}

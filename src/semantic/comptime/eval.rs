use super::{Evaluator, Flow, Value, is_comptime_value};
use crate::arithmetic::convert::{Mode, Number};
use crate::check::{Expression, ExpressionKind as E, Statement as S, Type};
use num_bigint::BigInt;
use std::collections::BTreeMap;

impl Evaluator<'_> {
    pub(super) fn static_value(&mut self, value: &Expression) -> Result<Expression, String> {
        self.tick()?;
        let kind = match &value.kind {
            E::Aggregate(fields) => E::Aggregate(
                fields
                    .iter()
                    .map(|(id, value)| self.static_value(value).map(|value| (*id, value)))
                    .collect::<Result<_, _>>()?,
            ),
            E::Repeat(inner, count) => {
                if *count > 1_000_000 {
                    return Err("static repeat exceeds one million elements".into());
                }
                E::Repeat(Box::new(self.static_value(inner)?), *count)
            }
            E::Variant(tag, inner) => E::Variant(
                *tag,
                inner
                    .as_ref()
                    .map(|inner| self.static_value(inner).map(Box::new))
                    .transpose()?,
            ),
            E::Interior(crate::interior::Operation::Create(kind), args) => E::Interior(
                crate::interior::Operation::Create(*kind),
                vec![self.static_value(&args[0])?],
            ),
            E::Sync(crate::sync::Operation::SpinLock, args) => E::Sync(
                crate::sync::Operation::SpinLock,
                vec![self.static_value(&args[0])?],
            ),
            E::Float(bits) => E::Float(*bits),
            E::FunctionPointer(id) => E::FunctionPointer(*id),
            _ => {
                let evaluated = self.expression(value, &mut BTreeMap::new())?;
                self.static_from_value(value.ty, evaluated)?
            }
        };
        Ok(Expression {
            source_offset: None,
            ty: value.ty,
            kind,
        })
    }

    fn static_from_value(&self, ty: Type, value: Value) -> Result<E, String> {
        Ok(match value {
            Value::Integer(value) => E::Integer(value.to_string()),
            Value::Float(_, bits) => E::Float(bits),
            Value::Bool(value) => E::Bool(value),
            Value::Option(None) => E::Variant(0, None),
            Value::Option(Some(inner)) => {
                let elem_ty = self
                    .program
                    .types
                    .option_parts(ty)
                    .ok_or("static storage requires an Option type")?;
                let Type::Aggregate(key) = ty else {
                    return Err("static storage requires an Option aggregate".into());
                };
                let crate::aggregate::Shape::Enumeration { variants, .. } =
                    self.program.types.get(key)
                else {
                    return Err("static storage requires an Option enumeration".into());
                };
                let payload_ty = variants[1]
                    .payload
                    .ok_or("Option.Some missing payload type")?;
                let inner_kind = self.static_from_value(elem_ty, *inner)?;
                E::Variant(
                    1,
                    Some(Box::new(Expression {
                        source_offset: None,
                        ty: payload_ty,
                        kind: E::Aggregate(vec![(
                            0,
                            Expression {
                                source_offset: None,
                                ty: elem_ty,
                                kind: inner_kind,
                            },
                        )]),
                    })),
                )
            }
            Value::FunctionPointer(id) => E::FunctionPointer(id),
            Value::PointerSentinel(address) => E::PointerSentinel(address),
            Value::Array(items) => {
                let Type::Aggregate(key) = ty else {
                    return Err("static storage requires an array type".into());
                };
                let crate::aggregate::Shape::Array { element, .. } = self.program.types.get(key)
                else {
                    return Err("static storage requires an array type".into());
                };
                let mut fields = Vec::with_capacity(items.len());
                for (index, item) in items.into_iter().enumerate() {
                    let kind = self.static_from_value(*element, item)?;
                    fields.push((
                        index,
                        Expression {
                            source_offset: None,
                            ty: *element,
                            kind,
                        },
                    ));
                }
                E::Aggregate(fields)
            }
            Value::Void => return Err("static storage requires a value".into()),
        })
    }

    fn tick(&mut self) -> Result<(), String> {
        if self.settings.cancelled() {
            return Err("analysis cancelled".into());
        }
        self.steps += 1;
        // Charge conservatively for scalar temporaries, frames and map entries;
        // this cumulative budget is deliberately not a resident-memory meter.
        self.memory_charge += 1024;
        if self.steps > self.settings.steps {
            return Err("comptime step limit exceeded".into());
        }
        if self.memory_charge > self.settings.memory {
            return Err("comptime memory limit exceeded".into());
        }
        if self.start.elapsed().as_millis() >= u128::from(self.settings.milliseconds) {
            return Err("comptime time limit exceeded".into());
        }
        Ok(())
    }

    pub(super) fn rewrite_statements(
        &mut self,
        statements: &mut [S],
    ) -> Result<(), (usize, String)> {
        for statement in statements {
            match statement {
                S::Local(_, value) | S::Expression(value) => self.rewrite(value)?,
                S::Return { value, cleanup, .. } => {
                    if let Some(value) = value {
                        self.rewrite(value)?;
                    }
                    self.rewrite_statements(&mut cleanup.normal)?;
                    self.rewrite_statements(&mut cleanup.error)?;
                }
                S::If(value, yes, no) => {
                    self.rewrite(value)?;
                    self.rewrite_statements(yes)?;
                    self.rewrite_statements(no)?;
                }
                S::While {
                    condition, body, ..
                } => {
                    self.rewrite(condition)?;
                    self.rewrite_statements(body)?;
                }
                S::For {
                    start, end, body, ..
                } => {
                    self.rewrite(start)?;
                    self.rewrite(end)?;
                    self.rewrite_statements(body)?;
                }
                S::Block(body) | S::Unsafe(body) => self.rewrite_statements(body)?,
                S::Match { value, arms, .. } => {
                    self.rewrite(value)?;
                    for arm in arms {
                        if let Some(guard) = &mut arm.guard {
                            self.rewrite(guard)?;
                        }
                        self.rewrite_statements(&mut arm.body)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn rewrite(&mut self, value: &mut Expression) -> Result<(), (usize, String)> {
        match &mut value.kind {
            E::View { data, .. }
            | E::OwnView { data, .. }
            | E::BorrowView(data)
            | E::ReleaseView(data) => self.rewrite(data)?,
            E::ClosureCall {
                environment: view,
                arguments,
                ..
            }
            | E::DynamicCall {
                view, arguments, ..
            }
            | E::CallbackCall {
                callee: view,
                arguments,
            } => {
                self.rewrite(view)?;
                for argument in arguments {
                    self.rewrite(argument)?;
                }
            }
            E::Comptime(inner, offset) => {
                let result = self
                    .expression(inner, &mut BTreeMap::new())
                    .map_err(|e| (*offset, e))?;
                if matches!(result, Value::Option(_) | Value::Void) {
                    return Err((*offset, "comptime needs a value".into()));
                }
                value.kind = self
                    .static_from_value(value.ty, result)
                    .map_err(|e| (*offset, e))?;
            }
            E::Permission { value: inner, .. }
            | E::Await(inner)
            | E::Not(inner)
            | E::Unary(_, inner)
            | E::Convert(_, _, inner)
            | E::ConvertedLiteral(_, inner, _, _)
            | E::Repeat(inner, _)
            | E::Field(inner, _)
            | E::Borrow(inner)
            | E::BorrowTemp(inner)
            | E::OrderTest(_, inner)
            | E::Deref(inner)
            | E::Discard(inner)
            | E::Reference(inner, _)
            | E::Variant(_, Some(inner)) => self.rewrite(inner)?,
            E::Binary(_, a, b)
            | E::Assign(a, b)
            | E::CompoundAssign(_, a, b)
            | E::Index(a, b, _)
            | E::SliceIndex(a, b)
            | E::RawPtrIndex(a, b) => {
                self.rewrite(a)?;
                self.rewrite(b)?;
            }
            E::Cpu(_, args, _)
            | E::Interior(_, args)
            | E::Sync(_, args)
            | E::HostOs(_, args)
            | E::ScopedTasks(args)
            | E::TaskCreate(_, args)
            | E::Cancellation(_, args)
            | E::Task(_, args)
            | E::Closure(args)
            | E::Call(_, args)
            | E::Numeric(_, args)
            | E::Memory(_, args) => {
                for arg in args {
                    self.rewrite(arg)?;
                }
            }
            E::Aggregate(fields) => {
                for (_, field) in fields {
                    self.rewrite(field)?;
                }
            }
            E::If {
                condition, yes, no, ..
            } => {
                self.rewrite(condition)?;
                self.rewrite_statements(&mut yes.statements)?;
                if let Some(tail) = &mut yes.tail {
                    self.rewrite(tail)?;
                }
                self.rewrite_statements(&mut yes.cleanup)?;
                self.rewrite_statements(&mut no.statements)?;
                if let Some(tail) = &mut no.tail {
                    self.rewrite(tail)?;
                }
                self.rewrite_statements(&mut no.cleanup)?;
            }
            E::Match { value, arms, .. } => {
                self.rewrite(value)?;
                for arm in arms {
                    if let Some(guard) = &mut arm.guard {
                        self.rewrite(guard)?;
                    }
                    self.rewrite_statements(&mut arm.body)?;
                    if let Some(tail) = &mut arm.tail {
                        self.rewrite(tail)?;
                    }
                    self.rewrite_statements(&mut arm.cleanup)?;
                }
            }
            E::Try(inner, _, cleanup, _) => {
                self.rewrite(inner)?;
                self.rewrite_statements(cleanup)?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn expression(
        &mut self,
        expression: &Expression,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        self.tick()?;
        let value = match &expression.kind {
            E::Bool(value) => Value::Bool(*value),
            E::Integer(value) => {
                Value::Integer(value.parse().map_err(|_| "invalid comptime integer")?)
            }
            E::Float(bits) => {
                let Type::Float(format) = expression.ty else {
                    return Err("invalid comptime float type".into());
                };
                Value::Float(format, *bits)
            }
            E::Void => Value::Void,
            E::FunctionPointer(id) => Value::FunctionPointer(*id),
            E::PointerSentinel(address) => Value::PointerSentinel(*address),
            E::Repeat(inner, count) => self.eval_repeat(inner, *count, locals)?,
            E::Aggregate(fields) => self.eval_aggregate(expression.ty, fields, locals)?,
            E::Index(base, index, _) => self.eval_index(base, index, locals)?,
            E::Local(id) => locals
                .get(id)
                .cloned()
                .ok_or("comptime cannot read runtime locals")?,
            E::Comptime(inner, _) => self.expression(inner, locals)?,
            E::Not(inner) => Value::Bool(!self.boolean(inner, locals)?),
            E::Unary(operator, inner) => self.eval_unary(operator, inner, expression.ty, locals)?,
            E::Binary(operator, left, right) => self.eval_binary(operator, left, right, locals)?,
            E::Variant(tag, inner) if self.program.types.option_parts(expression.ty).is_some() => {
                self.eval_variant(*tag, inner.as_deref(), locals)?
            }
            E::ConvertedLiteral(mode, inner, error, _) => {
                let value = self.expression(inner, locals)?;
                if mode.checked() {
                    Value::Option(if *error { None } else { Some(Box::new(value)) })
                } else if *mode == Mode::Assert && *error {
                    return Err("comptime numeric conversion failed".into());
                } else {
                    value
                }
            }
            E::Convert(mode, target, inner) => {
                let source = Number::from_type(inner.ty)
                    .ok_or("comptime numeric conversion requires a numeric source")?;
                let value = self.expression(inner, locals)?;
                Self::convert(*mode, source, *target, value)?
            }
            E::Numeric(name, args) => self.numeric(name, args, expression.ty, locals)?,
            E::Assign(place, value) => self.eval_assign(place, value, locals)?,
            E::CompoundAssign(_, _, _) => {
                return Err(
                    "compound assignment is not eligible for scalar comptime execution".into(),
                );
            }
            E::Call(id, args) => {
                if self.depth >= 128 {
                    return Err("comptime call depth limit exceeded (128)".into());
                }
                let function = &self.program.functions[*id];
                if function.boundary == Some(crate::syntax::Boundary::Import) {
                    return Err("foreign calls are unavailable during comptime evaluation".into());
                }
                if !is_comptime_value(&self.program.types, function.result, true)
                    || function
                        .parameters
                        .iter()
                        .any(|(_, ty)| !is_comptime_value(&self.program.types, *ty, false))
                {
                    return Err("comptime function requires scalar parameters and result".into());
                }
                let mut frame = BTreeMap::new();
                for ((id, _), arg) in function.parameters.iter().zip(args) {
                    frame.insert(*id, self.expression(arg, locals)?);
                }
                self.depth += 1;
                let result = self.statements(&function.body, &mut frame);
                self.depth -= 1;
                match result? {
                    Flow::Return(value) => value,
                    Flow::Next if function.result == Type::Void => Value::Void,
                    _ => return Err("comptime function did not return".into()),
                }
            }
            _ => {
                return Err(
                    "operation is not eligible for comptime; native calls, memory effects and non-scalar values are unavailable"
                        .into(),
                );
            }
        };
        Self::range(value, expression.ty)
    }

    #[inline(never)]
    fn eval_unary(
        &mut self,
        operator: &str,
        inner: &Expression,
        ty: Type,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        match self.expression(inner, locals)? {
            Value::Integer(value) => Ok(Value::Integer(match operator {
                "-" => -value,
                "~" => {
                    if let Type::Integer(integer) = ty
                        && !integer.signed
                    {
                        ((BigInt::from(1) << integer.bits) - 1) ^ value
                    } else {
                        !value
                    }
                }
                _ => return Err("unsupported comptime unary operation".into()),
            })),
            Value::Float(format, bits) if operator == "-" => {
                Ok(Value::Float(format, bits ^ (1_u64 << (format.bits() - 1))))
            }
            _ => Err("comptime unary operation needs a numeric value".into()),
        }
    }

    #[inline(never)]
    fn eval_binary(
        &mut self,
        operator: &str,
        left: &Expression,
        right: &Expression,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        let operand_type = left.ty;
        let left = self.expression(left, locals)?;
        if operator == "&&" && matches!(left, Value::Bool(false)) {
            return Ok(Value::Bool(false));
        }
        if operator == "||" && matches!(left, Value::Bool(true)) {
            return Ok(Value::Bool(true));
        }
        let right = self.expression(right, locals)?;
        Self::binary(operator, left, right, operand_type)
    }

    #[inline(never)]
    fn eval_variant(
        &mut self,
        tag: usize,
        inner: Option<&Expression>,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        if tag == 0 {
            Ok(Value::Option(None))
        } else if tag == 1
            && let Some(inner) = inner
            && let E::Aggregate(fields) = &inner.kind
            && fields.len() == 1
        {
            Ok(Value::Option(Some(Box::new(
                self.expression(&fields[0].1, locals)?,
            ))))
        } else {
            Err("invalid comptime Option variant".into())
        }
    }

    #[inline(never)]
    fn eval_assign(
        &mut self,
        place: &Expression,
        value: &Expression,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        let value = self.expression(value, locals)?;
        self.assign_place(place, value.clone(), locals)?;
        Ok(value)
    }

    #[inline(never)]
    fn eval_repeat(
        &mut self,
        inner: &Expression,
        count: usize,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        if count > 1_000_000 {
            return Err("comptime repeat exceeds one million elements".into());
        }
        self.memory_charge = self
            .memory_charge
            .saturating_add((count as u64).saturating_mul(128));
        if self.memory_charge > self.settings.memory {
            return Err("comptime memory limit exceeded".into());
        }
        let element = self.expression(inner, locals)?;
        Ok(Value::Array(vec![element; count]))
    }

    #[inline(never)]
    fn eval_aggregate(
        &mut self,
        ty: Type,
        fields: &[(usize, Expression)],
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        let Type::Aggregate(key) = ty else {
            return Err("comptime aggregate requires aggregate type".into());
        };
        let crate::aggregate::Shape::Array { length, .. } = self.program.types.get(key) else {
            return Err(
                "operation is not eligible for comptime; native calls, memory effects and non-scalar values are unavailable"
                    .into(),
            );
        };
        self.memory_charge = self
            .memory_charge
            .saturating_add((*length as u64).saturating_mul(128));
        if self.memory_charge > self.settings.memory {
            return Err("comptime memory limit exceeded".into());
        }
        let mut items = Vec::with_capacity(*length);
        for (expected_index, (index, field)) in fields.iter().enumerate() {
            if *index != expected_index {
                return Err("comptime array literal indices must be sequential".into());
            }
            items.push(self.expression(field, locals)?);
        }
        if items.len() != *length {
            return Err("comptime array literal length mismatch".into());
        }
        Ok(Value::Array(items))
    }

    #[inline(never)]
    fn eval_index(
        &mut self,
        base: &Expression,
        index: &Expression,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        let Value::Array(items) = self.expression(base, locals)? else {
            return Err("comptime indexing requires an array".into());
        };
        let idx = self.array_index(index, items.len(), locals)?;
        Ok(items[idx].clone())
    }

    #[inline(never)]
    fn array_index(
        &mut self,
        index: &Expression,
        length: usize,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<usize, String> {
        let Value::Integer(value) = self.expression(index, locals)? else {
            return Err("comptime array index needs an integer".into());
        };
        let Some(idx) = usize::try_from(&value).ok().filter(|idx| *idx < length) else {
            return Err(format!(
                "comptime array index {value} out of bounds for length {length}"
            ));
        };
        Ok(idx)
    }

    #[inline(never)]
    fn assign_place(
        &mut self,
        place: &Expression,
        value: Value,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<(), String> {
        match &place.kind {
            E::Local(id) => {
                locals.insert(*id, value);
                Ok(())
            }
            E::Index(base, index, _) => {
                let mut indices = Vec::new();
                let mut cursor = base.as_ref();
                indices.push(index.as_ref());
                while let E::Index(inner_base, inner_index, _) = &cursor.kind {
                    indices.push(inner_index.as_ref());
                    cursor = inner_base.as_ref();
                }
                let E::Local(id) = cursor.kind else {
                    return Err("comptime assignment needs a local or array element".into());
                };
                let mut resolved = Vec::with_capacity(indices.len());
                for idx_expr in indices.into_iter().rev() {
                    let Value::Integer(n) = self.expression(idx_expr, locals)? else {
                        return Err("comptime array index needs an integer".into());
                    };
                    resolved.push(n);
                }
                let mut target = locals
                    .get_mut(&id)
                    .ok_or("comptime cannot write runtime locals")?;
                for n in &resolved[..resolved.len() - 1] {
                    let Value::Array(items) = target else {
                        return Err("comptime indexing requires an array".into());
                    };
                    let length = items.len();
                    let idx = usize::try_from(n)
                        .ok()
                        .filter(|i| *i < length)
                        .ok_or_else(|| {
                            format!("comptime array index {n} out of bounds for length {length}")
                        })?;
                    target = &mut items[idx];
                }
                let Value::Array(items) = target else {
                    return Err("comptime indexing requires an array".into());
                };
                let length = items.len();
                let last = &resolved[resolved.len() - 1];
                let idx = usize::try_from(last)
                    .ok()
                    .filter(|i| *i < length)
                    .ok_or_else(|| {
                        format!("comptime array index {last} out of bounds for length {length}")
                    })?;
                items[idx] = value;
                Ok(())
            }
            _ => Err("comptime assignment needs a local or array element".into()),
        }
    }

    fn range(value: Value, ty: Type) -> Result<Value, String> {
        if let (Value::Integer(value), Type::Integer(integer)) = (&value, ty) {
            let magnitude = BigInt::from(1) << (integer.bits - u8::from(integer.signed));
            let minimum = if integer.signed {
                -&magnitude
            } else {
                BigInt::from(0)
            };
            if value < &minimum || value >= &magnitude {
                return Err(format!("comptime integer overflow for {}", integer.name()));
            }
        }
        Ok(value)
    }

    fn boolean(
        &mut self,
        value: &Expression,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<bool, String> {
        match self.expression(value, locals)? {
            Value::Bool(value) => Ok(value),
            _ => Err("comptime condition needs bool".into()),
        }
    }

    fn statements(
        &mut self,
        statements: &[S],
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Flow, String> {
        for statement in statements {
            if matches!(statement, S::VerificationBarrier(..)) {
                continue;
            }
            self.tick()?;
            let flow = match statement {
                S::Local(id, value) => {
                    let value = self.expression(value, locals)?;
                    locals.insert(*id, value);
                    Flow::Next
                }
                S::Uninitialized(_, _) | S::VerificationBarrier(..) => Flow::Next,
                S::Expression(value) => {
                    self.expression(value, locals)?;
                    Flow::Next
                }
                S::Return { value, cleanup, .. } => {
                    if !cleanup.normal.is_empty() || !cleanup.error.is_empty() {
                        return Err("deferred effects are unavailable in comptime".into());
                    }
                    Flow::Return(if let Some(value) = value {
                        self.expression(value, locals)?
                    } else {
                        Value::Void
                    })
                }
                S::If(condition, yes, no) => {
                    if self.boolean(condition, locals)? {
                        self.statements(yes, locals)?
                    } else {
                        self.statements(no, locals)?
                    }
                }
                S::While {
                    condition, body, ..
                } => {
                    loop {
                        if !self.boolean(condition, locals)? {
                            break;
                        }
                        match self.statements(body, locals)? {
                            Flow::Return(value) => return Ok(Flow::Return(value)),
                            Flow::Break => break,
                            _ => {}
                        }
                    }
                    Flow::Next
                }
                S::For { .. } => {
                    return Err("for loop is not eligible for scalar comptime execution".into());
                }
                S::Match { value, arms, .. } => {
                    let Value::Option(subject) = self.expression(value, locals)? else {
                        return Err(
                            "statement is not eligible for scalar comptime execution".into()
                        );
                    };
                    let mut result = Flow::Next;
                    for arm in arms {
                        let matched = match arm.tag {
                            None => true,
                            Some(0) => subject.is_none(),
                            Some(1) => subject.is_some(),
                            Some(_) => false,
                        };
                        if !matched {
                            continue;
                        }
                        if let Some(inner) = &subject {
                            for (id, field, _) in &arm.bindings {
                                if *field != 0 {
                                    return Err("invalid comptime Option binding".into());
                                }
                                locals.insert(*id, (**inner).clone());
                            }
                        }
                        if let Some(guard) = &arm.guard
                            && !self.boolean(guard, locals)?
                        {
                            continue;
                        }
                        result = self.statements(&arm.body, locals)?;
                        break;
                    }
                    result
                }
                S::Block(body) | S::Unsafe(body) => self.statements(body, locals)?,
                S::Break(None) => Flow::Break,
                S::Continue(None) => Flow::Continue,
                S::Break(Some(_)) | S::Continue(Some(_)) => {
                    return Err(
                        "labeled loop control is not eligible for scalar comptime execution".into(),
                    );
                }
            };
            if !matches!(flow, Flow::Next) {
                return Ok(flow);
            }
        }
        Ok(Flow::Next)
    }
}

//! Bounded execution of checked scalar code; no native calls or ambient inputs.
pub mod config;
use crate::arithmetic::{
    convert::{Mode, Number, Rounding},
    float::Format,
    integer::Integer,
};
use crate::check::{Expression, ExpressionKind as E, Program, Statement as S, Type};
use crate::project::Project;
use crate::syntax::Diagnostic;
use num_bigint::{BigInt, BigUint, Sign};

use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Clone)]
enum Value {
    Integer(BigInt),
    Float(Format, u64),
    Option(Option<Box<Value>>),
    Bool(bool),
    Void,
}

enum Flow {
    Next,
    Return(Value),
    Break,
    Continue,
}

struct Evaluator<'a> {
    settings: &'a config::Settings,
    program: &'a Program,
    start: Instant,
    steps: u64,
    memory_charge: u64,
    depth: usize,
}

pub fn evaluate(
    program: &mut Program,
    project: &Project,
) -> Result<(), crate::diagnostics::Failure> {
    let _phase = crate::metrics::phase("comptime");
    // Most programs use neither static initializers nor comptime.eval. Avoid
    // cloning every checked body merely to discover that the evaluator has no
    // work; the scan is read-only and observes every expression shape.
    if program.statics.is_empty()
        && !program
            .functions
            .iter()
            .any(|function| statements_contain_comptime(&function.body))
    {
        crate::metrics::count("comptime_steps", 0);
        return Ok(());
    }
    let mut evaluator = Evaluator {
        settings: &project.settings,
        program,
        start: Instant::now(),
        steps: 0,
        memory_charge: 0,
        depth: 0,
    };
    let mut bodies = Vec::new();
    for (id, function) in program.functions.iter().enumerate() {
        let mut body = function.body.clone();
        if program.statics.iter().any(|value| value.initializer == id) {
            let S::Return {
                value: Some(value), ..
            } = &mut body[0]
            else {
                unreachable!()
            };
            *value = evaluator.static_value(value).map_err(|message| {
                project.sources[function.file].diagnostic(Diagnostic::new(
                    function.offset,
                    format!("static initializer: {message}"),
                ))
            })?;
            evaluator.memory_charge = evaluator.memory_charge.saturating_add(static_size(value));
            if evaluator.memory_charge > project.settings.memory {
                return Err(project.sources[function.file].diagnostic(Diagnostic::new(
                    function.offset,
                    "static initializer exceeds comptime memory limit",
                )));
            }
        }
        evaluator
            .rewrite_statements(&mut body)
            .map_err(|(offset, message)| {
                project.sources[function.file].diagnostic(Diagnostic::new(offset, message))
            })?;
        bodies.push(body);
    }
    crate::metrics::count("comptime_steps", evaluator.steps);
    for (function, body) in program.functions.iter_mut().zip(bodies) {
        function.body = body;
    }
    Ok(())
}

fn statements_contain_comptime(statements: &[S]) -> bool {
    statements.iter().any(|statement| match statement {
        S::Local(_, value) | S::Expression(value) => expression_contains_comptime(value),
        S::Uninitialized(_, _) | S::Break | S::Continue => false,
        S::Return { value, cleanup } => {
            value.as_ref().is_some_and(expression_contains_comptime)
                || statements_contain_comptime(&cleanup.normal)
                || statements_contain_comptime(&cleanup.error)
        }
        S::If(value, yes, no) => {
            expression_contains_comptime(value)
                || statements_contain_comptime(yes)
                || statements_contain_comptime(no)
        }
        S::While(value, body) => {
            expression_contains_comptime(value) || statements_contain_comptime(body)
        }
        S::Block(body) => statements_contain_comptime(body),
        S::Match(value, arms) => {
            expression_contains_comptime(value)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(expression_contains_comptime)
                        || statements_contain_comptime(&arm.body)
                })
        }
    })
}

fn expression_contains_comptime(value: &Expression) -> bool {
    match &value.kind {
        E::Comptime(_, _) => true,
        E::Permission { value, .. }
        | E::Await(value)
        | E::BorrowView(value)
        | E::ReleaseView(value)
        | E::Not(value)
        | E::Unary(_, value)
        | E::Convert(_, _, value)
        | E::ConvertedLiteral(_, value, _)
        | E::Repeat(value, _)
        | E::Field(value, _)
        | E::Borrow(value)
        | E::Deref(value)
        | E::Discard(value)
        | E::TestExpect(value, _)
        | E::Reference(value, _) => expression_contains_comptime(value),
        E::View { data, .. } | E::OwnView { data, .. } => expression_contains_comptime(data),
        E::ClosureCall {
            environment,
            arguments,
            ..
        }
        | E::DynamicCall {
            view: environment,
            arguments,
            ..
        } => {
            expression_contains_comptime(environment)
                || arguments.iter().any(expression_contains_comptime)
        }
        E::Cpu(_, values, _)
        | E::Interior(_, values)
        | E::ScopedTasks(values)
        | E::TaskCreate(_, values)
        | E::Cancellation(_, values)
        | E::Task(_, values)
        | E::Closure(values)
        | E::Call(_, values)
        | E::Numeric(_, values)
        | E::Memory(_, values) => values.iter().any(expression_contains_comptime),
        E::Binary(_, left, right)
        | E::Assign(left, right)
        | E::Index(left, right, _)
        | E::SliceIndex(left, right) => {
            expression_contains_comptime(left) || expression_contains_comptime(right)
        }
        E::Aggregate(fields) => fields
            .iter()
            .any(|(_, value)| expression_contains_comptime(value)),
        E::Variant(_, value) => value
            .as_ref()
            .is_some_and(|value| expression_contains_comptime(value)),
        E::Try(value, _, cleanup, _) => {
            expression_contains_comptime(value) || statements_contain_comptime(cleanup)
        }
        E::FunctionPointer(_)
        | E::Bool(_)
        | E::Integer(_)
        | E::Float(_)
        | E::String(_)
        | E::Void
        | E::Local(_)
        | E::Yield
        | E::Static(_) => false,
    }
}

impl Evaluator<'_> {
    fn static_value(&mut self, value: &Expression) -> Result<Expression, String> {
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
            E::Float(bits) => E::Float(*bits),
            _ => {
                let evaluated = self.expression(value, &mut BTreeMap::new())?;
                self.static_from_value(value.ty, evaluated)?
            }
        };
        Ok(Expression { ty: value.ty, kind })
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
                        ty: payload_ty,
                        kind: E::Aggregate(vec![(
                            0,
                            Expression {
                                ty: elem_ty,
                                kind: inner_kind,
                            },
                        )]),
                    })),
                )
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

    fn rewrite_statements(&mut self, statements: &mut [S]) -> Result<(), (usize, String)> {
        for statement in statements {
            match statement {
                S::Local(_, value) | S::Expression(value) => self.rewrite(value)?,
                S::Return { value, cleanup } => {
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
                S::While(value, body) => {
                    self.rewrite(value)?;
                    self.rewrite_statements(body)?;
                }
                S::Block(body) => self.rewrite_statements(body)?,
                S::Match(value, arms) => {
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
                value.kind = match result {
                    Value::Integer(value) => E::Integer(value.to_string()),
                    Value::Float(_, bits) => E::Float(bits),
                    Value::Bool(value) => E::Bool(value),
                    Value::Option(_) | Value::Void => {
                        return Err((*offset, "comptime needs a value".into()));
                    }
                };
            }
            E::Permission { value: inner, .. }
            | E::Await(inner)
            | E::Not(inner)
            | E::Unary(_, inner)
            | E::Convert(_, _, inner)
            | E::ConvertedLiteral(_, inner, _)
            | E::Repeat(inner, _)
            | E::Field(inner, _)
            | E::Borrow(inner)
            | E::Deref(inner)
            | E::Discard(inner)
            | E::Reference(inner, _) => self.rewrite(inner)?,
            E::Binary(_, a, b) | E::Assign(a, b) | E::Index(a, b, _) | E::SliceIndex(a, b) => {
                self.rewrite(a)?;
                self.rewrite(b)?;
            }
            E::Cpu(_, args, _)
            | E::Interior(_, args)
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
            E::Variant(_, Some(inner)) => self.rewrite(inner)?,
            E::Try(inner, _, cleanup, _) => {
                self.rewrite(inner)?;
                self.rewrite_statements(cleanup)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn expression(
        &mut self,
        expression: &Expression,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        self.tick()?;
        let value = match &expression.kind {
            E::Bool(value) => Value::Bool(*value),
            E::Integer(value) => Value::Integer(value.parse().map_err(|_| "invalid comptime integer")?),
            E::Float(bits) => {
                let Type::Float(format) = expression.ty else {
                    return Err("invalid comptime float type".into());
                };
                Value::Float(format, *bits)
            }
            E::Void => Value::Void,
            E::Local(id) => locals.get(id).cloned().ok_or("comptime cannot read runtime locals")?,
            E::Comptime(inner, _) => self.expression(inner, locals)?,
            E::Not(inner) => Value::Bool(!self.boolean(inner, locals)?),
            E::Unary(operator, inner) => match self.expression(inner, locals)? {
                Value::Integer(value) => Value::Integer(match operator.as_str() {
                    "-" => -value,
                    "~" => {
                        if let Type::Integer(integer) = expression.ty
                            && !integer.signed
                        {
                            ((BigInt::from(1) << integer.bits) - 1) ^ value
                        } else {
                            !value
                        }
                    }
                    _ => return Err("unsupported comptime unary operation".into()),
                }),
                Value::Float(format, bits) if operator == "-" => {
                    Value::Float(format, bits ^ (1_u64 << (format.bits() - 1)))
                }
                _ => return Err("comptime unary operation needs a numeric value".into()),
            },
            E::Binary(operator, left, right) => {
                let operand_type = left.ty;
                let left = self.expression(left, locals)?;
                if operator == "&&" && matches!(left, Value::Bool(false)) { return Ok(Value::Bool(false)); }
                if operator == "||" && matches!(left, Value::Bool(true)) { return Ok(Value::Bool(true)); }
                let right = self.expression(right, locals)?;
                self.binary(operator, left, right, operand_type)?
            }
            E::Variant(tag, inner)
                if self.program.types.option_parts(expression.ty).is_some() =>
            {
                if *tag == 0 {
                    Value::Option(None)
                } else if *tag == 1
                    && let Some(inner) = inner
                    && let E::Aggregate(fields) = &inner.kind
                    && fields.len() == 1
                {
                    Value::Option(Some(Box::new(self.expression(&fields[0].1, locals)?)))
                } else {
                    return Err("invalid comptime Option variant".into());
                }
            }
            E::ConvertedLiteral(mode, inner, error) => {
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
                self.convert(*mode, source, *target, value)?
            }
            E::Numeric(name, args) => self.numeric(name, args, expression.ty, locals)?,
            E::Assign(place, value) => {
                let E::Local(id) = place.kind else { return Err("comptime assignment needs a scalar local".into()); };
                let value = self.expression(value, locals)?;
                locals.insert(id, value.clone());
                value
            }
            E::Call(id, args) => {
                if self.depth >= 128 { return Err("comptime call depth limit exceeded (128)".into()); }
                let function = &self.program.functions[*id];
                if function.boundary == Some(crate::syntax::Boundary::Import) { return Err("foreign calls are unavailable during comptime evaluation".into()); }
                if !is_comptime_value(&self.program.types, function.result, true)
                    || function
                        .parameters
                        .iter()
                        .any(|(_, ty)| !is_comptime_value(&self.program.types, *ty, false))
                {
                    return Err("comptime function requires scalar parameters and result".into());
                }
                let mut frame = BTreeMap::new();
                for ((id, _), arg) in function.parameters.iter().zip(args) { frame.insert(*id, self.expression(arg, locals)?); }
                self.depth += 1;
                let result = self.statements(&function.body, &mut frame);
                self.depth -= 1;
                match result? { Flow::Return(value) => value, Flow::Next if function.result == Type::Void => Value::Void, _ => return Err("comptime function did not return".into()) }
            }
            _ => return Err("operation is not eligible for comptime; native calls, memory effects and non-scalar values are unavailable".into()),
        };
        self.range(value, expression.ty)
    }

    fn range(&self, value: Value, ty: Type) -> Result<Value, String> {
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

    fn binary(
        &self,
        op: &str,
        left: Value,
        right: Value,
        operand_type: Type,
    ) -> Result<Value, String> {
        match (left, right) {
            (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(match op {
                "&&" => a && b,
                "||" => a || b,
                "==" => a == b,
                "!=" => a != b,
                _ => return Err("unsupported comptime boolean operation".into()),
            })),
            (Value::Integer(a), Value::Integer(b)) => {
                let comparison = match op {
                    "==" => Some(a == b),
                    "!=" => Some(a != b),
                    "<" => Some(a < b),
                    "<=" => Some(a <= b),
                    ">" => Some(a > b),
                    ">=" => Some(a >= b),
                    _ => None,
                };
                if let Some(value) = comparison {
                    return Ok(Value::Bool(value));
                }
                Ok(Value::Integer(match op {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    "/" | "%" if b == BigInt::from(0) => {
                        return Err("comptime division by zero".into());
                    }
                    "/" => a / b,
                    "%" => a % b,
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    "<<" | ">>" => {
                        let Type::Integer(integer) = operand_type else {
                            return Err("shift needs integer type".into());
                        };
                        let count = usize::try_from(&b)
                            .ok()
                            .filter(|n| *n < usize::from(integer.bits))
                            .ok_or("invalid comptime shift count")?;
                        if op == "<<" { a << count } else { a >> count }
                    }
                    _ => return Err("unsupported comptime integer operation".into()),
                }))
            }
            (Value::Float(Format::F32, a), Value::Float(Format::F32, b)) => {
                let a = f32::from_bits(a as u32);
                let b = f32::from_bits(b as u32);
                Ok(match op {
                    "==" => Value::Bool(a == b),
                    "!=" => Value::Bool(a != b),
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Float(Format::F32, u64::from((a + b).to_bits())),
                    "-" => Value::Float(Format::F32, u64::from((a - b).to_bits())),
                    "*" => Value::Float(Format::F32, u64::from((a * b).to_bits())),
                    "/" => Value::Float(Format::F32, u64::from((a / b).to_bits())),
                    _ => return Err("unsupported comptime float operation".into()),
                })
            }
            (Value::Float(Format::F64, a), Value::Float(Format::F64, b)) => {
                let a = f64::from_bits(a);
                let b = f64::from_bits(b);
                Ok(match op {
                    "==" => Value::Bool(a == b),
                    "!=" => Value::Bool(a != b),
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Float(Format::F64, (a + b).to_bits()),
                    "-" => Value::Float(Format::F64, (a - b).to_bits()),
                    "*" => Value::Float(Format::F64, (a * b).to_bits()),
                    "/" => Value::Float(Format::F64, (a / b).to_bits()),
                    _ => return Err("unsupported comptime float operation".into()),
                })
            }
            _ => Err("comptime operand types do not match".into()),
        }
    }

    fn numeric(
        &mut self,
        name: &str,
        args: &[Expression],
        result_ty: Type,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.expression(arg, locals)?);
        }
        match name {
            "to_bits" => match values.as_slice() {
                [Value::Float(_, bits)] => Ok(Value::Integer(BigInt::from(*bits))),
                _ => Err("to_bits requires a float operand".into()),
            },
            "from_bits" => match (result_ty, values.as_slice()) {
                (Type::Float(format), [Value::Integer(bits)]) => {
                    let bits = u64::try_from(bits)
                        .map_err(|_| "from_bits requires an unsigned integer".to_string())?;
                    Ok(Value::Float(format, bits))
                }
                _ => Err("from_bits requires an integer bit pattern".into()),
            },
            "is_nan" | "is_inf" | "signbit" => match values.as_slice() {
                [Value::Float(format, bits)] => {
                    let frac_bits = format.fraction_bits();
                    let exp_mask = (1_u64 << (format.bits() - 1 - frac_bits)) - 1;
                    let exp = (bits >> frac_bits) & exp_mask;
                    let frac = bits & ((1_u64 << frac_bits) - 1);
                    let flag = match name {
                        "is_nan" => exp == exp_mask && frac != 0,
                        "is_inf" => exp == exp_mask && frac == 0,
                        _ => (bits >> (format.bits() - 1)) != 0,
                    };
                    Ok(Value::Bool(flag))
                }
                _ => Err("float classification requires a float operand".into()),
            },
            "fma" => match values.as_slice() {
                [
                    Value::Float(Format::F32, a),
                    Value::Float(Format::F32, b),
                    Value::Float(Format::F32, c),
                ] => {
                    let result = f32::from_bits(*a as u32)
                        .mul_add(f32::from_bits(*b as u32), f32::from_bits(*c as u32));
                    Ok(Value::Float(Format::F32, u64::from(result.to_bits())))
                }
                [
                    Value::Float(Format::F64, a),
                    Value::Float(Format::F64, b),
                    Value::Float(Format::F64, c),
                ] => {
                    let result = f64::from_bits(*a).mul_add(f64::from_bits(*b), f64::from_bits(*c));
                    Ok(Value::Float(Format::F64, result.to_bits()))
                }
                _ => Err("fma requires matching float operands".into()),
            },
            "is_ok" => match values.as_slice() {
                [Value::Option(value)] => Ok(Value::Bool(value.is_some())),
                _ => Err("is_ok requires an Option numeric value".into()),
            },
            "value_or" => match values.as_slice() {
                [Value::Option(value), fallback] => Ok(value
                    .as_ref()
                    .map_or_else(|| fallback.clone(), |value| (**value).clone())),
                _ => Err("value_or requires an Option numeric value".into()),
            },
            _ => {
                let (mode, op) = name
                    .split_once('_')
                    .ok_or_else(|| "unsupported comptime numeric primitive".to_string())?;
                let Type::Integer(integer) = args[0].ty else {
                    return Err("comptime numeric operation requires integer operands".into());
                };
                let Value::Integer(a) = &values[0] else {
                    return Err("comptime numeric operation requires integer operands".into());
                };
                let b = match values.get(1) {
                    Some(Value::Integer(b)) => Some(b),
                    Some(_) => {
                        return Err("comptime numeric operation requires integer operands".into());
                    }
                    None => None,
                };
                let (min, max) = integer_bounds(integer);
                // Error codes match src/runtime/integer.c: 0 ok, 1 overflow, 2 div-by-zero, 3 shift.
                let (raw, error) = match op {
                    "add" => {
                        let raw = a + b.unwrap();
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "sub" => {
                        let raw = a - b.unwrap();
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "mul" => {
                        let raw = a * b.unwrap();
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "div" => {
                        let b = b.unwrap();
                        if b.sign() == Sign::NoSign {
                            (BigInt::from(0), 2)
                        } else {
                            let raw = a / b;
                            let overflow = raw < min || raw > max;
                            (raw, u8::from(overflow))
                        }
                    }
                    "rem" => {
                        let b = b.unwrap();
                        if b.sign() == Sign::NoSign {
                            (BigInt::from(0), 2)
                        } else {
                            (a % b, 0)
                        }
                    }
                    "neg" => {
                        let raw = -a;
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "shl" => {
                        let b = b.unwrap();
                        if let Ok(shift) = usize::try_from(b)
                            && shift < usize::from(integer.bits)
                        {
                            let raw = a << shift;
                            let overflow = raw < min || raw > max;
                            (raw, u8::from(overflow))
                        } else {
                            (BigInt::from(0), 3)
                        }
                    }
                    "shr" => {
                        let b = b.unwrap();
                        if let Ok(shift) = usize::try_from(b)
                            && shift < usize::from(integer.bits)
                        {
                            (a >> shift, 0)
                        } else {
                            (BigInt::from(0), 3)
                        }
                    }
                    _ => return Err("unsupported comptime numeric primitive".into()),
                };
                match mode {
                    "checked" => {
                        let wrapped = wrap_integer(&raw, integer);
                        Ok(Value::Option(if error == 0 {
                            Some(Box::new(Value::Integer(wrapped)))
                        } else {
                            None
                        }))
                    }
                    "wrapping" | "saturating" => {
                        if error == 2 {
                            return Err("comptime division by zero".into());
                        }
                        if error == 3 {
                            return Err("invalid comptime shift count".into());
                        }
                        let result = if mode == "wrapping" {
                            wrap_integer(&raw, integer)
                        } else if raw < min {
                            min
                        } else if raw > max {
                            max
                        } else {
                            raw
                        };
                        Ok(Value::Integer(result))
                    }
                    _ => Err("unsupported comptime numeric mode".into()),
                }
            }
        }
    }

    fn convert(
        &self,
        mode: Mode,
        source: Number,
        target: Number,
        value: Value,
    ) -> Result<Value, String> {
        #[derive(Clone, Copy)]
        enum Special {
            Inf,
            Nan,
        }
        let (negative, magnitude, exponent, special) = match (source, value) {
            (Number::Integer(_), Value::Integer(n)) => {
                (n.sign() == Sign::Minus, n.magnitude().clone(), 0_i64, None)
            }
            (Number::Float(format), Value::Float(_, bits)) => {
                let frac_bits = format.fraction_bits();
                let bias = format.exponent_bias();
                let total_bits = format.bits();
                let exp_mask = (1_u64 << (total_bits - 1 - frac_bits)) - 1;
                let sign = (bits >> (total_bits - 1)) != 0;
                let exp_bits = (bits >> frac_bits) & exp_mask;
                let sig_bits = bits & ((1_u64 << frac_bits) - 1);
                if exp_bits == exp_mask {
                    (
                        sign,
                        BigUint::default(),
                        0,
                        Some(if sig_bits == 0 {
                            Special::Inf
                        } else {
                            Special::Nan
                        }),
                    )
                } else {
                    let significand = if exp_bits != 0 {
                        sig_bits | (1_u64 << frac_bits)
                    } else {
                        sig_bits
                    };
                    let exp = (if exp_bits == 0 { 1 } else { exp_bits as i64 })
                        - bias
                        - i64::from(frac_bits);
                    (sign, BigUint::from(significand), exp, None)
                }
            }
            _ => return Err("comptime conversion source mismatch".into()),
        };

        let rounding = if let Mode::Round(rounding) = mode {
            rounding
        } else {
            Rounding::NearestEven
        };
        let exact = matches!(mode, Mode::Exact | Mode::Assert);

        let (result, error) = match target {
            Number::Integer(integer) => {
                if special.is_some() {
                    (Value::Integer(BigInt::from(0)), true)
                } else if magnitude == BigUint::default() {
                    (Value::Integer(BigInt::from(0)), false)
                } else {
                    let (scaled, inexact, overflow_shift) = if exponent >= 0 {
                        if magnitude.bits() as i64 + exponent > 128 {
                            (BigUint::default(), false, true)
                        } else {
                            (&magnitude << exponent as usize, false, false)
                        }
                    } else {
                        let (rounded, inexact) =
                            round_shift(&magnitude, (-exponent) as u64, negative, rounding);
                        (rounded, inexact, false)
                    };
                    let limit = if integer.signed {
                        if negative {
                            BigUint::from(1_u8) << usize::from(integer.bits - 1)
                        } else {
                            (BigUint::from(1_u8) << usize::from(integer.bits - 1)) - 1_u8
                        }
                    } else {
                        (BigUint::from(1_u8) << usize::from(integer.bits)) - 1_u8
                    };
                    let error = overflow_shift
                        || (mode != Mode::Truncate
                            && ((exact && inexact)
                                || (negative && !integer.signed && scaled != BigUint::default())
                                || scaled > limit));
                    let signed_val = BigInt::from_biguint(
                        if negative { Sign::Minus } else { Sign::Plus },
                        scaled,
                    );
                    (Value::Integer(wrap_integer(&signed_val, integer)), error)
                }
            }
            Number::Float(format) => {
                let frac = i64::from(format.fraction_bits());
                let bias = format.exponent_bias();
                let sign_bit = if negative {
                    1_u64 << (format.bits() - 1)
                } else {
                    0
                };
                let infinity = ((bias * 2 + 1) as u64) << frac;
                let (bits, error) = if let Some(sp) = special {
                    match sp {
                        Special::Inf => (sign_bit | infinity, false),
                        Special::Nan => (sign_bit | infinity | (1_u64 << (frac - 1)), exact),
                    }
                } else if magnitude == BigUint::default() {
                    (sign_bit, false)
                } else {
                    let significant = magnitude.bits() as i64;
                    let mut highest = significant - 1 + exponent;
                    let mut scale = highest.max(1 - bias) - frac;
                    let shift = scale - exponent;
                    let (mut rounded, inexact) = if shift > 0 {
                        round_shift(&magnitude, shift as u64, negative, rounding)
                    } else {
                        (&magnitude << (-shift) as usize, false)
                    };
                    if rounded.bits() > (frac + 1) as u64 {
                        rounded >>= 1_usize;
                        scale += 1;
                    }
                    highest = scale + frac;
                    if highest > bias {
                        let to_infinity = rounding == Rounding::NearestEven
                            || (rounding == Rounding::TowardPositive && !negative)
                            || (rounding == Rounding::TowardNegative && negative);
                        (
                            sign_bit | if to_infinity { infinity } else { infinity - 1 },
                            exact,
                        )
                    } else {
                        let sig = rounded.to_u64_digits().first().copied().unwrap_or(0);
                        let exp_bits = if sig >= (1_u64 << frac) {
                            ((highest + bias) as u64) << frac
                        } else {
                            0
                        };
                        (
                            sign_bit | exp_bits | (sig & ((1_u64 << frac) - 1)),
                            exact && inexact,
                        )
                    }
                };
                (Value::Float(format, bits), error)
            }
        };

        if mode.checked() {
            Ok(Value::Option(if error {
                None
            } else {
                Some(Box::new(result))
            }))
        } else if mode == Mode::Assert && error {
            Err("comptime numeric conversion failed".into())
        } else {
            Ok(result)
        }
    }

    fn statements(
        &mut self,
        statements: &[S],
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Flow, String> {
        for statement in statements {
            self.tick()?;
            let flow = match statement {
                S::Local(id, value) => {
                    let value = self.expression(value, locals)?;
                    locals.insert(*id, value);
                    Flow::Next
                }
                S::Uninitialized(_, _) => Flow::Next,
                S::Expression(value) => {
                    self.expression(value, locals)?;
                    Flow::Next
                }
                S::Return { value, cleanup } => {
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
                S::While(condition, body) => {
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
                S::Match(value, arms) => {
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
                S::Block(body) => self.statements(body, locals)?,
                S::Break => Flow::Break,
                S::Continue => Flow::Continue,
            };
            if !matches!(flow, Flow::Next) {
                return Ok(flow);
            }
        }
        Ok(Flow::Next)
    }
}

// Charge for expanded C data, not just the compact repeat expression. This
// bounds nested repeats before the emitter materializes their initializer text.
fn static_size(value: &Expression) -> u64 {
    let children = match &value.kind {
        E::Aggregate(fields) => fields.iter().fold(0_u64, |sum, (_, value)| {
            sum.saturating_add(static_size(value))
        }),
        E::Repeat(value, count) => static_size(value).saturating_mul(*count as u64),
        E::Variant(_, Some(value)) => static_size(value),
        E::Interior(_, args) => static_size(&args[0]),
        _ => 0,
    };
    128_u64.saturating_add(children)
}

fn integer_bounds(integer: Integer) -> (BigInt, BigInt) {
    let magnitude = BigInt::from(1) << usize::from(integer.bits - u8::from(integer.signed));
    if integer.signed {
        (-&magnitude, magnitude - 1)
    } else {
        (BigInt::from(0), magnitude - 1)
    }
}

fn wrap_integer(raw: &BigInt, integer: Integer) -> BigInt {
    let modulus = BigInt::from(1_u8) << usize::from(integer.bits);
    let bits = ((raw % &modulus) + &modulus) % &modulus;
    if integer.signed {
        let sign = BigInt::from(1_u8) << usize::from(integer.bits - 1);
        if bits >= sign { bits - modulus } else { bits }
    } else {
        bits
    }
}

fn round_shift(
    magnitude: &BigUint,
    shift: u64,
    negative: bool,
    rounding: Rounding,
) -> (BigUint, bool) {
    if shift == 0 {
        return (magnitude.clone(), false);
    }
    if shift > magnitude.bits() {
        let inexact = *magnitude != BigUint::default();
        let increment = inexact
            && match rounding {
                Rounding::TowardPositive => !negative,
                Rounding::TowardNegative => negative,
                Rounding::TowardZero | Rounding::NearestEven => false,
            };
        return (BigUint::from(u8::from(increment)), inexact);
    }
    let shift = shift as usize;
    let mut quotient = magnitude >> shift;
    let mask = (BigUint::from(1_u8) << shift) - 1_u8;
    let remainder = magnitude & mask;
    let inexact = remainder != BigUint::default();
    let increment = inexact
        && match rounding {
            Rounding::TowardZero => false,
            Rounding::TowardPositive => !negative,
            Rounding::TowardNegative => negative,
            Rounding::NearestEven => {
                let half = BigUint::from(1_u8) << (shift - 1);
                let cmp = remainder.cmp(&half);
                cmp.is_gt() || (cmp.is_eq() && quotient.bit(0))
            }
        };
    if increment {
        quotient += 1_u8;
    }
    (quotient, inexact)
}

fn is_comptime_value(types: &crate::aggregate::Types, ty: Type, allow_void: bool) -> bool {
    (allow_void && ty == Type::Void)
        || matches!(ty, Type::Bool | Type::Integer(_) | Type::Float(_))
        || types
            .option_parts(ty)
            .is_some_and(|inner| matches!(inner, Type::Bool | Type::Integer(_) | Type::Float(_)))
}

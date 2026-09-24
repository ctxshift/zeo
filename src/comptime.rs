//! Bounded execution of checked scalar code; no native calls or ambient inputs.
pub mod config;
use crate::check::{Expression, ExpressionKind as E, Program, Statement as S, Type};
use crate::project::Project;
use crate::syntax::Diagnostic;
use num_bigint::BigInt;

use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Clone)]
enum Value {
    Integer(BigInt),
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
            _ => match self.expression(value, &mut BTreeMap::new())? {
                Value::Integer(value) => E::Integer(value.to_string()),
                Value::Bool(value) => E::Bool(value),
                Value::Void => return Err("static storage requires a value".into()),
            },
        };
        Ok(Expression { ty: value.ty, kind })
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
                    Value::Bool(value) => E::Bool(value),
                    Value::Void => return Err((*offset, "comptime needs a value".into())),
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
            E::Void => Value::Void,
            E::Local(id) => locals.get(id).cloned().ok_or("comptime cannot read runtime locals")?,
            E::Comptime(inner, _) => self.expression(inner, locals)?,
            E::Not(inner) => Value::Bool(!self.boolean(inner, locals)?),
            E::Unary(operator, inner) => {
                let Value::Integer(value) = self.expression(inner, locals)? else { return Err("comptime unary operation needs an integer".into()); };
                                Value::Integer(match operator.as_str() {
                    "-" => -value,
                    "~" => if let Type::Integer(integer) = expression.ty && !integer.signed { ((BigInt::from(1) << integer.bits) - 1) ^ value } else { !value },
                    _ => return Err("unsupported comptime unary operation".into()),
                })
            }
            E::Binary(operator, left, right) => {
                let operand_type = left.ty;
                let left = self.expression(left, locals)?;
                if operator == "&&" && matches!(left, Value::Bool(false)) { return Ok(Value::Bool(false)); }
                if operator == "||" && matches!(left, Value::Bool(true)) { return Ok(Value::Bool(true)); }
                let right = self.expression(right, locals)?;
                self.binary(operator, left, right, operand_type)?
            }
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
                if !matches!(function.result, Type::Bool | Type::Integer(_) | Type::Void) || function.parameters.iter().any(|(_, ty)| !matches!(ty, Type::Bool | Type::Integer(_))) {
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
            _ => Err("comptime operand types do not match".into()),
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
                S::Block(body) => self.statements(body, locals)?,
                S::Break => Flow::Break,
                S::Continue => Flow::Continue,
                _ => return Err("statement is not eligible for scalar comptime execution".into()),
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

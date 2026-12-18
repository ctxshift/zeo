//! Bounded execution of checked scalar code; no native calls or ambient inputs.
pub mod config;
mod eval;
mod numeric;

use crate::Instant;
use crate::arithmetic::float::Format;
use crate::check::{Expression, ExpressionKind as E, Program, Statement as S, Type};
use crate::project::Project;
use crate::syntax::Diagnostic;
use num_bigint::BigInt;

#[derive(Clone)]
pub(super) enum Value {
    Integer(BigInt),
    Float(Format, u64),
    Option(Option<Box<Value>>),
    Bool(bool),
    FunctionPointer(usize),
    PointerSentinel(u64),
    Array(Vec<Value>),
    Void,
}

pub(super) enum Flow {
    Next,
    Return(Value),
    Break,
    Continue,
}

pub(super) struct Evaluator<'a> {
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
        S::Uninitialized(_, _) | S::Break(_) | S::Continue(_) | S::VerificationBarrier(..) => false,
        S::Return { value, cleanup, .. } => {
            value.as_ref().is_some_and(expression_contains_comptime)
                || statements_contain_comptime(&cleanup.normal)
                || statements_contain_comptime(&cleanup.error)
        }
        S::If(value, yes, no) => {
            expression_contains_comptime(value)
                || statements_contain_comptime(yes)
                || statements_contain_comptime(no)
        }
        S::While {
            condition, body, ..
        } => expression_contains_comptime(condition) || statements_contain_comptime(body),
        S::For {
            start, end, body, ..
        } => {
            expression_contains_comptime(start)
                || expression_contains_comptime(end)
                || statements_contain_comptime(body)
        }
        S::Block(body) | S::Unsafe(body) => statements_contain_comptime(body),
        S::Match { value, arms, .. } => {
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
        | E::ConvertedLiteral(_, value, _, _)
        | E::Repeat(value, _)
        | E::Field(value, _)
        | E::Borrow(value)
        | E::BorrowTemp(value)
        | E::OrderTest(_, value)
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
        }
        | E::CallbackCall {
            callee: environment,
            arguments,
        } => {
            expression_contains_comptime(environment)
                || arguments.iter().any(expression_contains_comptime)
        }
        E::Cpu(_, values, _)
        | E::Interior(_, values)
        | E::Sync(_, values)
        | E::HostOs(_, values)
        | E::Net(_, values)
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
        | E::CompoundAssign(_, left, right)
        | E::Index(left, right, _)
        | E::SliceIndex(left, right)
        | E::RawPtrIndex(left, right) => {
            expression_contains_comptime(left) || expression_contains_comptime(right)
        }
        E::Aggregate(fields) => fields
            .iter()
            .any(|(_, value)| expression_contains_comptime(value)),
        E::Variant(_, value) => value
            .as_ref()
            .is_some_and(|value| expression_contains_comptime(value)),
        E::If {
            condition, yes, no, ..
        } => {
            expression_contains_comptime(condition)
                || statements_contain_comptime(&yes.statements)
                || yes
                    .tail
                    .as_deref()
                    .is_some_and(expression_contains_comptime)
                || statements_contain_comptime(&yes.cleanup)
                || statements_contain_comptime(&no.statements)
                || no.tail.as_deref().is_some_and(expression_contains_comptime)
                || statements_contain_comptime(&no.cleanup)
        }
        E::Match { value, arms, .. } => {
            expression_contains_comptime(value)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(expression_contains_comptime)
                        || statements_contain_comptime(&arm.body)
                        || arm
                            .tail
                            .as_deref()
                            .is_some_and(expression_contains_comptime)
                        || statements_contain_comptime(&arm.cleanup)
                })
        }
        E::Try(value, _, cleanup, _) => {
            expression_contains_comptime(value) || statements_contain_comptime(cleanup)
        }
        E::FunctionPointer(_)
        | E::PointerSentinel(_)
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

// Charge for expanded C data, not just the compact repeat expression. This
// bounds nested repeats before the emitter materializes their initializer text.
fn static_size(value: &Expression) -> u64 {
    let children = match &value.kind {
        E::Aggregate(fields) => fields.iter().fold(0_u64, |sum, (_, value)| {
            sum.saturating_add(static_size(value))
        }),
        E::Repeat(value, count) => {
            if *count == 0 || crate::statics::is_all_zero(value) {
                0
            } else {
                static_size(value).saturating_mul(*count as u64)
            }
        }
        E::Variant(_, Some(value)) => static_size(value),
        E::Interior(_, args) => static_size(&args[0]),
        _ => 0,
    };
    128_u64.saturating_add(children)
}

pub(crate) fn is_comptime_value(
    types: &crate::aggregate::Types,
    ty: Type,
    allow_void: bool,
) -> bool {
    if allow_void && ty == Type::Void {
        return true;
    }
    if is_comptime_eval_type(types, ty) {
        return true;
    }
    types.option_parts(ty).is_some_and(|inner| {
        matches!(inner, Type::Bool | Type::Integer(_) | Type::Float(_))
            || matches!(inner, Type::Aggregate(key) if matches!(types.get(key), crate::aggregate::Shape::Callback { .. }))
    })
}

pub(crate) fn is_comptime_eval_type(types: &crate::aggregate::Types, ty: Type) -> bool {
    if matches!(ty, Type::Bool | Type::Integer(_) | Type::Float(_)) {
        return true;
    }
    let Type::Aggregate(key) = ty else {
        return false;
    };
    match types.get(key) {
        crate::aggregate::Shape::Callback { .. }
        | crate::aggregate::Shape::Memory(crate::memory::Kind::RawPointer) => true,
        crate::aggregate::Shape::Array { element, .. } => is_comptime_eval_type(types, *element),
        _ => false,
    }
}

use super::{E, Expression, S};
use crate::check::Arm;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Use {
    Value,
    Assign,
    Address,
    Dereference,
}

pub(super) fn without_reference(mut expression: &Expression) -> &Expression {
    while let E::Reference(inner, _) = &expression.kind {
        expression = inner;
    }
    expression
}

pub(super) fn statements(body: &[S], visit: &mut impl FnMut(&Expression, Use)) -> usize {
    let body = S::reachable_prefix(body);
    let mut size = body.len();
    for stmt in body {
        size += match stmt {
            S::Block(body) | S::Unsafe(body) => statements(body, visit),
            S::Expression(e) | S::Local(_, e) => expression(e, Use::Value, visit),
            S::Return { value, cleanup, .. } => {
                value
                    .iter()
                    .map(|e| expression(e, Use::Value, visit))
                    .sum::<usize>()
                    + statements(&cleanup.normal, visit)
                    + statements(&cleanup.error, visit)
            }
            S::If(test, yes, no) => {
                expression(test, Use::Value, visit) + statements(yes, visit) + statements(no, visit)
            }
            S::While {
                condition, body, ..
            } => expression(condition, Use::Value, visit) + statements(body, visit),
            S::For {
                start, end, body, ..
            } => {
                expression(start, Use::Value, visit)
                    + expression(end, Use::Value, visit)
                    + statements(body, visit)
            }
            S::Match { value, arms, .. } => {
                expression(value, Use::Value, visit) + match_arms(arms, visit)
            }
            S::Uninitialized(..) | S::Break(_) | S::Continue(_) | S::VerificationBarrier(..) => 0,
        };
    }
    size
}

fn match_arms(arms: &[Arm], visit: &mut impl FnMut(&Expression, Use)) -> usize {
    arms.iter()
        .map(|arm| {
            1 + arm.bindings.len()
                + statements(&arm.body, visit)
                + statements(&arm.cleanup, visit)
                + arm
                    .guard
                    .iter()
                    .chain(arm.tail.as_deref())
                    .map(|e| expression(e, Use::Value, visit))
                    .sum::<usize>()
        })
        .sum()
}

fn expression(e: &Expression, usage: Use, visit: &mut impl FnMut(&Expression, Use)) -> usize {
    visit(e, usage);
    let mut value = |e: &Expression| expression(e, Use::Value, visit);
    1 + match &e.kind {
        E::Sync(crate::sync::Operation::GuardGet | crate::sync::Operation::GuardGetMut, args)
            if usage != Use::Address
                && args.len() == 1
                && matches!(without_reference(&args[0]).kind, E::Local(_)) =>
        {
            expression(&args[0], Use::Dereference, visit)
        }
        E::Call(_, args)
        | E::Numeric(_, args)
        | E::Memory(_, args)
        | E::Interior(_, args)
        | E::Cpu(_, args, _)
        | E::Sync(_, args)
        | E::Net(_, args)
        | E::TaskCreate(_, args)
        | E::Task(_, args)
        | E::Cancellation(_, args)
        | E::ScopedTasks(args)
        | E::Closure(args)
        | E::HostOs(_, args) => args.iter().map(value).sum(),
        E::CallbackCall { callee, arguments }
        | E::ClosureCall {
            environment: callee,
            arguments,
            ..
        }
        | E::DynamicCall {
            view: callee,
            arguments,
            ..
        } => value(callee) + arguments.iter().map(value).sum::<usize>(),
        E::Assign(place, rhs) | E::CompoundAssign(_, place, rhs) => {
            value(rhs) + expression(place, Use::Assign, visit)
        }
        E::Binary(_, left, right) | E::SliceIndex(left, right) | E::RawPtrIndex(left, right) => {
            value(left) + value(right)
        }
        E::Aggregate(fields) => fields.iter().map(|(_, e)| value(e)).sum(),
        E::Deref(base)
            if usage != Use::Address && matches!(without_reference(base).kind, E::Local(_)) =>
        {
            expression(base, Use::Dereference, visit)
        }
        E::Borrow(place) | E::Field(place, _) => expression(place, Use::Address, visit),
        E::Index(place, index, _) => value(index) + expression(place, Use::Address, visit),
        E::Reference(inner, _) => expression(inner, usage, visit),
        E::Permission { value: inner, .. }
        | E::View { data: inner, .. }
        | E::OwnView { data: inner, .. }
        | E::BorrowView(inner)
        | E::ReleaseView(inner)
        | E::Await(inner)
        | E::Comptime(inner, _)
        | E::Unary(_, inner)
        | E::Not(inner)
        | E::TestExpect(inner, _)
        | E::Convert(_, _, inner)
        | E::ConvertedLiteral(_, inner, _, _)
        | E::Repeat(inner, _)
        | E::BorrowTemp(inner)
        | E::OrderTest(_, inner)
        | E::Deref(inner)
        | E::Discard(inner) => value(inner),
        E::Variant(_, payload) => payload.as_deref().map_or(0, value),
        E::Try(inner, _, cleanup, _) => value(inner) + statements(cleanup, visit),
        E::If {
            condition, yes, no, ..
        } => {
            value(condition)
                + [yes, no]
                    .into_iter()
                    .map(|block| {
                        block
                            .tail
                            .as_deref()
                            .map_or(0, |e| expression(e, Use::Value, visit))
                            + statements(&block.statements, visit)
                            + statements(&block.cleanup, visit)
                    })
                    .sum::<usize>()
        }
        E::Match {
            value: inner, arms, ..
        } => value(inner) + match_arms(arms, visit),
        E::Static(_)
        | E::Yield
        | E::FunctionPointer(_)
        | E::PointerSentinel(_)
        | E::Bool(_)
        | E::Integer(_)
        | E::Float(_)
        | E::String(_)
        | E::Void
        | E::Local(_) => 0,
    }
}

//! Locate unresolved calls left by generic rewriting in abstract comptime branches.
use crate::syntax::{Arm, Block, Expression, ExpressionKind as E, Statement as S};

pub(super) fn block_has_deferred_specialization(block: &Block) -> bool {
    statements_have_deferred_specialization(&block.statements)
        || block
            .tail
            .as_deref()
            .is_some_and(expr_has_deferred_specialization)
}

pub(super) fn statements_have_deferred_specialization(statements: &[S]) -> bool {
    statements.iter().any(|statement| match statement {
        S::Local { value, .. } | S::Return(_, value) => {
            value.as_ref().is_some_and(expr_has_deferred_specialization)
        }
        S::TailReturn(_, value) | S::Expression(value) => expr_has_deferred_specialization(value),
        S::If {
            condition, yes, no, ..
        } => {
            expr_has_deferred_specialization(condition)
                || statements_have_deferred_specialization(yes)
                || statements_have_deferred_specialization(no)
        }
        S::While(_, condition, body) => {
            expr_has_deferred_specialization(condition)
                || statements_have_deferred_specialization(body)
        }
        S::For {
            start, end, body, ..
        } => {
            expr_has_deferred_specialization(start)
                || expr_has_deferred_specialization(end)
                || statements_have_deferred_specialization(body)
        }
        S::Block(body) | S::Unsafe(body) | S::Defer { body, .. } => {
            statements_have_deferred_specialization(body)
        }
        S::Match { value, arms, .. } => {
            expr_has_deferred_specialization(value)
                || arms.iter().any(arm_has_deferred_specialization)
        }
        S::Break(..) | S::Continue(..) => false,
    })
}

fn arm_has_deferred_specialization(arm: &Arm) -> bool {
    arm.guard
        .as_ref()
        .is_some_and(expr_has_deferred_specialization)
        || statements_have_deferred_specialization(&arm.body)
        || arm
            .tail
            .as_deref()
            .is_some_and(expr_has_deferred_specialization)
}

fn expr_has_deferred_specialization(expression: &Expression) -> bool {
    match &expression.kind {
        E::Specialize(..) => true,
        E::Literal | E::Name | E::Type(_) | E::Void => false,
        E::Not(inner)
        | E::Unary(inner)
        | E::Repeat(inner, _)
        | E::Field(inner, _)
        | E::Borrow { inner, .. }
        | E::Deref(inner)
        | E::Try(inner)
        | E::Await(inner)
        | E::Move(inner) => expr_has_deferred_specialization(inner),
        E::Binary(left, right)
        | E::BoundCompare { left, right, .. }
        | E::Assign(left, right)
        | E::CompoundAssign(left, right)
        | E::Index(left, right) => {
            expr_has_deferred_specialization(left) || expr_has_deferred_specialization(right)
        }
        E::Call(callee, args) => {
            expr_has_deferred_specialization(callee)
                || args.iter().any(expr_has_deferred_specialization)
        }
        E::Record(_, fields) => fields
            .iter()
            .any(|(_, value)| expr_has_deferred_specialization(value)),
        E::TupleRecord(_, values) | E::Tuple(values) | E::Array(values) => {
            values.iter().any(expr_has_deferred_specialization)
        }
        E::If {
            condition, yes, no, ..
        } => {
            expr_has_deferred_specialization(condition)
                || block_has_deferred_specialization(yes)
                || block_has_deferred_specialization(no)
        }
        E::Match { value, arms } => {
            expr_has_deferred_specialization(value)
                || arms.iter().any(arm_has_deferred_specialization)
        }
    }
}

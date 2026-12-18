//! Evaluate checked scalar expressions that must be known before lowering.
use super::{
    Checker, Diagnostic, Expression, ExpressionKind as E, Result, Statement, Type, syntax,
};
use crate::constants::Data;
use num_bigint::BigInt;

// The outer option identifies generated constant functions. The inner option
// is empty for an abstract declaration and contains the value after specialization.
pub(super) type AssociatedConstantValue = Option<Option<Data>>;

pub(super) enum ComptimeEval {
    Known(Data),
    Abstract,
    Invalid,
}

use ComptimeEval::{Abstract, Invalid, Known};

impl Checker<'_> {
    pub(super) fn eval_comptime_expr(&self, value: &Expression) -> ComptimeEval {
        let evaluated = match &value.kind {
            E::Integer(text) => integer_data(text),
            E::Bool(value) => Known(Data::Bool(*value)),
            E::Local(id) => {
                if let Some(data) = self.constant_values.get(id) {
                    Known(data.clone())
                } else if self.abstract_comptime_locals.contains(id) {
                    Abstract
                } else {
                    Invalid
                }
            }
            E::Call(id, args) if args.is_empty() => match self.function_constants.get(*id) {
                Some(Some(Some(data))) => Known(data.clone()),
                Some(Some(None)) if self.abstract_validation => Abstract,
                _ => Invalid,
            },
            E::Comptime(inner, _) => self.eval_comptime_expr(inner),
            E::Not(inner) => unary(self.eval_comptime_expr(inner), |data| match data {
                Data::Bool(value) => Some(Data::Bool(!value)),
                _ => None,
            }),
            E::Unary(op, inner)
                if op == "-" && matches!(inner.ty, Type::Integer(integer) if integer.signed) =>
            {
                unary(self.eval_comptime_expr(inner), |data| match data {
                    Data::Integer(value) => Some(Data::Integer(-value)),
                    _ => None,
                })
            }
            E::Binary(op, left, right) => self.eval_comptime_binary(op, left, right),
            E::If {
                comptime: true,
                condition,
                yes,
                no,
                ..
            } if self.abstract_validation
                && Statement::runtime_is_empty(&yes.statements)
                && Statement::runtime_is_empty(&no.statements)
                && yes.cleanup.is_empty()
                && no.cleanup.is_empty()
                && matches!(self.eval_comptime_expr(condition), Abstract)
                && [&yes.tail, &no.tail].into_iter().all(|tail| {
                    tail.as_ref()
                        .is_some_and(|tail| !matches!(self.eval_comptime_expr(tail), Invalid))
                }) =>
            {
                Abstract
            }
            _ => Invalid,
        };
        match evaluated {
            Known(data) if !fits(value.ty, &data) => Invalid,
            value => value,
        }
    }

    fn eval_comptime_binary(
        &self,
        op: &str,
        left: &Expression,
        right: &Expression,
    ) -> ComptimeEval {
        let lhs = self.eval_comptime_expr(left);
        if matches!(
            (&lhs, op),
            (Known(Data::Bool(false)), "&&") | (Known(Data::Bool(true)), "||")
        ) {
            return lhs;
        }
        let rhs = self.eval_comptime_expr(right);
        match (lhs, rhs) {
            (Invalid, _) | (_, Invalid) => Invalid,
            (Known(lhs), Known(rhs)) => binary(lhs, rhs, op, left.ty).map_or(Invalid, Known),
            (lhs, rhs) => match op {
                "/" | "%" if is_zero(&rhs) => Invalid,
                "<<" | ">>" if matches!(&rhs, Known(Data::Integer(count)) if shift_count(count, left.ty).is_none()) => {
                    Invalid
                }
                "*" if is_zero(&lhs) || is_zero(&rhs) => Known(Data::Integer(0.into())),
                "-" if same_constant(left, right) => Known(Data::Integer(0.into())),
                "+" | "-" | "*" | "/" | "%" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&"
                | "||" | "&" | "|" | "^" | "<<" | ">>" => Abstract,
                _ => Invalid,
            },
        }
    }
}

fn unary(value: ComptimeEval, fold: impl FnOnce(Data) -> Option<Data>) -> ComptimeEval {
    match value {
        Known(data) => fold(data).map_or(Invalid, Known),
        value => value,
    }
}

fn is_zero(value: &ComptimeEval) -> bool {
    matches!(value, Known(Data::Integer(integer)) if integer == &BigInt::from(0))
}

fn same_constant(left: &Expression, right: &Expression) -> bool {
    match (&left.kind, &right.kind) {
        (E::Local(left), E::Local(right)) => left == right,
        (E::Call(left, lhs), E::Call(right, rhs)) => {
            left == right && lhs.is_empty() && rhs.is_empty()
        }
        _ => false,
    }
}

fn integer_data(text: &str) -> ComptimeEval {
    BigInt::parse_bytes(text.as_bytes(), 10).map_or(Invalid, |value| Known(Data::Integer(value)))
}

fn fits(ty: Type, data: &Data) -> bool {
    match (ty, data) {
        (Type::Bool, Data::Bool(_)) => true,
        (Type::Integer(integer), Data::Integer(number)) => {
            super::integer(&number.to_string(), 0, integer).is_ok()
        }
        _ => false,
    }
}

pub(super) fn associated_literal(function: &syntax::Function, ty: Type) -> Result<Data> {
    use syntax::ExpressionKind as S;
    fn literal(expr: &syntax::Expression) -> ComptimeEval {
        match &expr.kind {
            S::Literal => match expr.token.text.as_str() {
                "true" => Known(Data::Bool(true)),
                "false" => Known(Data::Bool(false)),
                text => integer_data(text),
            },
            S::Unary(inner) if expr.token.text == "-" => unary(literal(inner), |data| match data {
                Data::Integer(value) => Some(Data::Integer(-value)),
                _ => None,
            }),
            _ => Invalid,
        }
    }
    if let [syntax::Statement::Return(_, Some(expr))] = function.body.as_slice()
        && let Known(data) = literal(expr)
        && fits(ty, &data)
    {
        return Ok(data);
    }
    Err(Diagnostic::new(
        function.name.offset,
        "associated constant requires a literal matching its declared type",
    ))
}

fn shift_count(count: &BigInt, ty: Type) -> Option<usize> {
    let Type::Integer(integer) = ty else {
        return None;
    };
    usize::try_from(count)
        .ok()
        .filter(|count| *count < usize::from(integer.bits))
}

fn binary(left: Data, right: Data, op: &str, left_type: Type) -> Option<Data> {
    Some(match (left, right, op) {
        (Data::Bool(left), Data::Bool(right), "&&") => Data::Bool(left && right),
        (Data::Bool(left), Data::Bool(right), "||") => Data::Bool(left || right),
        (Data::Bool(left), Data::Bool(right), "==") => Data::Bool(left == right),
        (Data::Bool(left), Data::Bool(right), "!=") => Data::Bool(left != right),
        (Data::Integer(left), Data::Integer(right), "==") => Data::Bool(left == right),
        (Data::Integer(left), Data::Integer(right), "!=") => Data::Bool(left != right),
        (Data::Integer(left), Data::Integer(right), "<") => Data::Bool(left < right),
        (Data::Integer(left), Data::Integer(right), "<=") => Data::Bool(left <= right),
        (Data::Integer(left), Data::Integer(right), ">") => Data::Bool(left > right),
        (Data::Integer(left), Data::Integer(right), ">=") => Data::Bool(left >= right),
        (Data::Integer(left), Data::Integer(right), "+") => Data::Integer(left + right),
        (Data::Integer(left), Data::Integer(right), "-") => Data::Integer(left - right),
        (Data::Integer(left), Data::Integer(right), "*") => Data::Integer(left * right),
        (Data::Integer(left), Data::Integer(right), "&") => Data::Integer(left & right),
        (Data::Integer(left), Data::Integer(right), "|") => Data::Integer(left | right),
        (Data::Integer(left), Data::Integer(right), "^") => Data::Integer(left ^ right),
        (Data::Integer(left), Data::Integer(right), "<<") => {
            Data::Integer(left << shift_count(&right, left_type)?)
        }
        (Data::Integer(left), Data::Integer(right), ">>") => {
            Data::Integer(left >> shift_count(&right, left_type)?)
        }
        (Data::Integer(left), Data::Integer(right), "/") if right != BigInt::from(0) => {
            Data::Integer(left / right)
        }
        (Data::Integer(left), Data::Integer(right), "%") if right != BigInt::from(0) => {
            Data::Integer(left % right)
        }
        _ => return None,
    })
}

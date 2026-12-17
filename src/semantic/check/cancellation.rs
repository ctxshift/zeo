use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::cancellation::{Kind, Operation as Op};
impl Checker<'_> {
    pub(super) fn cancellation_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let (op, arity) = match name {
            "source" => (Op::Source, 0),
            "token" => (Op::Token, 1),
            "request" => (Op::Request, 1),
            "requested" => (Op::Requested, 1),
            "check" => (Op::Check, 1),
            "shield" => (Op::Shield, 1),
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    "unknown cancellation operation",
                ));
            }
        };
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong cancellation argument count",
            ));
        }
        let values = arguments
            .iter()
            .map(|a| self.expression(a))
            .collect::<Result<Vec<_>>>()?;
        if arity != 0 {
            let actual = values[0].ty;
            let valid = if matches!(op, Op::Token | Op::Request) {
                self.types
                    .reference_parts(actual)
                    .is_some_and(|(inner, mutable)| {
                        !mutable && self.types.cancellation_kind(inner) == Some(Kind::Source)
                    })
            } else {
                self.types.cancellation_kind(actual) == Some(Kind::Token)
            };
            if !valid {
                return Err(Diagnostic::new(
                    token.offset,
                    "cancellation operation requires a shared source reference or a token",
                ));
            }
        }
        let ty = match op {
            Op::Source => self.types.cancellation(Kind::Source),
            Op::Token | Op::Shield => self.types.cancellation(Kind::Token),
            Op::Request => Type::Void,
            Op::Requested => Type::Bool,
            Op::Check => {
                let error = self.types.cancelled();
                self.types.result(Type::Void, error, token)?
            }
        };
        let origin = values.first().and_then(|v| self.reference_origin(v));
        let value = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Cancellation(op, values),
        };
        if self.types.carries_borrow(ty) {
            Ok(self.attach_loan(value, origin.expect("checked borrowed cancellation input")))
        } else {
            Ok(value)
        }
    }
}

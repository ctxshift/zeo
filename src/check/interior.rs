use super::*;
use crate::interior::{Kind, Operation as Op};
impl Checker<'_> {
    pub(super) fn interior_operation(
        &mut self,
        kind: Kind,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if kind == Kind::Atomic && !crate::comptime::settings().atomic32 {
            return Err(Diagnostic::new(
                token.offset,
                "target does not provide declared lock-free 32-bit atomics",
            ));
        }
        let (op, arity) = match name {
            "i32" => (Op::Create(kind), 1),
            "load" if kind == Kind::Atomic => (Op::Load(kind), 1),
            "get" if kind == Kind::Cell => (Op::Load(kind), 1),
            "store" if kind == Kind::Atomic => (Op::Store(kind), 2),
            "set" if kind == Kind::Cell => (Op::Store(kind), 2),
            "wrapping_fetch_add" if kind == Kind::Atomic => (Op::WrappingFetchAdd, 2),
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    "unsupported interior-mutability operation or width; only i32 is available",
                ));
            }
        };
        if args.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong interior-mutability argument count",
            ));
        }
        let mut values = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let value = if index == 0 && !matches!(op, Op::Create(_)) {
                let value = self.expression(arg)?;
                if !self
                    .types
                    .reference_parts(value.ty)
                    .is_some_and(|(ty, mutable)| {
                        !mutable && self.types.interior_kind(ty) == Some(kind)
                    })
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "operation requires a shared reference to the matching cell",
                    ));
                }
                value
            } else {
                let value = self.expression_with(arg, Some(Type::I32))?;
                self.require(value.ty, Type::I32, arg.span())?;
                value
            };
            values.push(value);
        }
        let ty = match op {
            Op::Create(kind) => self.types.interior(kind),
            Op::Store(_) => Type::Void,
            _ => Type::I32,
        };
        Ok(Expression {
            ty,
            kind: ExpressionKind::Interior(op, values),
        })
    }
}

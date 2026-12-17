use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::interior::{AtomicKind, Kind, Operation as Op};

impl Checker<'_> {
    fn check_ordering_arg(&mut self, arg: &syntax::Expression) -> Result<Expression> {
        let ordering_ty = self.types.ordering();
        let value = self.expression_with(arg, Some(ordering_ty))?;
        self.require(value.ty, ordering_ty, arg.span())?;
        Ok(value)
    }

    pub(super) fn interior_operation(
        &mut self,
        namespace_kind: Kind,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let is_atomic = namespace_kind.is_atomic();
        if is_atomic && !self.project.settings.atomic32 && !self.project.settings.single_threaded {
            return Err(Diagnostic::new(
                token.offset,
                "target does not provide declared lock-free 32-bit atomics",
            ));
        }

        if let Some(create_kind) = match name {
            "bool" if is_atomic => Some(Kind::Atomic(AtomicKind::Bool)),
            "i32" => Some(if is_atomic {
                Kind::Atomic(AtomicKind::I32)
            } else {
                Kind::Cell
            }),
            "u32" if is_atomic => Some(Kind::Atomic(AtomicKind::U32)),
            "usize" if is_atomic => Some(Kind::Atomic(AtomicKind::Usize)),
            "i64" if is_atomic => Some(Kind::Atomic(AtomicKind::I64)),
            "u64" if is_atomic => Some(Kind::Atomic(AtomicKind::U64)),
            _ => None,
        } {
            if args.len() != 1 {
                return Err(Diagnostic::new(
                    token.offset,
                    "wrong interior-mutability argument count",
                ));
            }
            let value_ty = create_kind.value_type(self.project.settings.pointer_bits);
            let value = self.expression_with(&args[0], Some(value_ty))?;
            self.require(value.ty, value_ty, args[0].span())?;
            return Ok(Expression {
                source_offset: None,
                ty: self.types.interior(create_kind),
                kind: ExpressionKind::Interior(Op::Create(create_kind), vec![value]),
            });
        }

        if args.is_empty() {
            return Err(Diagnostic::new(
                token.offset,
                "wrong interior-mutability argument count",
            ));
        }

        let target = self.expression(&args[0])?;
        let Some((inner_ty, false)) = self.types.reference_parts(target.ty) else {
            return Err(Diagnostic::new(
                token.offset,
                "operation requires a shared reference to the matching cell",
            ));
        };
        let Some(actual_kind) = self.types.interior_kind(inner_ty) else {
            return Err(Diagnostic::new(
                token.offset,
                "operation requires a shared reference to the matching cell",
            ));
        };
        if actual_kind.is_atomic() != is_atomic {
            return Err(Diagnostic::new(
                token.offset,
                "operation requires a shared reference to the matching cell",
            ));
        }

        let value_ty = actual_kind.value_type(self.project.settings.pointer_bits);
        let mut values = vec![target];

        match (name, actual_kind) {
            ("load", Kind::Atomic(_)) => {
                if !matches!(args.len(), 1 | 2) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "wrong interior-mutability argument count",
                    ));
                }
                if args.len() == 2 {
                    let order = self.check_ordering_arg(&args[1])?;
                    if matches!(order.kind, ExpressionKind::Variant(2 | 3, None)) {
                        return Err(Diagnostic::new(
                            args[1].token.offset,
                            "atomic load ordering cannot be Release or AcqRel",
                        ));
                    }
                    values.push(order);
                }
                Ok(Expression {
                    source_offset: None,
                    ty: value_ty,
                    kind: ExpressionKind::Interior(Op::Load(actual_kind), values),
                })
            }
            ("get", Kind::Cell) => {
                if args.len() != 1 {
                    return Err(Diagnostic::new(
                        token.offset,
                        "wrong interior-mutability argument count",
                    ));
                }
                Ok(Expression {
                    source_offset: None,
                    ty: value_ty,
                    kind: ExpressionKind::Interior(Op::Load(actual_kind), values),
                })
            }
            ("store", Kind::Atomic(_)) => {
                if !matches!(args.len(), 2 | 3) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "wrong interior-mutability argument count",
                    ));
                }
                let val = self.expression_with(&args[1], Some(value_ty))?;
                self.require(val.ty, value_ty, args[1].span())?;
                values.push(val);
                if args.len() == 3 {
                    let order = self.check_ordering_arg(&args[2])?;
                    if matches!(order.kind, ExpressionKind::Variant(1 | 3, None)) {
                        return Err(Diagnostic::new(
                            args[2].token.offset,
                            "atomic store ordering cannot be Acquire or AcqRel",
                        ));
                    }
                    values.push(order);
                }
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Interior(Op::Store(actual_kind), values),
                })
            }
            ("set", Kind::Cell) => {
                if args.len() != 2 {
                    return Err(Diagnostic::new(
                        token.offset,
                        "wrong interior-mutability argument count",
                    ));
                }
                let val = self.expression_with(&args[1], Some(value_ty))?;
                self.require(val.ty, value_ty, args[1].span())?;
                values.push(val);
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Interior(Op::Store(actual_kind), values),
                })
            }
            ("wrapping_fetch_add", Kind::Atomic(atomic_kind))
                if atomic_kind != AtomicKind::Bool =>
            {
                if !matches!(args.len(), 2 | 3) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "wrong interior-mutability argument count",
                    ));
                }
                let val = self.expression_with(&args[1], Some(value_ty))?;
                self.require(val.ty, value_ty, args[1].span())?;
                values.push(val);
                if args.len() == 3 {
                    let order = self.check_ordering_arg(&args[2])?;
                    values.push(order);
                }
                Ok(Expression {
                    source_offset: None,
                    ty: value_ty,
                    kind: ExpressionKind::Interior(Op::WrappingFetchAdd(atomic_kind), values),
                })
            }
            ("compare_exchange" | "compare_exchange_weak", Kind::Atomic(atomic_kind)) => {
                if !matches!(args.len(), 3 | 5) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "wrong interior-mutability argument count",
                    ));
                }
                let expected = self.expression_with(&args[1], Some(value_ty))?;
                self.require(expected.ty, value_ty, args[1].span())?;
                values.push(expected);
                let desired = self.expression_with(&args[2], Some(value_ty))?;
                self.require(desired.ty, value_ty, args[2].span())?;
                values.push(desired);
                if args.len() == 5 {
                    let success = self.check_ordering_arg(&args[3])?;
                    let failure = self.check_ordering_arg(&args[4])?;
                    if matches!(failure.kind, ExpressionKind::Variant(2 | 3, None)) {
                        return Err(Diagnostic::new(
                            args[4].token.offset,
                            "compare_exchange failure ordering cannot be Release or AcqRel",
                        ));
                    }
                    values.push(success);
                    values.push(failure);
                }
                let ty = self.types.result(value_ty, value_ty, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty,
                    kind: ExpressionKind::Interior(
                        Op::CompareExchange {
                            kind: atomic_kind,
                            weak: name == "compare_exchange_weak",
                        },
                        values,
                    ),
                })
            }
            _ => Err(Diagnostic::new(
                token.offset,
                "unsupported interior-mutability operation or width",
            )),
        }
    }
}

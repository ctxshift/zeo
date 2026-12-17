//! Trusted disjoint allocations and explicit region invalidation.
use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::memory::objects::{Kind as ObjectKind, Operation as ObjectOp};
use crate::memory::{Kind, Operation as Op};

impl Checker<'_> {
    pub(super) fn region_operation(
        &mut self,
        arena: bool,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if (arena && name == "owners")
            || (!arena
                && matches!(
                    name,
                    "storage" | "reserve_owner" | "place" | "borrow" | "take" | "cancel"
                ))
        {
            return self.region_owner_operation(name, arguments, token);
        }
        let arity = if !arena && name == "allocate" { 3 } else { 1 };
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong number of arena/region arguments",
            ));
        }
        let mut values = Vec::new();
        let (op, ty) = match (arena, name) {
            (true, "init") => {
                let value = self.expression(&arguments[0])?;
                let Some((array, true)) = self.types.reference_parts(value.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "arena.init requires an exclusive byte-array reference",
                    ));
                };
                let (byte, length) = self.array_element(array, token)?;
                let expected = Type::parse(
                    &Token {
                        text: "u8".into(),
                        ..token.clone()
                    },
                    self.project.settings.pointer_bits,
                )?;
                self.require(byte, expected, arguments[0].span())?;
                values.push(value);
                (Op::Arena(length), self.types.memory(Kind::Arena))
            }
            (true, "begin") => {
                let value = self.expression(&arguments[0])?;
                let Some((inner, true)) = self.types.reference_parts(value.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "arena.begin requires an exclusive arena reference",
                    ));
                };
                values.push(value);
                if let Some((ObjectKind::Arena, element)) = self.types.object_parts(inner) {
                    (
                        Op::Object(ObjectOp::Begin),
                        self.types.object(ObjectKind::Region, element),
                    )
                } else {
                    let expected = self.types.memory(Kind::Arena);
                    self.require(inner, expected, arguments[0].span())?;
                    (Op::RegionBegin, self.types.memory(Kind::Region))
                }
            }
            (_, "end") => {
                let value = self.expression(&arguments[0])?;
                if self.types.object_parts(value.ty).is_some_and(|(kind, _)| {
                    kind == if arena {
                        ObjectKind::Arena
                    } else {
                        ObjectKind::Region
                    }
                }) {
                    return Ok(Expression {
                        source_offset: None,
                        ty: Type::Void,
                        kind: ExpressionKind::Memory(Op::Object(ObjectOp::End), vec![value]),
                    });
                }
                if self.types.memory_kind(value.ty)
                    != Some(if arena { Kind::Arena } else { Kind::Region })
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "end requires the corresponding arena or region owner",
                    ));
                }
                values.push(value);
                (if arena { Op::End } else { Op::RegionEnd }, Type::Void)
            }
            (false, "reset") => {
                let value = self.expression(&arguments[0])?;
                let Some((inner, true)) = self.types.reference_parts(value.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "region.reset requires an exclusive region reference",
                    ));
                };
                values.push(value);
                if self
                    .types
                    .object_parts(inner)
                    .is_some_and(|(kind, _)| kind == ObjectKind::Region)
                {
                    (Op::Object(ObjectOp::Reset), Type::Void)
                } else {
                    let expected = self.types.memory(Kind::Region);
                    self.require(inner, expected, arguments[0].span())?;
                    (Op::RegionReset, Type::Void)
                }
            }
            (false, "allocate") => {
                values.push(self.memory_reference(&arguments[0], Kind::Region, false)?);
                values.push(self.memory_number(&arguments[1], "usize")?);
                values.push(self.memory_number(&arguments[2], "u8")?);
                let slice = self.types.memory(Kind::SliceMut);
                let error = self.types.allocation_error();
                (Op::RegionAllocate, self.types.result(slice, error, token)?)
            }
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    "unknown arena or region operation",
                ));
            }
        };
        Ok(self.region_value(op, values, ty))
    }

    pub(super) fn region_value(&mut self, op: Op, values: Vec<Expression>, ty: Type) -> Expression {
        let loan = if self.types.carries_borrow(ty) {
            let mut source = self
                .reference_origin(&values[0])
                .expect("region source capability");
            if matches!(op, Op::RegionAllocate | Op::Object(ObjectOp::Reserve)) {
                for origin in &mut source.origins {
                    origin.region_slot = Some(self.next_loan);
                    origin.shared = false;
                    origin.path = Some(Vec::new());
                    origin.opaque = true;
                }
            }
            if matches!(
                op,
                Op::Object(ObjectOp::Borrow)
                    | Op::Vector(crate::memory::objects::VectorOperation::Get { .. })
                    | Op::Map(crate::memory::objects::MapOperation::Get { .. })
            ) {
                // The referenced object lives behind the handle; its fields
                // are not projections of the handle's own representation.
                for origin in &mut source.origins {
                    origin.opaque = true;
                }
            }
            Some(self.combine_loans(
                vec![source],
                !matches!(
                    op,
                    Op::Object(ObjectOp::Borrow)
                        | Op::Vector(
                            crate::memory::objects::VectorOperation::Heap(_)
                                | crate::memory::objects::VectorOperation::Get {
                                    mutable: false,
                                    ..
                                }
                        )
                        | Op::Map(crate::memory::objects::MapOperation::Get { mutable: false, .. })
                ),
            ))
        } else {
            None
        };
        let value = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Memory(op, values),
        };
        if let Some(loan) = loan {
            self.attach_loan(value, loan)
        } else {
            value
        }
    }
}

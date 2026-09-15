//! Trusted disjoint allocations and explicit region invalidation.
use super::*;
use crate::memory::{Kind, Operation as Op};

impl Checker<'_> {
    pub(super) fn region_operation(
        &mut self,
        arena: bool,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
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
                let expected = Type::parse(&Token {
                    text: "u8".into(),
                    ..token.clone()
                })?;
                self.require(byte, expected, arguments[0].span())?;
                values.push(value);
                (Op::Arena(length), self.types.memory(Kind::Arena))
            }
            (true, "begin") => {
                values.push(self.memory_reference(&arguments[0], Kind::Arena, true)?);
                (Op::RegionBegin, self.types.memory(Kind::Region))
            }
            (_, "end") => {
                let value = self.expression(&arguments[0])?;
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
                values.push(self.memory_reference(&arguments[0], Kind::Region, true)?);
                (Op::RegionReset, Type::Void)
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
        let loan = if self.types.carries_borrow(ty) {
            let mut source = self
                .reference_origin(&values[0])
                .expect("region source capability");
            if matches!(op, Op::RegionAllocate) {
                for origin in &mut source.origins {
                    origin.region_slot = Some(self.next_loan);
                    origin.path = Some(Vec::new());
                    origin.opaque = true;
                }
            }
            Some(self.combine_loans(vec![source], true))
        } else {
            None
        };
        let value = Expression {
            ty,
            kind: ExpressionKind::Memory(op, values),
        };
        Ok(if let Some(loan) = loan {
            self.attach_loan(value, loan)
        } else {
            value
        })
    }
}

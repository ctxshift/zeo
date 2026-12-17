//! Owner handles transfer resource obligations independently of storage reset.
use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::memory::{
    Operation as MemoryOp,
    objects::{Kind, Operation as Op},
};

impl Checker<'_> {
    pub(super) fn region_owner_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let arity = if name == "place" { 2 } else { 1 };
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong number of owner-region arguments",
            ));
        }
        if name == "storage" {
            if !matches!(arguments[0].kind, syntax::ExpressionKind::Name) {
                return Err(Diagnostic::new(
                    token.offset,
                    "region.storage requires a resource type name",
                ));
            }
            let element = self
                .types
                .named(self.project, self.file, &arguments[0].token)?;
            self.types.owner_element(element, token)?;
            let ty = self.types.object(Kind::Storage, element);
            return Ok(Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Memory(MemoryOp::Object(Op::Storage), Vec::new()),
            });
        }
        let first = self.expression(&arguments[0])?;
        let mut values = vec![first];
        let (op, ty) = if name == "owners" {
            let Some((array, true)) = self.types.reference_parts(values[0].ty) else {
                return Err(Diagnostic::new(
                    token.offset,
                    "arena.owners requires an exclusive owner-storage array reference",
                ));
            };
            let (slot, length) = self.array_element(array, token)?;
            let Some((Kind::Storage, element)) = self.types.object_parts(slot) else {
                return Err(Diagnostic::new(
                    token.offset,
                    "arena.owners requires an OwnerStorage array",
                ));
            };
            (Op::Arena(length), self.types.object(Kind::Arena, element))
        } else {
            let (kind, element) = if matches!(name, "reserve_owner" | "borrow") {
                let Some((inner, false)) = self.types.reference_parts(values[0].ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "operation requires a shared owner-region capability reference",
                    ));
                };
                self.types.object_parts(inner)
            } else {
                self.types.object_parts(values[0].ty)
            }
            .ok_or_else(|| {
                Diagnostic::new(
                    token.offset,
                    "operation requires a typed owner-region capability",
                )
            })?;
            match (name, kind) {
                ("reserve_owner", Kind::Region) => {
                    let slot = self.types.object(Kind::Vacant, element);
                    let error = self.types.allocation_error();
                    (Op::Reserve, self.types.result(slot, error, token)?)
                }
                ("place", Kind::Vacant) => {
                    let owner = self.expression_with(&arguments[1], Some(element))?;
                    self.require(owner.ty, element, arguments[1].span())?;
                    values.push(owner);
                    (Op::Place, self.types.object(Kind::Owner, element))
                }
                ("borrow", Kind::Owner) => {
                    (Op::Borrow, self.types.reference(element, false, token)?)
                }
                ("take", Kind::Owner) => (Op::Take, element),
                ("cancel", Kind::Vacant) => (Op::Cancel, Type::Void),
                _ => {
                    return Err(Diagnostic::new(
                        token.offset,
                        "operation does not accept this owner-region capability",
                    ));
                }
            }
        };
        Ok(self.region_value(MemoryOp::Object(op), values, ty))
    }
}

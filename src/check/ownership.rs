//! Explicit owner transfer and trusted cleanup assertions.
use super::*;

#[derive(Clone)]
pub(super) struct Move {
    pub binding: Binding,
    pub path: Vec<usize>,
    pub offset: usize,
}

impl Checker<'_> {
    pub(super) fn check_moved(
        &self,
        binding: Binding,
        path: &[usize],
        offset: usize,
    ) -> Result<()> {
        if !self.validating_deferred && self.flow.is_moved(binding.id, path, binding.ty, self.types)
        {
            return Err(Diagnostic::new(offset, "use of a moved value or field")
                .local(binding.offset, "storage declared here"));
        }
        Ok(())
    }

    pub(super) fn move_value(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let Place {
            expression,
            binding,
            path,
            dynamic,
        } = self.place(value)?;
        if dynamic {
            return Err(Diagnostic::new(
                value.token.offset,
                "move requires a statically known field or index",
            ));
        }
        if !self.validating_deferred && !self.flow.contains(binding.id, &path) {
            return Err(Diagnostic::new(
                value.token.offset,
                "cannot move an uninitialized value or field",
            ));
        }
        self.check_moved(binding, &path, value.token.offset)?;
        if !self.types.owns_resources(expression.ty) {
            self.flow.handle_result(binding.id, &path);
            return Ok(expression);
        }
        if self
            .borrowed
            .values()
            .any(|origin| origin.root == binding.id)
        {
            return Err(Diagnostic::new(
                value.token.offset,
                "cannot move or release an owner while borrowed",
            ));
        }
        let mut ty = binding.ty;
        for field in &path {
            if self.types.is_resource(ty) {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "designated resource must be transferred whole; use a non-resource aggregate for partial field moves",
                ));
            }
            ty = self.types.child(ty, *field);
        }
        let transfer = Move {
            binding,
            path: path.clone(),
            offset: value.token.offset,
        };
        if self.validating_deferred {
            self.deferred_moves.push(transfer.clone());
        }
        if !self.in_deferred {
            self.check_reserved_move(&transfer)?;
        }
        self.flow.move_out(binding.id, &path);
        Ok(expression)
    }

    pub(super) fn ownership_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if !matches!(name, "leak" | "assume_released") || arguments.len() != 1 {
            return Err(Diagnostic::new(
                token.offset,
                "expected ownership.leak(owner) or ownership.assume_released(owner)",
            ));
        }
        if name == "assume_released" && self.unsafe_depth == 0 {
            return Err(Diagnostic::new(
                token.offset,
                "ownership.assume_released requires an unsafe block and an audited release contract",
            ));
        }
        let value = self.expression(&arguments[0])?;
        if !self.types.owns_resources(value.ty) {
            return Err(Diagnostic::new(
                token.offset,
                "ownership operation requires a resource-owning value",
            ));
        }
        Ok(Expression {
            ty: Type::Void,
            kind: ExpressionKind::Discard(Box::new(value)),
        })
    }
}

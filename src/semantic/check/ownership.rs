//! Explicit owner transfer and trusted cleanup assertions.
use super::{
    Binding, Checker, Diagnostic, Expression, ExpressionKind, Place, Result, Token, Type, borrow,
    syntax,
};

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
        if (!self.validating_deferred || self.is_deferred_local(binding.id))
            && self.flow.is_moved(binding.id, path, binding.ty, self.types)
        {
            return Err(Diagnostic::new(offset, "use of a moved value or field")
                .local(binding.offset, "storage declared here"));
        }
        Ok(())
    }

    pub(super) fn move_value(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let place = self.place(value)?;
        self.check_place_read(&place, value.token.offset)?;
        let exclusive = self.types.exclusive_reference(place.expression.ty);
        if !self.types.noncopy(place.expression.ty) {
            self.handle_result_read(&place);
            return Ok(place.expression);
        }
        if exclusive {
            let loan = self
                .reference_origin(&place.expression)
                .expect("exclusive reference origin");
            self.check_access(
                &loan.origins,
                Some(&loan),
                borrow::Access::Write,
                value.token.offset,
            )?;
        }
        if place.borrowed.is_some() {
            return Err(Diagnostic::new(
                value.token.offset,
                "cannot move a non-copy value out of borrowed storage",
            ));
        }
        if self.static_index(place.binding.id).is_some() {
            return Err(Diagnostic::new(
                value.token.offset,
                "cannot move a non-copy value out of static storage",
            ));
        }
        let origins = self.place_origins(&place);
        self.check_access(
            &origins,
            place.borrowed.as_ref(),
            borrow::Access::Write,
            value.token.offset,
        )?;
        self.record_loop_access(
            &origins,
            borrow::Access::Write,
            place.borrowed.is_some().then_some(place.binding.id),
            value.token.offset,
        );
        let Place {
            expression,
            binding,
            path,
            dynamic,
            ..
        } = place;
        if dynamic {
            return Err(Diagnostic::new(
                value.token.offset,
                "move requires a statically known field or index",
            ));
        }
        if (!self.validating_deferred || self.is_deferred_local(binding.id))
            && !self.flow.contains(binding.id, &path)
        {
            return Err(Diagnostic::new(
                value.token.offset,
                "cannot move an uninitialized value or field",
            ));
        }
        self.check_moved(binding, &path, value.token.offset)?;
        let mut ty = binding.ty;
        for field in &path {
            if self.types.is_resource(ty)
                && !self.types.resource_record_file(ty).is_some_and(|owner| {
                    self.project.sources[owner].module == self.project.sources[self.file].module
                })
            {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "designated resource must be transferred whole; use a non-resource aggregate for partial field moves",
                ));
            }
            ty = self.types.child(ty, *field);
        }
        if !self.types.owns_resources(expression.ty) {
            self.flow.move_out(binding.id, &path);
            return Ok(expression);
        }
        let transfer = Move {
            binding,
            path: path.clone(),
            offset: value.token.offset,
        };
        if self.validating_deferred && !self.is_deferred_local(binding.id) {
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
        if self.types.completion_obligation(value.ty) {
            return Err(Diagnostic::new(
                token.offset,
                "started tasks must complete; leaking or asserting release cannot discharge completion",
            ));
        }
        if !self.types.owns_resources(value.ty) {
            return Err(Diagnostic::new(
                token.offset,
                "ownership operation requires a resource-owning value",
            ));
        }
        Ok(Expression {
            source_offset: None,
            ty: Type::Void,
            kind: ExpressionKind::Discard(Box::new(value)),
        })
    }
}

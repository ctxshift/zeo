use super::{Closure, Failure, LocalBorrow};
use crate::aggregate::Shape;
use crate::check::{Expression, ExpressionKind as E, Type};

fn without_loan(mut value: &Expression) -> &Expression {
    while let E::Reference(inner, _) = &value.kind {
        if inner.ty != value.ty {
            break;
        }
        value = inner;
    }
    value
}

impl Closure<'_> {
    pub(super) fn reference_parts(&self, ty: Type) -> Option<(Type, bool)> {
        match self.shape(ty)? {
            Shape::Reference { inner, mutable } => Some((*inner, *mutable)),
            _ => None,
        }
    }

    pub(in super::super) fn local_borrow(
        &self,
        function: usize,
        binding: usize,
    ) -> Option<LocalBorrow> {
        self.local_borrows.get(&function)?.get(&binding).copied()
    }

    pub(in super::super) fn borrowed_owner(&self, function: usize, id: usize) -> bool {
        self.borrowed_owners
            .get(&function)
            .is_some_and(|ids| ids.contains(&id))
    }

    pub(super) fn resolve_borrow(
        &self,
        function: usize,
        value: &Expression,
    ) -> Option<LocalBorrow> {
        let E::Local(id) = without_loan(value).kind else {
            return None;
        };
        self.local_borrow(function, id)
    }

    pub(super) fn borrow_binding(
        &mut self,
        binding: usize,
        value: &Expression,
    ) -> Result<(), Failure> {
        let index = *self.active_calls.last().expect("current function");
        let (inner, exclusive) = self.reference_parts(value.ty).expect("reference binding");
        let scalar = |ty| matches!(ty, Type::Bool | Type::Integer(_));
        if !scalar(inner) && !self.array_parts(inner).is_some_and(|(ty, _)| scalar(ty)) {
            return Err(self.error("local borrows require a scalar or fixed scalar array owner"));
        }
        self.visit_type(inner)?;
        let (owner, from) = match &without_loan(value).kind {
            E::Borrow(base) if base.ty == inner => {
                let E::Local(owner) = base.kind else {
                    return Err(self.error("local borrows require a named owned binding"));
                };
                (owner, None)
            }
            _ => {
                let loan = self.resolve_borrow(index, value).filter(|loan| loan.exclusive == exclusive)
                    .ok_or_else(|| self.error("expected a direct borrow of a named owner or a transfer of a local borrow"))?;
                // Zeo requires a checked move for a non-Copy exclusive reference.
                (loan.owner, Some(loan.binding))
            }
        };
        self.borrowed_owners.entry(index).or_default().insert(owner);
        let loan = LocalBorrow {
            binding,
            owner,
            exclusive,
            from,
        };
        if self
            .local_borrows
            .entry(index)
            .or_default()
            .insert(binding, loan)
            .is_some()
        {
            return Err(self.error("duplicate checked local borrow binding"));
        }
        Ok(())
    }

    pub(in super::super) fn place(
        &self,
        function: usize,
        expression: &Expression,
    ) -> Option<(usize, Vec<usize>)> {
        match &expression.kind {
            E::Local(id) => Some((*id, Vec::new())),
            E::Field(base, field) => {
                let (id, mut path) = self.place(function, base)?;
                path.push(*field);
                Some((id, path))
            }
            E::Deref(reference) => {
                let loan = self.resolve_borrow(function, reference)?;
                Some((loan.owner, Vec::new()))
            }
            _ => None,
        }
    }
}

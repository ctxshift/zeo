//! Borrow origins, alias conflicts, and signature-based returned references.
use super::borrow_scopes::access_conflicts_with_origin;
use super::{
    Binding, Checker, Diagnostic, Expression, ExpressionKind, Place, Result, Token, Type,
    lifetimes, liveness, syntax,
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Root {
    Local(usize),
    Parameter(usize),
    Static(usize),
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Origin {
    pub root: Root,
    pub path: Option<Vec<usize>>,
    pub opaque: bool,
    /// A trusted disjoint allocation within a region session. Ordinary
    /// session borrows refer to its metadata; writes invalidate every slot.
    pub region_slot: Option<usize>,
    /// Preserve shared captures when a compound value also owns an exclusive loan.
    pub shared: bool,
}

#[derive(Clone)]
pub(super) struct Loan {
    pub id: usize,
    pub origins: Vec<Origin>,
    pub mutable: bool,
    pub ancestors: BTreeSet<usize>,
}

impl Loan {
    pub fn project(&mut self, field: Option<usize>) {
        for origin in &mut self.origins {
            if origin.opaque {
                continue;
            }
            match (&mut origin.path, field) {
                (Some(path), Some(field)) => path.push(field),
                _ => origin.path = None,
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Access {
    Read,
    Write,
}

#[derive(Clone)]
pub(super) struct LoopAccess {
    pub origins: Vec<Origin>,
    pub access: Access,
    pub through_binding: Option<usize>,
    pub offset: usize,
}

#[derive(Clone)]
pub(super) struct TargetRead {
    pub origin: Origin,
    pub binding: Option<(Binding, Vec<usize>)>,
    pub through: Option<Loan>,
    pub protect: bool,
}

impl Checker<'_> {
    pub(super) fn bindings_for_names(&self, names: &liveness::Names) -> BTreeSet<usize> {
        names
            .iter()
            .filter_map(|name| {
                self.scopes
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(name))
                    .map(|binding| binding.id)
            })
            .collect()
    }

    pub(super) fn activate_borrows(&mut self, names: &liveness::Names) {
        self.active_bindings = self.bindings_for_names(names);
        self.active_bindings
            .extend(self.pinned_bindings.iter().copied());
        for deferred in self.cleanups.iter().flatten() {
            self.active_bindings
                .extend(deferred.live_bindings.iter().copied());
        }
    }

    pub(super) fn binding_by_id(&self, id: usize) -> Option<Binding> {
        self.scopes
            .iter()
            .flat_map(|scope| scope.values())
            .find(|binding| binding.id == id)
            .copied()
            .or_else(|| {
                self.static_index(id)
                    .and_then(|index| self.static_binding(index))
            })
    }

    pub(super) fn new_loan(
        &mut self,
        mut origins: Vec<Origin>,
        mutable: bool,
        ancestors: BTreeSet<usize>,
    ) -> Loan {
        for origin in &mut origins {
            origin.shared = !mutable;
        }
        self.loan_with_origins(origins, mutable, ancestors)
    }

    fn loan_with_origins(
        &mut self,
        origins: Vec<Origin>,
        mutable: bool,
        ancestors: BTreeSet<usize>,
    ) -> Loan {
        let id = self.next_loan;
        self.next_loan += 1;
        Loan {
            id,
            origins,
            mutable,
            ancestors,
        }
    }

    fn returned_loan(
        &mut self,
        ty: Type,
        origins: BTreeSet<Origin>,
        ancestors: BTreeSet<usize>,
    ) -> Loan {
        let preserve_exclusive =
            self.types.exclusive_reference(ty) || self.types.owns_borrowed_resource(ty);
        self.loan_for_returned_origins(origins, preserve_exclusive, ancestors)
    }

    pub(super) fn loan_for_returned_origins(
        &mut self,
        origins: BTreeSet<Origin>,
        preserve_exclusive: bool,
        ancestors: BTreeSet<usize>,
    ) -> Loan {
        let mut origins: Vec<_> = origins.into_iter().collect();
        if preserve_exclusive {
            origins.sort_unstable_by(|a, b| {
                (&a.root, &a.path, a.opaque, a.region_slot, a.shared).cmp(&(
                    &b.root,
                    &b.path,
                    b.opaque,
                    b.region_slot,
                    b.shared,
                ))
            });
            origins.dedup_by(|right, left| {
                left.root == right.root
                    && left.path == right.path
                    && left.opaque == right.opaque
                    && left.region_slot == right.region_slot
            });
            let mutable = origins.iter().any(|origin| !origin.shared);
            self.loan_with_origins(origins, mutable, ancestors)
        } else {
            self.new_loan(origins, false, ancestors)
        }
    }

    pub(super) fn reference_origin(&self, value: &Expression) -> Option<Loan> {
        match &value.kind {
            ExpressionKind::Reference(_, id) => self.loans.get(id).cloned(),
            ExpressionKind::Local(id) => self.borrowed.get(id).cloned(),
            ExpressionKind::Deref(inner)
            | ExpressionKind::Field(inner, _)
            | ExpressionKind::Index(inner, _, _)
            | ExpressionKind::Repeat(inner, _) => self.reference_origin(inner),
            _ => None,
        }
    }

    pub(super) fn attach_loan(&mut self, expression: Expression, loan: Loan) -> Expression {
        let id = loan.id;
        self.loans.insert(id, loan);
        Expression {
            ty: expression.ty,
            kind: ExpressionKind::Reference(Box::new(expression), id),
        }
    }

    pub(super) fn reference_value(&mut self, expression: Expression) -> Result<Expression> {
        if !self.types.carries_borrow(expression.ty)
            || matches!(expression.kind, ExpressionKind::Reference(_, _))
        {
            return Ok(expression);
        }
        let loan = match &expression.kind {
            ExpressionKind::String(_) => self.new_loan(Vec::new(), false, BTreeSet::new()),
            ExpressionKind::Local(id) => self
                .borrowed
                .get(id)
                .cloned()
                .ok_or_else(|| Diagnostic::new(0, "reference has no valid origin"))?,
            ExpressionKind::Call(id, arguments) => {
                let signature = self
                    .signatures
                    .values()
                    .find(|signature| signature.id == *id)
                    .unwrap();
                let mut origins = BTreeSet::new();
                let mut ancestors = BTreeSet::new();
                for index in &signature.lifetimes.return_sources {
                    let loan = self
                        .reference_origin(&arguments[*index])
                        .expect("checked reference argument");
                    // The signature identifies source lifetimes, not the
                    // callee's field/index projection within each source.
                    origins.extend(loan.origins.into_iter().map(|mut origin| {
                        origin.opaque = true;
                        origin
                    }));
                    ancestors.insert(loan.id);
                    ancestors.extend(loan.ancestors);
                }
                self.returned_loan(expression.ty, origins, ancestors)
            }
            ExpressionKind::DynamicCall { view, .. } => {
                let mut origins = BTreeSet::new();
                let mut ancestors = BTreeSet::new();
                if let Some(loan) = self.reference_origin(view) {
                    origins.extend(loan.origins.into_iter().map(|mut origin| {
                        origin.opaque = true;
                        origin
                    }));
                    ancestors.insert(loan.id);
                    ancestors.extend(loan.ancestors);
                }
                self.returned_loan(expression.ty, origins, ancestors)
            }
            ExpressionKind::Aggregate(values) => {
                let loans = values
                    .iter()
                    .filter_map(|(_, value)| self.reference_origin(value))
                    .collect();
                self.combine_loans(loans, self.types.exclusive_reference(expression.ty))
            }
            ExpressionKind::Variant(_, payload) => {
                let loans = payload
                    .iter()
                    .filter_map(|value| self.reference_origin(value))
                    .collect();
                self.combine_loans(loans, self.types.exclusive_reference(expression.ty))
            }
            ExpressionKind::If { yes, no, .. } => {
                let mut loans = Vec::new();
                if let Some(tail) = &yes.tail
                    && let Some(loan) = self.reference_origin(tail)
                {
                    loans.push(loan);
                }
                if let Some(tail) = &no.tail
                    && let Some(loan) = self.reference_origin(tail)
                {
                    loans.push(loan);
                }
                self.combine_loans(loans, self.types.exclusive_reference(expression.ty))
            }
            ExpressionKind::Match { arms, .. } => {
                let loans = arms
                    .iter()
                    .filter_map(|arm| arm.tail.as_deref())
                    .filter_map(|tail| self.reference_origin(tail))
                    .collect();
                self.combine_loans(loans, self.types.exclusive_reference(expression.ty))
            }
            ExpressionKind::Deref(inner)
            | ExpressionKind::Try(inner, _, _, _)
            | ExpressionKind::Field(inner, _)
            | ExpressionKind::Index(inner, _, _)
            | ExpressionKind::Repeat(inner, _) => self
                .reference_origin(inner)
                .ok_or_else(|| Diagnostic::new(0, "memory value has no valid source capability"))?,
            _ => {
                return Err(Diagnostic::new(
                    0,
                    "unsupported reference-producing expression",
                ));
            }
        };
        Ok(self.attach_loan(expression, loan))
    }

    pub(super) fn combine_loans(&mut self, loans: Vec<Loan>, mutable: bool) -> Loan {
        let mutable = mutable || loans.iter().any(|loan| loan.mutable);
        let mut origins = BTreeSet::new();
        let mut ancestors = BTreeSet::new();
        for loan in loans {
            origins.extend(loan.origins);
            ancestors.insert(loan.id);
            ancestors.extend(loan.ancestors);
        }
        self.loan_with_origins(origins.into_iter().collect(), mutable, ancestors)
    }

    pub(super) fn place_origins(&self, place: &Place) -> Vec<Origin> {
        place.borrowed.as_ref().map_or_else(
            || {
                vec![Origin {
                    root: self
                        .static_index(place.binding.id)
                        .map_or(Root::Local(place.binding.id), Root::Static),
                    path: (!place.dynamic).then(|| place.path.clone()),
                    opaque: false,
                    region_slot: None,
                    shared: false,
                }]
            },
            |loan| loan.origins.clone(),
        )
    }

    pub(super) fn check_access(
        &self,
        origins: &[Origin],
        through: Option<&Loan>,
        access: Access,
        offset: usize,
    ) -> Result<()> {
        let active = self
            .borrowed
            .iter()
            .filter(|(id, _)| {
                self.binding_by_id(**id).is_some_and(|binding| {
                    self.flow.has_owner(binding.id, &[], binding.ty, self.types)
                        || (self.active_bindings.contains(id)
                            && !self.flow.is_moved(binding.id, &[], binding.ty, self.types))
                })
            })
            .map(|(_, loan)| loan);
        for loan in active
            .chain(self.temporary_loans.iter())
            .chain(self.protected_loans.iter())
        {
            if self.validating_deferred
                && self.deferred_loan_start.is_none_or(|start| loan.id < start)
            {
                continue;
            }
            if through
                .is_some_and(|parent| parent.id == loan.id || parent.ancestors.contains(&loan.id))
            {
                continue;
            }
            if origins.iter().any(|origin| {
                loan.origins.iter().any(|other| {
                    (matches!(access, Access::Write) || !other.shared)
                        && access_conflicts_with_origin(origin, other, access)
                })
            }) {
                return Err(Diagnostic::new(
                    offset,
                    "access conflicts with a live borrow",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_place_read(&self, place: &Place, offset: usize) -> Result<()> {
        for origin in self.place_origins(place) {
            if let Root::Local(id) = origin.root {
                let binding = self
                    .binding_by_id(id)
                    .ok_or_else(|| Diagnostic::new(offset, "borrow outlives its local storage"))?;
                let path = origin.path.as_deref().unwrap_or(&[]);
                if (!self.validating_deferred || self.is_deferred_local(id))
                    && !self.flow.contains(id, path)
                {
                    return Err(Diagnostic::new(
                        offset,
                        "read or borrow of an uninitialized value or field",
                    )
                    .local(binding.offset, "storage declared here"));
                }
                self.check_moved(binding, path, offset)?;
            }
        }
        self.check_access(
            &self.place_origins(place),
            place.borrowed.as_ref(),
            Access::Read,
            offset,
        )
    }

    pub(super) fn handle_result_read(&mut self, place: &Place) {
        if !self.types.contains_result(place.expression.ty) {
            return;
        }
        let origins = self.place_origins(place);
        if let [
            Origin {
                root: Root::Local(id),
                path: Some(path),
                opaque: false,
                ..
            },
        ] = origins.as_slice()
        {
            self.flow.handle_result(*id, path);
        }
    }

    pub(super) fn borrow_place(
        &mut self,
        value: &syntax::Expression,
        mutable: bool,
        token: &Token,
    ) -> Result<Expression> {
        let mut place = self.place(value)?;
        if self.types.memory_kind(place.expression.ty) == Some(crate::memory::Kind::SliceMut)
            && place.borrowed.is_none()
        {
            place.borrowed = self.borrowed.get(&place.binding.id).cloned();
        }
        if self.packed_projection(&place.expression) {
            return Err(Diagnostic::new(
                token.offset,
                "packed fields may be copied by value but cannot form aligned references",
            ));
        }
        self.check_place_read(&place, token.offset)?;
        if mutable
            && !place
                .borrowed
                .as_ref()
                .map_or(place.binding.mutable, |loan| loan.mutable)
        {
            return Err(Diagnostic::new(
                token.offset,
                "exclusive borrowing requires mutable storage or an exclusive parent reference",
            ));
        }
        let origins = self.place_origins(&place);
        let through_binding = place
            .borrowed
            .is_some()
            .then(|| Self::holder_binding(&place.expression))
            .flatten();
        let access = if mutable { Access::Write } else { Access::Read };
        self.check_access(&origins, place.borrowed.as_ref(), access, token.offset)?;
        self.record_loop_access(&origins, access, through_binding, token.offset);
        let mut ancestors = BTreeSet::new();
        if let Some(parent) = &place.borrowed {
            ancestors.insert(parent.id);
            ancestors.extend(parent.ancestors.iter().copied());
        }
        let loan = self.new_loan(origins, mutable, ancestors);
        let ty = self.types.reference(place.expression.ty, mutable, token)?;
        Ok(self.attach_loan(
            Expression {
                ty,
                kind: ExpressionKind::Borrow(Box::new(place.expression)),
            },
            loan,
        ))
    }

    pub(super) fn check_return_borrow(&self, value: &Expression, offset: usize) -> Result<()> {
        if !self.types.carries_borrow(value.ty) {
            return Ok(());
        }
        let loan = self
            .reference_origin(value)
            .expect("checked returned reference");
        for origin in loan.origins {
            if !matches!(origin.root, Root::Static(_))
                && !matches!(origin.root, Root::Parameter(index) if self.lifetimes.return_sources.contains(&index))
            {
                return Err(Diagnostic::new(
                    offset,
                    "returned borrow is not justified by the function's input lifetime relationships",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_local_lifetime(
        &mut self,
        ty: &syntax::TypeExpr,
        value: &Expression,
    ) -> Result<()> {
        if let Some(lifetimes::LifetimeUse::Named(name)) =
            lifetimes::lifetime(self.project, self.file, self.types, ty)?
        {
            let sources = &self.lifetimes.named_sources[&name.text];
            let loan = self
                .reference_origin(value)
                .expect("checked reference initializer");
            if loan.origins.iter().any(|origin| {
                !matches!(origin.root, Root::Static(_))
                    && !matches!(origin.root, Root::Parameter(index) if sources.contains(&index))
            }) {
                return Err(Diagnostic::new(
                    name.offset,
                    "local initializer does not satisfy the declared lifetime relationship",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn assign_borrowed(
        &mut self,
        place: Place,
        value: &syntax::Expression,
        token: &Token,
    ) -> Result<Expression> {
        self.assign_borrowed_with_op(place, None, value, token)
    }

    pub(super) fn compound_assign_borrowed(
        &mut self,
        place: Place,
        op: &str,
        value: &syntax::Expression,
        token: &Token,
    ) -> Result<Expression> {
        self.assign_borrowed_with_op(place, Some(op), value, token)
    }

    fn assign_borrowed_with_op(
        &mut self,
        place: Place,
        op: Option<&str>,
        value: &syntax::Expression,
        token: &Token,
    ) -> Result<Expression> {
        if !place.borrowed.as_ref().unwrap().mutable {
            return Err(Diagnostic::new(
                token.offset,
                "cannot mutate through a shared reference",
            ));
        }
        self.check_place_read(&place, token.offset)?;
        let origins = self.place_origins(&place);
        let through_binding = place
            .borrowed
            .is_some()
            .then(|| Self::holder_binding(&place.expression))
            .flatten();
        self.check_access(
            &origins,
            place.borrowed.as_ref(),
            Access::Write,
            token.offset,
        )?;
        self.record_loop_access(&origins, Access::Write, through_binding, token.offset);
        if self.types.owns_resources(place.expression.ty)
            || self.types.contains_result(place.expression.ty)
            || self.types.carries_borrow(place.expression.ty)
        {
            return Err(Diagnostic::new(
                token.offset,
                "borrowed assignment requires a plain value; resolve ownership and reference replacement explicitly",
            ));
        }
        let target_reads = self.target_reads(&place);
        let protected_depth = self.protected_loans.len();
        let protected_loan = self.new_loan(origins.clone(), false, BTreeSet::default());
        self.protected_loans.push(protected_loan);
        self.protect_target_reads(&target_reads);
        let shift = op.is_some_and(|op| matches!(op, "<<" | ">>"));
        let checked = self.expression_with(
            value,
            if shift {
                None
            } else {
                Some(place.expression.ty)
            },
        );
        self.protected_loans.truncate(protected_depth);
        let checked = checked?;
        if let Some(op) = op {
            self.check_compound_assign_operands(
                op,
                place.expression.ty,
                &checked,
                value.span(),
                token.offset,
            )?;
        } else {
            self.require(checked.ty, place.expression.ty, token.offset..token.end)?;
        }
        self.verify_target_reads(&target_reads, token.offset)?;
        self.check_place_read(&place, token.offset)?;
        self.check_access(
            &origins,
            place.borrowed.as_ref(),
            Access::Write,
            token.offset,
        )?;
        self.record_loop_access(&origins, Access::Write, through_binding, token.offset);
        Ok(Expression {
            ty: Type::Void,
            kind: if let Some(op) = op {
                ExpressionKind::CompoundAssign(
                    op.to_owned(),
                    Box::new(place.expression),
                    Box::new(checked),
                )
            } else {
                ExpressionKind::Assign(Box::new(place.expression), Box::new(checked))
            },
        })
    }
}

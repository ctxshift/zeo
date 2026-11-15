//! Borrow origins, alias conflicts, and signature-based returned references.
use super::*;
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
    /// Preserve shared captures when a compound value also owns an exclusive loan.
    pub shared: bool,
    /// A trusted disjoint allocation within a region session. Ordinary
    /// session borrows refer to its metadata; writes invalidate every slot.
    pub region_slot: Option<usize>,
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
        let id = self.next_loan;
        self.next_loan += 1;
        Loan {
            id,
            origins,
            mutable,
            ancestors,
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
                let mutable = self.types.exclusive_reference(expression.ty)
                    || self.types.owns_resources(expression.ty);
                self.new_loan(origins.into_iter().collect(), mutable, ancestors)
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
        let origins: Vec<_> = origins.into_iter().collect();
        let mut combined = self.new_loan(Vec::new(), mutable, ancestors);
        combined.origins = origins;
        combined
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
        let through_binding = place.borrowed.is_some().then_some(place.binding.id);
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
        if !place.borrowed.as_ref().unwrap().mutable {
            return Err(Diagnostic::new(
                token.offset,
                "cannot mutate through a shared reference",
            ));
        }
        self.check_place_read(&place, token.offset)?;
        let origins = self.place_origins(&place);
        let through_binding = place.borrowed.is_some().then_some(place.binding.id);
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
        let protected_depth = self.protected_loans.len();
        let protected_loan = self.new_loan(origins.clone(), false, Default::default());
        self.protected_loans.push(protected_loan);
        let value = self.expression_with(value, Some(place.expression.ty));
        self.protected_loans.truncate(protected_depth);
        let value = value?;
        self.require(value.ty, place.expression.ty, token.offset..token.end)?;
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
            kind: ExpressionKind::Assign(Box::new(place.expression), Box::new(value)),
        })
    }

    pub(super) fn record_loop_access(
        &mut self,
        origins: &[Origin],
        access: Access,
        through_binding: Option<usize>,
        offset: usize,
    ) {
        if self.validating_deferred
            || (self.loops.is_empty() && self.pending_loop_accesses.is_empty())
        {
            return;
        }
        let entry = LoopAccess {
            origins: origins.to_vec(),
            access,
            through_binding,
            offset,
        };
        for frame in &mut self.loops {
            frame.accesses.push(entry.clone());
        }
        if let Some(pending) = self.pending_loop_accesses.last_mut() {
            pending.push(entry);
        }
    }

    pub(super) fn merge_borrowed(&mut self, branches: Vec<HashMap<usize, Loan>>) {
        let mut ids = BTreeSet::new();
        for branch in &branches {
            ids.extend(branch.keys().copied());
        }
        let mut merged = HashMap::new();
        for id in ids {
            if self.binding_by_id(id).is_none() {
                continue;
            }
            let loans: Vec<_> = branches
                .iter()
                .filter_map(|branch| branch.get(&id).cloned())
                .collect();
            if loans.len() == 1 {
                merged.insert(id, loans.into_iter().next().unwrap());
            } else if !loans.is_empty() {
                let exclusive = self
                    .binding_by_id(id)
                    .is_some_and(|binding| self.types.exclusive_reference(binding.ty));
                merged.insert(id, self.combine_loans(loans, exclusive));
            }
        }
        self.borrowed = merged;
    }

    pub(super) fn check_scope_escape(&self, popped: &[Binding]) -> Result<()> {
        if popped.is_empty() {
            return Ok(());
        }
        let popped_ids: BTreeSet<usize> = popped.iter().map(|binding| binding.id).collect();
        for (holder_id, loan) in &self.borrowed {
            if popped_ids.contains(holder_id) || self.binding_by_id(*holder_id).is_none() {
                continue;
            }
            if loan
                .origins
                .iter()
                .any(|origin| matches!(origin.root, Root::Local(id) if popped_ids.contains(&id)))
            {
                let offset = self
                    .binding_by_id(*holder_id)
                    .map_or(popped[0].offset, |binding| binding.offset);
                return Err(Diagnostic::new(
                    offset,
                    "reassigned borrow cannot outlive its referent scope",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_loop_break_borrows(&self, offset: usize) -> Result<()> {
        let Some(frame) = self.loops.last() else {
            return Ok(());
        };
        for (holder_id, loan) in &self.borrowed {
            if *holder_id < frame.locals
                && loan
                    .origins
                    .iter()
                    .any(|origin| matches!(origin.root, Root::Local(id) if id >= frame.locals))
            {
                return Err(Diagnostic::new(
                    offset,
                    "reassigned borrow cannot outlive its referent scope",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_loop_borrows(&self, offset: usize) -> Result<()> {
        self.check_loop_break_borrows(offset)?;
        let Some(frame) = self.loops.last() else {
            return Ok(());
        };
        let live = self.bindings_for_names(&frame.live.on_continue);
        for (holder_id, after_loan) in &self.borrowed {
            if *holder_id >= frame.locals || !live.contains(holder_id) {
                continue;
            }
            let before_origins = frame
                .before_borrowed
                .get(holder_id)
                .map(|loan| loan.origins.as_slice())
                .unwrap_or(&[]);
            for origin in &after_loan.origins {
                let covered = before_origins.iter().any(|old| {
                    old.root == origin.root
                        && old.path == origin.path
                        && old.region_slot == origin.region_slot
                        && (!old.shared || origin.shared)
                });
                if covered {
                    continue;
                }
                for entry in &frame.accesses {
                    if entry.through_binding == Some(*holder_id) {
                        continue;
                    }
                    if entry.origins.iter().any(|req| {
                        (matches!(entry.access, Access::Write) || !origin.shared)
                            && access_conflicts_with_origin(req, origin, entry.access)
                    }) {
                        return Err(Diagnostic::new(
                            entry.offset,
                            "access conflicts with a live borrow",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

fn access_conflicts_with_origin(requested: &Origin, borrowed: &Origin, access: Access) -> bool {
    if requested.root != borrowed.root {
        return false;
    }
    match (requested.region_slot, borrowed.region_slot) {
        (Some(left), Some(right)) if left != right => return false,
        (Some(_), None) => return false,
        (None, Some(_)) => return matches!(access, Access::Write),
        _ => {}
    }
    match (&requested.path, &borrowed.path) {
        (Some(left), Some(right)) => left.starts_with(right) || right.starts_with(left),
        _ => true,
    }
}

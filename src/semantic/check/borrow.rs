//! Borrow origins, alias conflicts, and signature-based returned references.
use super::borrow_scopes::access_conflicts_with_origin;
use super::{
    Binding, Checker, Diagnostic, Expression, ExpressionKind, HashMap, Place, Result, Token, Type,
    lifetimes, liveness, syntax,
};
use crate::aggregate::Shape;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Root {
    Local(usize),
    Parameter(usize),
    Static(usize),
    Frame(usize),
    LoopPayload { loan: usize, scope: usize },
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Origin {
    pub root: Root,
    pub path: Option<Vec<usize>>,
    pub opaque: bool,
    /// A trusted disjoint allocation within a region session. Ordinary
    /// session borrows refer to its metadata; writes invalidate every slot.
    pub region_slot: Option<usize>,
    /// Disjoint split lineage from `split_at_mut`; siblings with opposite sides never overlap.
    pub split_path: Vec<(usize, bool)>,
    /// Preserve shared captures when a compound value also owns an exclusive loan.
    pub shared: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Loan {
    pub id: usize,
    pub origins: Vec<Origin>,
    pub mutable: bool,
    pub ancestors: BTreeSet<usize>,
}

impl Loan {
    pub fn descends_from(&self, id: usize) -> bool {
        self.id == id || self.ancestors.contains(&id)
    }

    pub(super) fn inherit_parent(&mut self, parent: &Self) {
        if parent.id != self.id {
            self.ancestors.insert(parent.id);
        }
        self.ancestors
            .extend(parent.ancestors.iter().copied().filter(|id| *id != self.id));
    }

    pub fn make_shared(&mut self) {
        self.mutable = false;
        for origin in &mut self.origins {
            origin.shared = true;
        }
    }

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
    pub consumed_holders: BTreeSet<usize>,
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
                (
                    &a.root,
                    &a.path,
                    a.opaque,
                    a.region_slot,
                    &a.split_path,
                    a.shared,
                )
                    .cmp(&(
                        &b.root,
                        &b.path,
                        b.opaque,
                        b.region_slot,
                        &b.split_path,
                        b.shared,
                    ))
            });
            origins.dedup_by(|right, left| {
                left.root == right.root
                    && left.path == right.path
                    && left.opaque == right.opaque
                    && left.region_slot == right.region_slot
                    && left.split_path == right.split_path
            });
            let mutable = origins.iter().any(|origin| !origin.shared);
            self.loan_with_origins(origins, mutable, ancestors)
        } else {
            self.new_loan(origins, false, ancestors)
        }
    }

    pub(super) fn payload_loan(&mut self, mut loan: Loan, ty: Type) -> Loan {
        if loan.mutable
            && !self.types.exclusive_reference(ty)
            && !self.types.owns_borrowed_resource(ty)
        {
            // Other arms can still use the original loan with exclusive access.
            loan.ancestors.insert(loan.id);
            let shared = self.new_loan(loan.origins.clone(), false, loan.ancestors.clone());
            self.record_derived_loans(shared.id, vec![loan]);
            return shared;
        }
        loan
    }

    pub(super) fn empty_payload_loan(&mut self, ty: Type) -> Loan {
        let exclusive = self.types.exclusive_reference(ty) || self.types.owns_borrowed_resource(ty);
        self.new_loan(Vec::new(), exclusive, BTreeSet::new())
    }

    pub(super) fn variant_field_loan(
        &mut self,
        expr: &Expression,
        tag: usize,
        field: usize,
        ty: Type,
    ) -> Option<Loan> {
        let parent = self.reference_origin(expr)?;
        let mut payload = self.variant_loans.get(&parent.id).map_or_else(
            || (!self.is_absent_payload_field(expr)).then(|| parent.clone()),
            |variants| variants.get(tag)?.get(field)?.clone(),
        );
        payload = self.project_loop_payload(
            expr,
            &parent,
            super::loop_payloads::ProjectionStep::Variant { tag, field },
            ty,
            payload,
        );
        let mut payload = payload?;
        payload.inherit_parent(&parent);
        Some(self.payload_loan(payload, ty))
    }

    fn project_loop_payload(
        &mut self,
        expr: &Expression,
        parent: &Loan,
        step: super::loop_payloads::ProjectionStep,
        ty: Type,
        mut payload: Option<Loan>,
    ) -> Option<Loan> {
        if !self.loops.is_empty() {
            let mut future = self.empty_payload_loan(ty);
            let scopes = self.record_loop_projection(expr, parent, step, future.id);
            if !scopes.is_empty() {
                if let Some(initial) = payload.take() {
                    self.copy_payload_metadata(initial.id, future.id);
                    future.inherit_parent(&initial);
                    future.origins = initial.origins;
                    future.mutable |= initial.mutable;
                } else if let Type::Aggregate(key) = ty {
                    match self.types.get(key) {
                        Shape::Enumeration { variants, .. } => {
                            self.variant_loans
                                .insert(future.id, vec![Vec::new(); variants.len()]);
                        }
                        Shape::Record { .. } | Shape::Tuple(_) => {
                            self.field_loans
                                .insert(future.id, vec![None; self.types.children(ty).0]);
                        }
                        _ => {}
                    }
                }
                // A later iteration can change both the payload and its
                // origins. Keep the initial origins and resolve the rest
                // against the loop's back edges.
                future
                    .origins
                    .extend(scopes.into_iter().map(|scope| Origin {
                        root: Root::LoopPayload {
                            loan: future.id,
                            scope,
                        },
                        path: Some(Vec::new()),
                        opaque: false,
                        region_slot: None,
                        split_path: Vec::new(),
                        shared: !future.mutable,
                    }));
                payload = Some(future);
            }
        }
        payload
    }

    fn record_variant_loans(
        &mut self,
        ty: Type,
        tag: usize,
        payload: Option<&Expression>,
        id: usize,
    ) {
        let Type::Aggregate(key) = ty else { return };
        let Shape::Enumeration { variants, .. } = self.types.get(key) else {
            return;
        };
        let mut loans = vec![Vec::new(); variants.len()];
        if let Some(payload) = payload
            && self.types.carries_borrow(payload.ty)
        {
            let Some(fields) = self
                .reference_origin(payload)
                .and_then(|loan| self.field_loans.get(&loan.id))
            else {
                return;
            };
            loans[tag].clone_from(fields);
        }
        self.variant_loans.insert(id, loans);
    }

    pub(super) fn combine_value_loans(&mut self, ty: Type, loans: Vec<Loan>) -> Loan {
        let exclusive = self.types.exclusive_reference(ty) || self.types.owns_borrowed_resource(ty);
        if let Some(first) = loans.first()
            && (!exclusive || first.mutable)
            && loans.iter().all(|loan| loan == first)
        {
            return first.clone();
        }
        let fields = self.merge_payload_loans(ty, &loans);
        let variants = self.merge_variant_loans(ty, &loans);
        let loan = self.combine_loans(loans, exclusive);
        if let Some(alternatives) = self.derived_loans.remove(&loan.id) {
            self.joined_loans.insert(loan.id, alternatives);
        }
        if let Some(fields) = fields {
            self.field_loans.insert(loan.id, fields);
        }
        if let Some(variants) = variants {
            self.variant_loans.insert(loan.id, variants);
        }
        loan
    }

    pub(super) fn update_field_loan(
        &mut self,
        ty: Type,
        existing: Option<Loan>,
        path: &[usize],
        replacement: Loan,
    ) -> Loan {
        let Some((&index, rest)) = path.split_first() else {
            return replacement;
        };
        let exclusive = self.types.exclusive_reference(ty) || self.types.owns_borrowed_resource(ty);
        if !matches!(ty, Type::Aggregate(key)
            if matches!(self.types.get(key), Shape::Record { .. } | Shape::Tuple(_)))
        {
            return self.combine_loans(
                existing.into_iter().chain([replacement]).collect(),
                exclusive,
            );
        }
        let mut fields = existing
            .as_ref()
            .and_then(|loan| self.field_loans.get(&loan.id).cloned())
            .unwrap_or_else(|| {
                (0..self.types.children(ty).0)
                    .map(|field| {
                        let field_ty = self.types.child(ty, field);
                        existing
                            .as_ref()
                            .filter(|_| self.types.carries_borrow(field_ty))
                            .map(|loan| self.payload_loan(loan.clone(), field_ty))
                    })
                    .collect()
            });
        fields[index] = Some(self.update_field_loan(
            self.types.child(ty, index),
            fields[index].take(),
            rest,
            replacement,
        ));
        let combined = self.combine_loans(fields.iter().flatten().cloned().collect(), exclusive);
        self.derived_loans.remove(&combined.id);
        self.field_loans.insert(combined.id, fields);
        combined
    }

    fn merge_payload_loans(&mut self, ty: Type, loans: &[Loan]) -> Option<Vec<Option<Loan>>> {
        let Type::Aggregate(key) = ty else {
            return None;
        };
        if !matches!(self.types.get(key), Shape::Record { .. } | Shape::Tuple(_)) {
            return None;
        }
        let count = self.types.children(ty).0;
        let sources: Vec<_> = loans
            .iter()
            .map(|loan| self.field_loans.get(&loan.id).cloned())
            .collect::<Option<_>>()?;
        Some(self.join_payload_fields(ty, count, &sources))
    }

    fn merge_variant_loans(&mut self, ty: Type, loans: &[Loan]) -> Option<Vec<Vec<Option<Loan>>>> {
        let Type::Aggregate(key) = ty else {
            return None;
        };
        let Shape::Enumeration { variants, .. } = self.types.get(key) else {
            return None;
        };
        let payloads: Vec<_> = variants.iter().map(|variant| variant.payload).collect();
        let sources: Vec<_> = loans
            .iter()
            .map(|loan| self.variant_loans.get(&loan.id).cloned())
            .collect::<Option<_>>()?;
        Some(
            payloads
                .into_iter()
                .enumerate()
                .map(|(tag, ty)| {
                    let Some(ty) = ty else { return Vec::new() };
                    let fields: Vec<_> = sources.iter().map(|source| source[tag].clone()).collect();
                    self.join_payload_fields(ty, self.types.children(ty).0, &fields)
                })
                .collect(),
        )
    }

    fn join_payload_fields(
        &mut self,
        ty: Type,
        count: usize,
        sources: &[Vec<Option<Loan>>],
    ) -> Vec<Option<Loan>> {
        (0..count)
            .map(|index| {
                let mut loans: Vec<_> = sources
                    .iter()
                    .filter_map(|fields| fields.get(index)?.clone())
                    .collect();
                match loans.len() {
                    0 | 1 => loans.pop(),
                    _ => Some(self.combine_value_loans(self.types.child(ty, index), loans)),
                }
            })
            .collect()
    }

    pub(super) fn reference_origin(&self, value: &Expression) -> Option<Loan> {
        match &value.kind {
            ExpressionKind::Reference(_, id) => self.loans.get(id).cloned(),
            ExpressionKind::Local(id) => self.borrowed.get(id).cloned(),
            ExpressionKind::Field(inner, field) => {
                let parent = self.reference_origin(inner)?;
                if let Some(mut loan) = self
                    .field_loans
                    .get(&parent.id)
                    .and_then(|fields| fields.get(*field))
                    .cloned()
                    .flatten()
                {
                    loan.inherit_parent(&parent);
                    Some(loan)
                } else {
                    Some(parent)
                }
            }
            ExpressionKind::Deref(inner)
            | ExpressionKind::Index(inner, _, _)
            | ExpressionKind::Repeat(inner, _) => self.reference_origin(inner),
            ExpressionKind::SliceIndex(inner, _) => self
                .types
                .carries_borrow(value.ty)
                .then(|| self.reference_origin(inner))
                .flatten(),
            _ => None,
        }
    }

    fn copy_payload_metadata(&mut self, source: usize, target: usize) {
        if let Some(fields) = self.field_loans.get(&source).cloned() {
            self.field_loans.insert(target, fields);
        }
        if let Some(variants) = self.variant_loans.get(&source).cloned() {
            self.variant_loans.insert(target, variants);
        }
    }

    pub(super) fn copy_value_loan(&mut self, mut loan: Loan) -> Loan {
        let source = loan.clone();
        loan.id = self.next_loan;
        self.next_loan += 1;
        loan.inherit_parent(&source);
        self.copy_payload_metadata(source.id, loan.id);
        if !self.loops.is_empty() {
            self.joined_loans.insert(loan.id, vec![source]);
        }
        loan
    }

    pub(super) fn attach_loan(&mut self, expression: Expression, mut loan: Loan) -> Expression {
        if self
            .loans
            .get(&loan.id)
            .is_some_and(|previous| *previous != loan)
        {
            loan = self.copy_value_loan(loan);
        }
        let id = loan.id;
        self.loans.insert(id, loan);
        Expression {
            source_offset: None,
            ty: expression.ty,
            kind: ExpressionKind::Reference(Box::new(expression), id),
        }
    }

    pub(super) fn reference_value(&mut self, expression: Expression) -> Result<Expression> {
        if !self.types.carries_borrow(expression.ty)
            || matches!(expression.kind, ExpressionKind::Reference(_, _))
            || expression.diverges()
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
                let mut sources = Vec::new();
                for index in &signature.lifetimes.return_sources {
                    let loan = self
                        .reference_origin(&arguments[*index])
                        .expect("checked reference argument");
                    // The signature identifies source lifetimes, not the
                    // callee's field/index projection within each source.
                    origins.extend(loan.origins.iter().cloned().map(|mut origin| {
                        origin.opaque = true;
                        origin
                    }));
                    ancestors.insert(loan.id);
                    ancestors.extend(loan.ancestors.iter().copied());
                    sources.push(loan);
                }
                let returned = self.returned_loan(expression.ty, origins, ancestors);
                self.record_derived_loans(returned.id, sources);
                returned
            }
            ExpressionKind::DynamicCall { view, .. } => {
                let mut origins = BTreeSet::new();
                let mut ancestors = BTreeSet::new();
                let source = self.reference_origin(view);
                if let Some(loan) = &source {
                    origins.extend(loan.origins.iter().cloned().map(|mut origin| {
                        origin.opaque = true;
                        origin
                    }));
                    ancestors.insert(loan.id);
                    ancestors.extend(loan.ancestors.iter().copied());
                }
                let returned = self.returned_loan(expression.ty, origins, ancestors);
                self.record_derived_loans(returned.id, source.into_iter().collect());
                returned
            }
            ExpressionKind::Aggregate(values) => {
                let loans = values
                    .iter()
                    .filter_map(|(_, value)| self.reference_origin(value))
                    .collect();
                let loan = self.combine_loans(loans, self.types.exclusive_reference(expression.ty));
                if let Type::Aggregate(key) = expression.ty
                    && matches!(self.types.get(key), Shape::Record { .. } | Shape::Tuple(_))
                {
                    let mut fields = vec![None; self.types.children(expression.ty).0];
                    for (index, value) in values {
                        fields[*index] = self.reference_origin(value);
                    }
                    self.field_loans.insert(loan.id, fields);
                    self.derived_loans.remove(&loan.id);
                }
                loan
            }
            ExpressionKind::Variant(tag, payload) => {
                let loans = payload
                    .iter()
                    .filter_map(|value| self.reference_origin(value))
                    .collect();
                let loan = self.combine_loans(loans, self.types.exclusive_reference(expression.ty));
                self.record_variant_loans(expression.ty, *tag, payload.as_deref(), loan.id);
                if self.variant_loans.contains_key(&loan.id) {
                    self.derived_loans.remove(&loan.id);
                }
                loan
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
                self.combine_value_loans(expression.ty, loans)
            }
            ExpressionKind::Match { arms, .. } => {
                let loans = arms
                    .iter()
                    .filter_map(|arm| arm.tail.as_deref())
                    .filter_map(|tail| self.reference_origin(tail))
                    .collect();
                self.combine_value_loans(expression.ty, loans)
            }
            ExpressionKind::Try(inner, _, _, _) => {
                let success_tag = usize::from(self.types.option_parts(inner.ty).is_some());
                self.variant_field_loan(inner, success_tag, 0, expression.ty)
                    .unwrap_or_else(|| self.empty_payload_loan(expression.ty))
            }
            ExpressionKind::Field(inner, field) => {
                let initial = self.reference_origin(&expression);
                let projected = if let Some(parent) = self.reference_origin(inner) {
                    let field_loan = if self.is_absent_payload_field(&expression) {
                        None
                    } else {
                        initial.clone()
                    };
                    self.project_loop_payload(
                        inner,
                        &parent,
                        super::loop_payloads::ProjectionStep::Field(*field),
                        expression.ty,
                        field_loan,
                    )
                } else {
                    None
                };
                projected.or(initial).ok_or_else(|| {
                    Diagnostic::new(0, "memory value has no valid source capability")
                })?
            }
            ExpressionKind::Deref(_)
            | ExpressionKind::Index(..)
            | ExpressionKind::SliceIndex(..)
            | ExpressionKind::Repeat(..) => self
                .reference_origin(&expression)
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

    pub(super) fn record_derived_loans(&mut self, id: usize, loans: Vec<Loan>) {
        if !self.loops.is_empty() && !loans.is_empty() {
            self.derived_loans.insert(id, loans);
        }
    }

    pub(super) fn combine_loans(&mut self, loans: Vec<Loan>, mutable: bool) -> Loan {
        let mutable = mutable || loans.iter().any(|loan| loan.mutable);
        let sources = (!self.loops.is_empty()).then(|| loans.clone());
        let mut origins = BTreeSet::new();
        let mut ancestors = BTreeSet::new();
        for loan in loans {
            origins.extend(loan.origins);
            ancestors.insert(loan.id);
            ancestors.extend(loan.ancestors);
        }
        let combined = self.loan_with_origins(origins.into_iter().collect(), mutable, ancestors);
        if let Some(sources) = sources {
            self.record_derived_loans(combined.id, sources);
        }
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
                    split_path: Vec::new(),
                    shared: false,
                }]
            },
            |loan| loan.origins.clone(),
        )
    }

    fn loan_in_referent<'a>(
        &'a self,
        borrowed: &'a HashMap<usize, Loan>,
        origin: &Origin,
    ) -> Option<&'a Loan> {
        let Root::Local(id) = origin.root else {
            return None;
        };
        let (mut loan, ty) = if let Some(loan) = borrowed.get(&id) {
            (loan, self.binding_by_id(id).map(|binding| binding.ty))
        } else {
            let (loan, ty) = self.deferred_referent_loans.get(&id)?;
            (loan, *ty)
        };
        if let Some(mut ty) = ty {
            for &field in origin.path.iter().flatten() {
                if field >= self.types.children(ty).0 {
                    break;
                }
                ty = self.types.child(ty, field);
                if !self.types.carries_borrow(ty) {
                    return None;
                }
                if let Some(fields) = self.field_loans.get(&loan.id) {
                    loan = fields.get(field)?.as_ref()?;
                }
            }
        }
        Some(loan)
    }

    pub(super) fn with_referent_loans<'a>(
        &'a self,
        borrowed: &'a HashMap<usize, Loan>,
        mut active: impl Iterator<Item = &'a Loan> + 'a,
    ) -> impl Iterator<Item = &'a Loan> + 'a {
        let mut pending = Vec::new();
        let mut visited = BTreeSet::new();
        std::iter::from_fn(move || {
            let loan = pending.pop().or_else(|| active.next())?;
            // A borrowed place cannot replace its stored value until the
            // outer loan ends. Keep that value's loans live even after its
            // binding's last direct use, with their original permissions.
            pending.extend(
                loan.origins
                    .iter()
                    .filter_map(|origin| self.loan_in_referent(borrowed, origin))
                    .filter(|referent| visited.insert(std::ptr::from_ref(*referent))),
            );
            Some(loan)
        })
    }

    pub(super) fn check_access(
        &self,
        origins: &[Origin],
        through: Option<&Loan>,
        access: Access,
        offset: usize,
    ) -> Result<()> {
        if origins.is_empty() {
            return Ok(());
        }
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
            .map(|(_, loan)| loan)
            .chain(self.temporary_loans.iter())
            .chain(self.protected_loans.iter());
        for loan in self.with_referent_loans(&self.borrowed, active) {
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
        if self
            .types
            .slice_parts(place.expression.ty)
            .is_some_and(|(_, is_mut)| is_mut)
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
        self.record_derived_loans(loan.id, place.borrowed.into_iter().collect());
        let ty = self.types.reference(place.expression.ty, mutable, token)?;
        Ok(self.attach_loan(
            Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Borrow(Box::new(place.expression)),
            },
            loan,
        ))
    }

    pub(super) fn check_return_borrow(&mut self, value: &Expression, offset: usize) -> Result<()> {
        if !self.types.carries_borrow(value.ty) {
            return Ok(());
        }
        let loan = self
            .reference_origin(value)
            .expect("checked returned reference");
        self.check_return_loan(&loan, offset)
    }

    pub(super) fn tail_argument_outlives_frame(&self, value: &Expression) -> bool {
        if !self.types.carries_borrow(value.ty) {
            return true;
        }
        if self
            .types
            .reference_parts(value.ty)
            .is_some_and(|(inner, _)| {
                self.types
                    .slice_parts(inner)
                    .is_some_and(|(_, mutable)| mutable)
            })
        {
            // A mutable slice loan can track the data rather than the descriptor's address.
            return false;
        }
        if let ExpressionKind::Reference(reference, _) = &value.kind
            && let ExpressionKind::Borrow(place) = &reference.kind
            && matches!(place.kind, ExpressionKind::Static(_))
        {
            return true;
        }
        // A direct static borrow is stable, but loop-carried loans can change between iterations.
        self.loops.is_empty()
            && self.reference_origin(value).is_some_and(|loan| {
                loan.origins
                    .iter()
                    .all(|origin| matches!(origin.root, Root::Parameter(_) | Root::Static(_)))
            })
    }

    pub(super) fn check_return_loan(&mut self, loan: &Loan, offset: usize) -> Result<()> {
        self.check_return_origins(&loan.origins, offset)?;
        for frame in &mut self.loops {
            frame.returned_loans.push((loan.clone(), offset));
        }
        Ok(())
    }

    pub(super) fn check_return_origins(&self, origins: &[Origin], offset: usize) -> Result<()> {
        if origins.iter().any(|origin| {
            !matches!(origin.root, Root::Static(_))
                && !matches!(origin.root, Root::LoopPayload { scope, .. } if self.loops.iter().any(|frame| frame.id == scope))
                && !matches!(origin.root, Root::Parameter(index) if self.lifetimes.return_sources.contains(&index))
        }) {
            return Err(Diagnostic::new(
                offset,
                "returned borrow is not justified by the function's input lifetime relationships",
            ));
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
            source_offset: op.map(|_| token.offset),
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

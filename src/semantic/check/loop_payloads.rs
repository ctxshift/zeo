//! Resolve borrows that first become available on a loop back edge.
use super::borrow::{Loan, Origin, Root};
use super::{Checker, Expression, ExpressionKind, HashMap, Type};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(super) struct PayloadSource {
    pub holder: usize,
    steps: Option<Vec<ProjectionStep>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ProjectionStep {
    Field(usize),
    Variant { tag: usize, field: usize },
}

enum ProjectedLoan<'a> {
    Known(&'a Loan),
    Absent,
    Opaque,
}

struct HolderLoans {
    entries: BTreeMap<usize, (usize, Vec<usize>)>,
    back_edges: BTreeMap<usize, Vec<Loan>>,
}

impl HolderLoans {
    fn alternatives<'a>(
        &'a self,
        checker: &'a Checker<'_>,
        loan: &'a Loan,
        steps: &[ProjectionStep],
    ) -> Vec<(&'a Loan, bool)> {
        let frame = checker.loops.last().expect("checked loop");
        let mut pending = vec![(loan, steps.to_vec())];
        let mut seen = BTreeSet::new();
        let mut values = Vec::new();
        while let Some((value, path)) = pending.pop() {
            if !seen.insert((value.id, path.clone())) {
                continue;
            }
            if let Some((holder, entry_path)) = self.entries.get(&value.id)
                && let Some(back_edges) = self.back_edges.get(holder)
            {
                let projection: Vec<_> = entry_path
                    .iter()
                    .copied()
                    .map(ProjectionStep::Field)
                    .chain(path.iter().copied())
                    .collect();
                pending.extend(back_edges.iter().map(|loan| (loan, projection.clone())));
            }
            if let Some(sources) = frame.payload_sources.get(&value.id) {
                for source in sources {
                    let back_edges = self.back_edges.get(&source.holder).into_iter().flatten();
                    if let Some(steps) = &source.steps {
                        let projection = [steps.as_slice(), &path].concat();
                        pending.extend(back_edges.map(|loan| (loan, projection.clone())));
                    } else {
                        values.extend(back_edges.map(|loan| (loan, true)));
                    }
                }
            }
            if let Some(joined) = checker.joined_loans.get(&value.id) {
                pending.extend(joined.iter().map(|loan| (loan, path.clone())));
            } else if let Some((&step, rest)) = path.split_first() {
                match checker.projected_loan(value, step) {
                    ProjectedLoan::Known(child) => pending.push((child, rest.to_vec())),
                    ProjectedLoan::Absent => {}
                    ProjectedLoan::Opaque => values.push((value, true)),
                }
            } else {
                values.push((value, false));
            }
        }
        values
    }
}

pub(super) struct PayloadResolution {
    scope: usize,
    origins: BTreeMap<usize, BTreeSet<Origin>>,
}

impl PayloadResolution {
    pub fn resolve_origin(&self, origin: &Origin) -> Vec<Origin> {
        if let Root::LoopPayload { loan, scope } = origin.root
            && scope == self.scope
            && let Some(replacements) = self.origins.get(&loan)
        {
            return replacements
                .iter()
                .map(|source| substitute(origin, source, false))
                .collect();
        }
        vec![origin.clone()]
    }

    fn resolve_loan(&self, loan: &mut Loan) {
        if loan.origins.iter().any(
            |origin| matches!(origin.root, Root::LoopPayload { scope, .. } if scope == self.scope),
        ) {
            let origins: BTreeSet<_> = loan
                .origins
                .iter()
                .flat_map(|origin| self.resolve_origin(origin))
                .collect();
            loan.origins = origins.into_iter().collect();
        }
    }

    fn resolve_snapshot(&self, snapshot: &mut HashMap<usize, Loan>) {
        for loan in snapshot.values_mut() {
            self.resolve_loan(loan);
        }
    }
}

fn local_projection(expr: &Expression, fields: &mut Vec<usize>) -> Option<usize> {
    match &expr.kind {
        ExpressionKind::Reference(inner, _) => local_projection(inner, fields),
        ExpressionKind::Field(inner, field) => {
            let holder = local_projection(inner, fields)?;
            fields.push(*field);
            Some(holder)
        }
        ExpressionKind::Local(id) => Some(*id),
        _ => None,
    }
}

fn substitute(projected: &Origin, source: &Origin, widen: bool) -> Origin {
    let mut result = source.clone();
    result.shared |= projected.shared;
    if projected.opaque || projected.path.is_none() {
        result.opaque = true;
    } else if let Some(path) = &projected.path
        && !path.is_empty()
    {
        if widen || result.opaque {
            result.opaque = true;
        } else if let Some(source_path) = &mut result.path {
            source_path.extend_from_slice(path);
        }
    }
    result
}

fn opaque_origin(mut origin: Origin, shared: bool) -> Origin {
    origin.opaque = true;
    origin.shared |= shared;
    origin
}

impl Checker<'_> {
    pub(super) fn is_absent_payload_field(&self, expr: &Expression) -> bool {
        let mut fields = Vec::new();
        let Some(mut loan) =
            local_projection(expr, &mut fields).and_then(|id| self.borrowed.get(&id))
        else {
            return false;
        };
        for index in fields {
            let Some(fields) = self.field_loans.get(&loan.id) else {
                return false;
            };
            let Some(field) = fields.get(index).and_then(Option::as_ref) else {
                return true;
            };
            loan = field;
        }
        false
    }

    pub(super) fn loop_entry_loans(&mut self) -> HashMap<usize, Loan> {
        let mut entries = self.borrowed.clone();
        for (&holder, loan) in &mut entries {
            if self
                .binding_by_id(holder)
                .is_some_and(|binding| binding.mutable)
            {
                // Two copied values may begin with the same loan but get
                // different assignments on subsequent iterations.
                *loan = self.copy_loop_entry_tree(loan.clone());
            }
        }
        self.borrowed.clone_from(&entries);
        entries
    }

    fn copy_loop_entry_tree(&mut self, loan: Loan) -> Loan {
        let copied = self.copy_value_loan(loan);
        if let Some(mut fields) = self.field_loans.remove(&copied.id) {
            for field in fields.iter_mut().flatten() {
                *field = self.copy_loop_entry_tree(field.clone());
            }
            self.field_loans.insert(copied.id, fields);
        }
        copied
    }

    fn index_loop_entry_tree(
        &self,
        holder: usize,
        loan: &Loan,
        path: &mut Vec<usize>,
        entries: &mut BTreeMap<usize, (usize, Vec<usize>)>,
    ) {
        entries.insert(loan.id, (holder, path.clone()));
        if let Some(fields) = self.field_loans.get(&loan.id) {
            for (index, field) in fields.iter().enumerate() {
                if let Some(field) = field {
                    path.push(index);
                    self.index_loop_entry_tree(holder, field, path, entries);
                    path.pop();
                }
            }
        }
    }

    pub(super) fn record_loop_projection(
        &mut self,
        expr: &Expression,
        parent: &Loan,
        step: ProjectionStep,
        loan: usize,
    ) -> Vec<usize> {
        let mut fields = Vec::new();
        let local = local_projection(expr, &mut fields);
        let steps: Vec<_> = fields
            .iter()
            .copied()
            .map(ProjectionStep::Field)
            .chain([step])
            .collect();
        let mut scopes = Vec::new();
        for index in 0..self.loops.len() {
            let frame = &self.loops[index];
            let base = local
                .filter(|_| !fields.is_empty())
                .and_then(|holder| self.borrowed.get(&holder))
                .unwrap_or(parent);
            let mut inherited: Vec<_> = frame
                .payload_sources
                .get(&base.id)
                .into_iter()
                .flatten()
                .cloned()
                .collect();
            for origin in &base.origins {
                if let Root::LoopPayload { loan, scope } = origin.root
                    && scope == frame.id
                    && loan != base.id
                    && let Some(sources) = frame.payload_sources.get(&loan)
                {
                    inherited.extend(sources.iter().cloned());
                }
            }
            if !inherited.is_empty() {
                for source in &mut inherited {
                    if let Some(existing) = &mut source.steps {
                        existing.extend_from_slice(&steps);
                    }
                }
                scopes.push(frame.id);
                self.loops[index].payload_sources.insert(loan, inherited);
                continue;
            }
            // A known field already has a distinct entry loan. Opaque
            // parents need a symbolic projection to retain the field type.
            if matches!(step, ProjectionStep::Field(field)
                if self.field_loans.get(&parent.id).and_then(|fields| fields.get(field)).is_some_and(Option::is_some))
            {
                continue;
            }
            if let Some(holder) = local
                && let Some(entry) = frame.before_borrowed.get(&holder)
                && self
                    .borrowed
                    .get(&holder)
                    .is_some_and(|loan| loan.descends_from(entry.id))
                && self
                    .binding_by_id(holder)
                    .is_some_and(|binding| binding.mutable)
            {
                let source = PayloadSource {
                    holder,
                    steps: Some(steps.clone()),
                };
                let scope = frame.id;
                self.loops[index].payload_sources.insert(loan, vec![source]);
                scopes.push(scope);
                continue;
            }
            // An alias or an indirect projection may have several possible holders.
            let mut sources: Vec<_> = frame
                .before_borrowed
                .iter()
                .filter(|(id, entry)| {
                    parent.descends_from(entry.id)
                        && self
                            .binding_by_id(**id)
                            .is_some_and(|binding| binding.mutable)
                })
                .map(|(&holder, entry)| PayloadSource {
                    holder,
                    steps: (parent.id == entry.id).then_some(vec![step]),
                })
                .collect();
            if !sources.is_empty() {
                sources.sort_by_key(|source| source.holder);
                let scope = frame.id;
                self.loops[index].payload_sources.insert(loan, sources);
                scopes.push(scope);
            }
        }
        scopes
    }

    fn projected_loan(&self, loan: &Loan, step: ProjectionStep) -> ProjectedLoan<'_> {
        let (fields, field) = match step {
            ProjectionStep::Field(field) => (self.field_loans.get(&loan.id), field),
            ProjectionStep::Variant { tag, field } => (
                self.variant_loans
                    .get(&loan.id)
                    .and_then(|variants| variants.get(tag)),
                field,
            ),
        };
        let Some(fields) = fields else {
            return ProjectedLoan::Opaque;
        };
        fields
            .get(field)
            .and_then(Option::as_ref)
            .map_or(ProjectedLoan::Absent, ProjectedLoan::Known)
    }

    fn back_edge_origins(
        &self,
        holders: &HolderLoans,
        loan: &Loan,
        steps: &[ProjectionStep],
    ) -> BTreeSet<Origin> {
        let mut origins = BTreeSet::new();
        let mut pending: Vec<_> = holders
            .alternatives(self, loan, steps)
            .into_iter()
            .map(|(loan, opaque)| (loan, opaque, None::<bool>))
            .collect();
        let mut visited = BTreeSet::new();
        while let Some((loan, opaque, derived_shared)) = pending.pop() {
            if !visited.insert((loan.id, opaque, derived_shared)) {
                continue;
            }
            origins.extend(loan.origins.iter().cloned().map(|origin| {
                if let Some(shared) = derived_shared {
                    opaque_origin(origin, shared)
                } else {
                    origin
                }
            }));
            let children = self
                .field_loans
                .get(&loan.id)
                .into_iter()
                .flatten()
                .flatten()
                .chain(
                    self.variant_loans
                        .get(&loan.id)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .flatten(),
                );
            for child in children {
                pending.extend(
                    holders
                        .alternatives(self, child, &[])
                        .into_iter()
                        .map(|(loan, opaque)| (loan, opaque, derived_shared)),
                );
            }
            if let Some(sources) = self.derived_loans.get(&loan.id) {
                let shared = derived_shared.unwrap_or(false) || !loan.mutable;
                for source in sources {
                    pending.extend(
                        holders
                            .alternatives(self, source, &[])
                            .into_iter()
                            .map(|(loan, opaque)| (loan, opaque, Some(shared))),
                    );
                }
            }
        }
        origins
    }

    fn loop_holder_loans(&self, falls_through: bool) -> HolderLoans {
        let frame = self.loops.last().expect("checked loop");
        let mut entries = BTreeMap::new();
        let mut back_edges = BTreeMap::new();
        for (&holder, entry) in &frame.before_borrowed {
            if !self
                .binding_by_id(holder)
                .is_some_and(|binding| binding.mutable)
            {
                continue;
            }
            self.index_loop_entry_tree(holder, entry, &mut Vec::new(), &mut entries);
            let loans = frame
                .continue_borrowed
                .iter()
                .chain(falls_through.then_some(&self.borrowed))
                .filter_map(|edge| edge.get(&holder).cloned())
                .collect();
            back_edges.insert(holder, loans);
        }
        HolderLoans {
            entries,
            back_edges,
        }
    }

    fn expand_loop_value(
        &mut self,
        holders: &HolderLoans,
        loan: &Loan,
        ty: Type,
        expanded: &mut HashMap<usize, Loan>,
    ) -> Loan {
        if let Some(value) = expanded.get(&loan.id) {
            return value.clone();
        }
        let alternatives: Vec<_> = holders
            .alternatives(self, loan, &[])
            .into_iter()
            .map(|(value, opaque)| (value.clone(), opaque))
            .collect();
        let mut values = Vec::new();
        for (value, opaque) in alternatives {
            if opaque {
                // The parent could have supplied the field, but its own
                // variant metadata does not describe the projected value.
                let mutable = value.mutable;
                let mut value = value;
                value.origins = self
                    .back_edge_origins(holders, &value, &[])
                    .into_iter()
                    .collect();
                values.push(self.combine_loans(vec![value], mutable));
            } else {
                let value = self.expand_loop_derivation(holders, value, ty);
                values.push(self.expand_loop_fields(holders, value, ty, expanded));
            }
        }
        if values.is_empty() || values.as_slice() == std::slice::from_ref(loan) {
            return loan.clone();
        }
        let mut resolved = self.combine_value_loans(ty, values);
        resolved.inherit_parent(loan);
        expanded.insert(loan.id, resolved.clone());
        resolved
    }

    fn expand_loop_derivation(&mut self, holders: &HolderLoans, loan: Loan, ty: Type) -> Loan {
        let Some(sources) = self.derived_loans.get(&loan.id) else {
            return loan;
        };
        let exclusive = self.types.exclusive_reference(ty) || self.types.owns_borrowed_resource(ty);
        let shared = !exclusive || !loan.mutable;
        let mut origins: BTreeSet<_> = loan.origins.iter().cloned().collect();
        let before = origins.len();
        for source in sources {
            origins.extend(
                self.back_edge_origins(holders, source, &[])
                    .into_iter()
                    .map(|origin| opaque_origin(origin, shared)),
            );
        }
        if origins.len() == before {
            return loan;
        }
        let mutable = loan.mutable;
        let mut resolved = self.combine_loans(vec![loan], mutable);
        resolved.origins = origins.into_iter().collect();
        resolved
    }

    fn expand_loop_fields(
        &mut self,
        holders: &HolderLoans,
        loan: Loan,
        ty: Type,
        expanded: &mut HashMap<usize, Loan>,
    ) -> Loan {
        let mut fields = if matches!(ty, Type::Aggregate(key)
            if matches!(self.types.get(key), crate::aggregate::Shape::Record { .. } | crate::aggregate::Shape::Tuple(_)))
        {
            self.field_loans.get(&loan.id).cloned()
        } else {
            None
        };
        let mut variants = self.variant_loans.get(&loan.id).cloned();
        let mut changed = false;
        if let Some(fields) = &mut fields {
            changed |= self.expand_payload_fields(holders, fields, ty, expanded);
        }
        if let Some(variants) = &mut variants
            && let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Enumeration {
                variants: declared, ..
            } = self.types.get(key)
        {
            let payloads: Vec<_> = declared.iter().map(|variant| variant.payload).collect();
            for (fields, ty) in variants.iter_mut().zip(payloads) {
                if let Some(ty) = ty {
                    changed |= self.expand_payload_fields(holders, fields, ty, expanded);
                }
            }
        }
        if !changed {
            return loan;
        }
        let mutable = loan.mutable;
        let children = fields
            .iter()
            .flatten()
            .flatten()
            .chain(variants.iter().flatten().flatten().flatten())
            .cloned();
        let resolved = self.combine_loans(children.chain([loan]).collect(), mutable);
        self.derived_loans.remove(&resolved.id);
        if let Some(fields) = fields {
            self.field_loans.insert(resolved.id, fields);
        }
        if let Some(variants) = variants {
            self.variant_loans.insert(resolved.id, variants);
        }
        resolved
    }

    fn expand_payload_fields(
        &mut self,
        holders: &HolderLoans,
        fields: &mut [Option<Loan>],
        ty: Type,
        expanded: &mut HashMap<usize, Loan>,
    ) -> bool {
        let mut changed = false;
        for (index, field) in fields.iter_mut().enumerate() {
            if let Some(loan) = field {
                let resolved =
                    self.expand_loop_value(holders, loan, self.types.child(ty, index), expanded);
                changed |= *loan != resolved;
                *loan = resolved;
            }
        }
        changed
    }

    fn expand_loop_snapshot(
        &mut self,
        holders: &HolderLoans,
        snapshot: &mut HashMap<usize, Loan>,
        expanded: &mut HashMap<usize, Loan>,
    ) {
        for (id, loan) in snapshot {
            if let Some(binding) = self.binding_by_id(*id) {
                *loan = self.expand_loop_value(holders, loan, binding.ty, expanded);
            }
        }
    }

    fn expand_loop_snapshots(&mut self, holders: &HolderLoans) {
        let mut expanded = HashMap::new();
        let mut borrowed = std::mem::take(&mut self.borrowed);
        self.expand_loop_snapshot(holders, &mut borrowed, &mut expanded);
        self.borrowed = borrowed;
        for index in 0..self.loops.len() {
            let mut breaks = std::mem::take(&mut self.loops[index].break_borrowed);
            let mut continues = std::mem::take(&mut self.loops[index].continue_borrowed);
            for snapshot in breaks.iter_mut().chain(&mut continues) {
                self.expand_loop_snapshot(holders, snapshot, &mut expanded);
            }
            self.loops[index].break_borrowed = breaks;
            self.loops[index].continue_borrowed = continues;
            let mut returned = std::mem::take(&mut self.loops[index].returned_loans);
            for (loan, _) in &mut returned {
                loan.origins = self
                    .back_edge_origins(holders, loan, &[])
                    .into_iter()
                    .collect();
            }
            self.loops[index].returned_loans = returned;
        }
    }

    pub(super) fn resolve_loop_payloads(&mut self, falls_through: bool) -> PayloadResolution {
        let frame = self.loops.last().expect("checked loop");
        let scope = frame.id;
        let mut resolution = PayloadResolution {
            scope,
            origins: BTreeMap::new(),
        };
        let holders = self.loop_holder_loans(falls_through);
        if frame.payload_sources.is_empty() && holders.entries.is_empty() {
            return resolution;
        }
        let mut candidates = BTreeMap::<_, BTreeSet<_>>::new();
        for (&id, sources) in &frame.payload_sources {
            let origins = candidates.entry(id).or_default();
            for source in sources {
                for loan in holders.back_edges.get(&source.holder).into_iter().flatten() {
                    origins.extend(self.back_edge_origins(
                        &holders,
                        loan,
                        source.steps.as_deref().unwrap_or_default(),
                    ));
                }
            }
            resolution.origins.insert(id, BTreeSet::new());
        }
        // A loop-carried payload can itself have come from another holder.
        // Widen recursive projections so each iteration adds only finite facts.
        loop {
            let mut changed = false;
            for (&id, origins) in &candidates {
                let expanded: Vec<_> = origins
                    .iter()
                    .flat_map(|origin| {
                        if let Root::LoopPayload {
                            loan,
                            scope: source_scope,
                        } = origin.root
                            && source_scope == scope
                        {
                            return resolution.origins[&loan]
                                .iter()
                                .map(|source| substitute(origin, source, true))
                                .collect::<Vec<_>>();
                        }
                        vec![origin.clone()]
                    })
                    .collect();
                let resolved = resolution
                    .origins
                    .get_mut(&id)
                    .expect("registered loop payload");
                let before = resolved.len();
                resolved.extend(expanded);
                changed |= before != resolved.len();
            }
            if !changed {
                break;
            }
        }

        self.expand_loop_snapshots(&holders);
        resolution.resolve_snapshot(&mut self.borrowed);
        for loan in self
            .loans
            .values_mut()
            .chain(self.joined_loans.values_mut().flatten())
            .chain(self.derived_loans.values_mut().flatten())
            .chain(self.field_loans.values_mut().flatten().flatten())
            .chain(
                self.variant_loans
                    .values_mut()
                    .flatten()
                    .flatten()
                    .flatten(),
            )
        {
            resolution.resolve_loan(loan);
        }
        for frame in &mut self.loops {
            for snapshot in frame
                .break_borrowed
                .iter_mut()
                .chain(&mut frame.continue_borrowed)
            {
                resolution.resolve_snapshot(snapshot);
            }
            for (loan, _) in &mut frame.returned_loans {
                resolution.resolve_loan(loan);
            }
            if frame.id != scope {
                for access in &mut frame.accesses {
                    access.origins = access
                        .origins
                        .iter()
                        .flat_map(|origin| resolution.resolve_origin(origin))
                        .collect();
                }
            }
        }
        resolution
    }
}

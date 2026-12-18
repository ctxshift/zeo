//! Target-place read protection and loop/scope borrow escape checks.
use super::borrow::{Access, Loan, LoopAccess, Origin, Root, TargetRead};
use super::loop_payloads::PayloadResolution;
use super::{
    Binding, Checker, Diagnostic, Expression, ExpressionKind, HashMap, Place, Result, Statement,
};
use std::collections::BTreeSet;

impl Checker<'_> {
    pub(super) fn holder_binding(expr: &Expression) -> Option<usize> {
        match &expr.kind {
            ExpressionKind::Deref(inner)
            | ExpressionKind::SliceIndex(inner, _)
            | ExpressionKind::RawPtrIndex(inner, _) => {
                let mut current = inner.as_ref();
                while let ExpressionKind::Reference(inner, _) = &current.kind {
                    current = inner.as_ref();
                }
                if let ExpressionKind::Local(id) = current.kind {
                    Some(id)
                } else {
                    None
                }
            }
            ExpressionKind::Field(base, _)
            | ExpressionKind::Index(base, _, _)
            | ExpressionKind::Reference(base, _) => Self::holder_binding(base),
            _ => None,
        }
    }

    pub(super) fn target_reads(&self, place: &Place) -> Vec<TargetRead> {
        let mut reads = Vec::new();
        self.collect_target_place_reads(&place.expression, None, &mut reads);
        reads
    }

    pub(super) fn protect_target_reads(&mut self, reads: &[TargetRead]) {
        let origins: Vec<_> = reads
            .iter()
            .filter(|read| read.protect)
            .map(|read| read.origin.clone())
            .collect();
        if !origins.is_empty() {
            let loan = self.new_loan(origins, false, BTreeSet::default());
            self.protected_loans.push(loan);
        }
    }

    pub(super) fn verify_target_reads(&self, reads: &[TargetRead], offset: usize) -> Result<()> {
        for read in reads {
            if let Some((binding, path)) = &read.binding {
                if (!self.validating_deferred || self.is_deferred_local(binding.id))
                    && !self.flow.contains(binding.id, path)
                {
                    return Err(Diagnostic::new(
                        offset,
                        "read or borrow of an uninitialized value or field",
                    )
                    .local(binding.offset, "storage declared here"));
                }
                self.check_moved(*binding, path, offset)?;
            }
            self.check_access(
                std::slice::from_ref(&read.origin),
                read.through.as_ref(),
                Access::Read,
                offset,
            )?;
        }
        Ok(())
    }

    fn effective_through_loan<'a>(
        through: Option<&'a Loan>,
        inner: Option<&'a Loan>,
    ) -> Option<&'a Loan> {
        match (through, inner) {
            (Some(outer), Some(inner_loan))
                if outer.id == inner_loan.id || outer.ancestors.contains(&inner_loan.id) =>
            {
                Some(outer)
            }
            (_, Some(inner_loan)) => Some(inner_loan),
            (outer, None) => outer,
        }
    }

    fn collect_target_place_reads(
        &self,
        expr: &Expression,
        through: Option<&Loan>,
        reads: &mut Vec<TargetRead>,
    ) {
        match &expr.kind {
            ExpressionKind::Field(base, _) => {
                self.collect_target_place_reads(base, through, reads);
            }
            ExpressionKind::Index(base, index, _) => {
                self.collect_target_place_reads(base, through, reads);
                self.collect_expression_reads(index, through, false, reads);
            }
            ExpressionKind::Deref(inner) => {
                self.collect_expression_reads(inner, through, true, reads);
            }
            ExpressionKind::SliceIndex(base, index) => {
                self.collect_expression_reads(base, through, true, reads);
                self.collect_expression_reads(index, through, false, reads);
            }
            ExpressionKind::RawPtrIndex(base, index) => {
                self.collect_expression_reads(base, through, false, reads);
                self.collect_expression_reads(index, through, false, reads);
            }
            ExpressionKind::Reference(inner, id) => {
                let loan = Self::effective_through_loan(through, self.loans.get(id));
                self.collect_target_place_reads(inner, loan, reads);
            }
            _ => {}
        }
    }

    fn extract_place_projection(
        &self,
        expr: &Expression,
        through: Option<&Loan>,
        protect: bool,
    ) -> Option<TargetRead> {
        match &expr.kind {
            ExpressionKind::Local(id) => {
                let binding = self.binding_by_id(*id)?;
                let root = self
                    .static_index(*id)
                    .map_or(Root::Local(*id), Root::Static);
                Some(TargetRead {
                    origin: Origin {
                        root,
                        path: Some(Vec::new()),
                        opaque: false,
                        shared: false,
                        region_slot: None,
                        split_path: Vec::new(),
                    },
                    binding: Some((binding, Vec::new())),
                    through: through.cloned(),
                    protect,
                })
            }
            ExpressionKind::Static(id) => Some(TargetRead {
                origin: Origin {
                    root: Root::Static(*id),
                    path: Some(Vec::new()),
                    opaque: false,
                    shared: false,
                    region_slot: None,
                    split_path: Vec::new(),
                },
                binding: None,
                through: through.cloned(),
                protect,
            }),
            ExpressionKind::Field(base, field) => {
                let mut read = self.extract_place_projection(base, through, protect)?;
                if let Some(path) = &mut read.origin.path {
                    path.push(*field);
                }
                if let Some((_, path)) = &mut read.binding {
                    path.push(*field);
                }
                Some(read)
            }
            _ => None,
        }
    }

    fn collect_expression_reads(
        &self,
        expr: &Expression,
        through: Option<&Loan>,
        protect: bool,
        reads: &mut Vec<TargetRead>,
    ) {
        if let Some(read) = self.extract_place_projection(expr, through, protect) {
            reads.push(read);
            return;
        }
        match &expr.kind {
            ExpressionKind::Deref(inner) => {
                if let Some(loan) = self.reference_origin(inner) {
                    let effective = Self::effective_through_loan(through, Some(&loan)).cloned();
                    for origin in &loan.origins {
                        reads.push(TargetRead {
                            origin: origin.clone(),
                            binding: None,
                            through: effective.clone(),
                            protect,
                        });
                    }
                }
                self.collect_expression_reads(inner, through, protect, reads);
            }
            ExpressionKind::SliceIndex(left, right) => {
                if let Some(loan) = self.reference_origin(left) {
                    let effective = Self::effective_through_loan(through, Some(&loan)).cloned();
                    for origin in &loan.origins {
                        reads.push(TargetRead {
                            origin: origin.clone(),
                            binding: None,
                            through: effective.clone(),
                            protect,
                        });
                    }
                }
                self.collect_expression_reads(left, through, protect, reads);
                self.collect_expression_reads(right, through, false, reads);
            }
            ExpressionKind::Reference(inner, id) => {
                let loan = Self::effective_through_loan(through, self.loans.get(id));
                self.collect_expression_reads(inner, loan, protect, reads);
            }
            ExpressionKind::Field(inner, _)
            | ExpressionKind::Repeat(inner, _)
            | ExpressionKind::Borrow(inner)
            | ExpressionKind::BorrowTemp(inner)
            | ExpressionKind::OrderTest(_, inner)
            | ExpressionKind::Not(inner)
            | ExpressionKind::Unary(_, inner)
            | ExpressionKind::Convert(_, _, inner)
            | ExpressionKind::ConvertedLiteral(_, inner, _, _)
            | ExpressionKind::Comptime(inner, _)
            | ExpressionKind::TestExpect(inner, _)
            | ExpressionKind::Await(inner)
            | ExpressionKind::BorrowView(inner)
            | ExpressionKind::ReleaseView(inner)
            | ExpressionKind::Discard(inner)
            | ExpressionKind::Try(inner, _, _, _)
            | ExpressionKind::Permission { value: inner, .. }
            | ExpressionKind::View { data: inner, .. }
            | ExpressionKind::OwnView { data: inner, .. } => {
                self.collect_expression_reads(inner, through, protect, reads);
            }
            ExpressionKind::Binary(_, left, right)
            | ExpressionKind::Assign(left, right)
            | ExpressionKind::CompoundAssign(_, left, right)
            | ExpressionKind::Index(left, right, _)
            | ExpressionKind::RawPtrIndex(left, right) => {
                self.collect_expression_reads(left, through, protect, reads);
                self.collect_expression_reads(right, through, false, reads);
            }
            ExpressionKind::Variant(_, payload) => {
                if let Some(inner) = payload {
                    self.collect_expression_reads(inner, through, protect, reads);
                }
            }
            ExpressionKind::Aggregate(fields) => {
                for (_, value) in fields {
                    self.collect_expression_reads(value, through, protect, reads);
                }
            }
            ExpressionKind::ClosureCall {
                environment,
                arguments,
                ..
            } => {
                self.collect_expression_reads(environment, through, protect, reads);
                for arg in arguments {
                    self.collect_expression_reads(arg, through, protect, reads);
                }
            }
            ExpressionKind::DynamicCall {
                view, arguments, ..
            }
            | ExpressionKind::CallbackCall {
                callee: view,
                arguments,
            } => {
                self.collect_expression_reads(view, through, protect, reads);
                for arg in arguments {
                    self.collect_expression_reads(arg, through, protect, reads);
                }
            }
            ExpressionKind::Call(_, arguments)
            | ExpressionKind::Numeric(_, arguments)
            | ExpressionKind::Memory(_, arguments)
            | ExpressionKind::Cpu(_, arguments, _)
            | ExpressionKind::Interior(_, arguments)
            | ExpressionKind::Sync(_, arguments)
            | ExpressionKind::HostOs(_, arguments)
            | ExpressionKind::Net(_, arguments)
            | ExpressionKind::TaskCreate(_, arguments)
            | ExpressionKind::Task(_, arguments)
            | ExpressionKind::Cancellation(_, arguments)
            | ExpressionKind::ScopedTasks(arguments)
            | ExpressionKind::Closure(arguments) => {
                for arg in arguments {
                    self.collect_expression_reads(arg, through, protect, reads);
                }
            }
            ExpressionKind::If {
                condition, yes, no, ..
            } => {
                self.collect_expression_reads(condition, through, false, reads);
                self.collect_statement_reads(&yes.statements, through, reads);
                self.collect_statement_reads(&yes.cleanup, through, reads);
                if let Some(tail) = &yes.tail {
                    self.collect_expression_reads(tail, through, protect, reads);
                }
                self.collect_statement_reads(&no.statements, through, reads);
                self.collect_statement_reads(&no.cleanup, through, reads);
                if let Some(tail) = &no.tail {
                    self.collect_expression_reads(tail, through, protect, reads);
                }
            }
            ExpressionKind::Match { value, arms, .. } => {
                self.collect_expression_reads(value, through, false, reads);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.collect_expression_reads(guard, through, false, reads);
                    }
                    self.collect_statement_reads(&arm.body, through, reads);
                    self.collect_statement_reads(&arm.cleanup, through, reads);
                    if let Some(tail) = &arm.tail {
                        self.collect_expression_reads(tail, through, protect, reads);
                    }
                }
            }
            ExpressionKind::Static(_)
            | ExpressionKind::Yield
            | ExpressionKind::FunctionPointer(_)
            | ExpressionKind::PointerSentinel(_)
            | ExpressionKind::Bool(_)
            | ExpressionKind::Integer(_)
            | ExpressionKind::Float(_)
            | ExpressionKind::String(_)
            | ExpressionKind::Void
            | ExpressionKind::Local(_) => {}
        }
    }

    fn collect_statement_reads(
        &self,
        statements: &[Statement],
        through: Option<&Loan>,
        reads: &mut Vec<TargetRead>,
    ) {
        for statement in statements {
            match statement {
                Statement::Local(_, value) | Statement::Expression(value) => {
                    self.collect_expression_reads(value, through, false, reads);
                }
                Statement::Return { value, .. } => {
                    if let Some(value) = value {
                        self.collect_expression_reads(value, through, false, reads);
                    }
                }
                Statement::If(condition, yes, no) => {
                    self.collect_expression_reads(condition, through, false, reads);
                    self.collect_statement_reads(yes, through, reads);
                    self.collect_statement_reads(no, through, reads);
                }
                Statement::While {
                    condition, body, ..
                } => {
                    self.collect_expression_reads(condition, through, false, reads);
                    self.collect_statement_reads(body, through, reads);
                }
                Statement::For {
                    start, end, body, ..
                } => {
                    self.collect_expression_reads(start, through, false, reads);
                    self.collect_expression_reads(end, through, false, reads);
                    self.collect_statement_reads(body, through, reads);
                }
                Statement::Block(body) | Statement::Unsafe(body) => {
                    self.collect_statement_reads(body, through, reads);
                }
                Statement::Match { value, arms, .. } => {
                    self.collect_expression_reads(value, through, false, reads);
                    for arm in arms {
                        if let Some(guard) = &arm.guard {
                            self.collect_expression_reads(guard, through, false, reads);
                        }
                        self.collect_statement_reads(&arm.body, through, reads);
                    }
                }
                Statement::Uninitialized(_, _)
                | Statement::Break(_)
                | Statement::Continue(_)
                | Statement::VerificationBarrier(..) => {}
            }
        }
    }

    pub(super) fn record_loop_access(
        &mut self,
        origins: &[Origin],
        access: Access,
        through_binding: Option<usize>,
        offset: usize,
    ) {
        if self.validating_deferred || self.loops.is_empty() {
            return;
        }
        // A back-edge loan stops blocking access after its holder is moved
        // and no live binding or temporary still holds a derived loan.
        let consumed_holders = self
            .borrowed
            .iter()
            .filter_map(|(&id, loan)| {
                if !self.flow.is_wholly_moved(id) {
                    return None;
                }
                let live_child = self.borrowed.iter().any(|(&child, active)| {
                    child != id
                        && active.descends_from(loan.id)
                        && self.binding_by_id(child).is_some_and(|binding| {
                            self.flow.has_owner(child, &[], binding.ty, self.types)
                                || (self.active_bindings.contains(&child)
                                    && !self.flow.is_wholly_moved(child))
                        })
                }) || self
                    .temporary_loans
                    .iter()
                    .chain(&self.protected_loans)
                    .any(|active| active.descends_from(loan.id));
                (!live_child).then_some(id)
            })
            .collect();
        let entry = LoopAccess {
            origins: origins.to_vec(),
            access,
            through_binding,
            consumed_holders,
            offset,
        };
        for frame in &mut self.loops {
            frame.accesses.push(entry.clone());
        }
    }

    pub(super) fn merge_borrowed(&mut self, branches: &[HashMap<usize, Loan>]) {
        let mut ids = BTreeSet::new();
        for branch in branches {
            ids.extend(branch.keys().copied());
        }
        let mut merged = HashMap::new();
        for id in ids {
            let Some(binding) = self.binding_by_id(id) else {
                continue;
            };
            let loans: Vec<_> = branches
                .iter()
                .filter_map(|branch| branch.get(&id).cloned())
                .collect();
            if !loans.is_empty() {
                merged.insert(id, self.combine_value_loans(binding.ty, loans));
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

    pub(super) fn check_loop_break_borrows(&self, index: usize, offset: usize) -> Result<()> {
        let Some(frame) = self.loops.get(index) else {
            return Ok(());
        };
        check_loop_exit_origins(frame, &self.borrowed, offset)
    }

    pub(super) fn finish_loop_borrows(&mut self, falls_through: bool, offset: usize) -> Result<()> {
        let resolution = self.resolve_loop_payloads(falls_through);
        let frame = self.loops.last().expect("checked loop");
        for snapshot in &frame.break_borrowed {
            check_loop_exit_origins(frame, snapshot, offset)?;
        }
        for snapshot in frame
            .continue_borrowed
            .iter()
            .chain(falls_through.then_some(&self.borrowed))
        {
            self.check_loop_borrows_for(offset, snapshot, &resolution)?;
        }
        for (loan, offset) in &frame.returned_loans {
            self.check_return_origins(&loan.origins, *offset)?;
        }
        Ok(())
    }

    fn check_loop_borrows_for(
        &self,
        offset: usize,
        borrowed: &HashMap<usize, Loan>,
        resolution: &PayloadResolution,
    ) -> Result<()> {
        let Some(frame) = self.loops.last() else {
            return Ok(());
        };
        check_loop_exit_origins(frame, borrowed, offset)?;
        let live = self.bindings_for_names(&frame.live.on_continue);
        for (holder_id, after_loan) in borrowed {
            if *holder_id >= frame.locals || !live.contains(holder_id) {
                continue;
            }
            let before = frame.before_borrowed.get(holder_id);
            if let Some(before) = before {
                for (returned, offset) in &frame.returned_loans {
                    if returned.descends_from(before.id)
                        && !frame
                            .payload_sources
                            .keys()
                            .any(|id| returned.descends_from(*id))
                    {
                        self.check_return_origins(&after_loan.origins, *offset)?;
                    }
                }
            }
            let before_origins: Vec<_> = self
                .with_referent_loans(&frame.before_borrowed, before.into_iter())
                .flat_map(|loan| &loan.origins)
                .collect();
            let after_origins = self
                .with_referent_loans(borrowed, std::iter::once(after_loan))
                .flat_map(|loan| &loan.origins);
            for origin in after_origins {
                let covered = before_origins.iter().any(|old| {
                    old.root == origin.root
                        && old.path == origin.path
                        && old.region_slot == origin.region_slot
                        && old.split_path == origin.split_path
                        && (!old.shared || origin.shared)
                });
                if covered {
                    continue;
                }
                for entry in &frame.accesses {
                    if entry.through_binding == Some(*holder_id)
                        || entry.consumed_holders.contains(holder_id)
                    {
                        continue;
                    }
                    let conflict = (matches!(entry.access, Access::Write) || !origin.shared)
                        && entry.origins.iter().any(|requested| {
                            if let Root::LoopPayload { loan, scope } = requested.root
                                && scope == frame.id
                                && let Some([source]) =
                                    frame.payload_sources.get(&loan).map(Vec::as_slice)
                                && source.holder == *holder_id
                            {
                                return false;
                            }
                            resolution
                                .resolve_origin(requested)
                                .iter()
                                .any(|requested| {
                                    access_conflicts_with_origin(requested, origin, entry.access)
                                })
                        });
                    if conflict {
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

fn check_loop_exit_origins(
    frame: &super::Loop,
    borrowed: &HashMap<usize, Loan>,
    offset: usize,
) -> Result<()> {
    for (holder_id, loan) in borrowed {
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

pub(super) fn access_conflicts_with_origin(
    requested: &Origin,
    borrowed: &Origin,
    access: Access,
) -> bool {
    if requested.root != borrowed.root {
        return false;
    }
    match (requested.region_slot, borrowed.region_slot) {
        (Some(left), Some(right)) if left != right => return false,
        (Some(_), None) => return false,
        (None, Some(_)) => return matches!(access, Access::Write),
        _ => {}
    }
    if requested.split_path.iter().any(|(id, side)| {
        borrowed
            .split_path
            .iter()
            .any(|(other_id, other_side)| id == other_id && side != other_side)
    }) {
        return false;
    }
    match (&requested.path, &borrowed.path) {
        (Some(left), Some(right)) => left.starts_with(right) || right.starts_with(left),
        _ => true,
    }
}

//! Resolve deferred names at registration and validate reads at each real exit.
use super::{
    Binding, Checker, Diagnostic, ExitCleanup, Expression, ExpressionKind, HashMap, Result,
    Statement, borrow, flow, liveness, ownership, syntax,
};

#[derive(Clone)]
pub(super) struct Deferred {
    body: Vec<syntax::Statement>,
    scopes: Vec<HashMap<String, Binding>>,
    error_only: bool,
    unsafe_depth: usize,
    moves: Vec<ownership::Move>,
    pub(super) live_bindings: std::collections::BTreeSet<usize>,
    registration_flow: flow::State,
    registration_borrowed: HashMap<usize, borrow::Loan>,
    exercised: bool,
}

impl Checker<'_> {
    pub(super) fn is_deferred_local(&self, id: usize) -> bool {
        self.deferred_binding_start.is_some_and(|start| id >= start)
    }
    pub(super) fn check_loop_obligations(&self, index: usize) -> Result<()> {
        if self.checking_unreachable {
            return Ok(());
        }
        let frame = &self.loops[index];
        if let Some(binding) = self
            .scopes
            .iter()
            .flat_map(|scope| scope.values())
            .filter(|binding| {
                binding.id < frame.locals
                    && self
                        .flow
                        .has_new_move(&frame.entry, binding.id, binding.ty, self.types)
            })
            .min_by_key(|binding| binding.offset)
        {
            return Err(Diagnostic::new(
                binding.offset,
                "moved resource would be reused on a later loop iteration; reinitialize it or exit the loop",
            ));
        }
        let pending = self
            .scopes
            .iter()
            .flat_map(|scope| scope.values())
            .filter(|binding| {
                binding.id < frame.locals
                    && self
                        .flow
                        .has_new_result(&frame.entry, binding.id, binding.ty, self.types)
            })
            .min_by_key(|binding| binding.offset);
        if let Some(binding) = pending {
            return Err(Diagnostic::new(
                binding.offset,
                "unhandled Result crosses a loop iteration; handle newly stored results before continuing",
            ));
        }
        if let Some(binding) = self
            .scopes
            .iter()
            .flat_map(|scope| scope.values())
            .filter(|binding| {
                binding.id < frame.locals
                    && self
                        .flow
                        .has_new_owner(&frame.entry, binding.id, binding.ty, self.types)
            })
            .min_by_key(|binding| binding.offset)
        {
            return Err(Diagnostic::new(
                binding.offset,
                "unreleased resource crosses a loop iteration; release or transfer it before continuing",
            ));
        }
        Ok(())
    }

    pub(super) fn check_exit_obligations(&self, depth: usize) -> Result<()> {
        if self.checking_unreachable {
            return Ok(());
        }
        if let Some((name, binding)) = self.scopes[depth..]
            .iter()
            .flat_map(|scope| scope.iter())
            .filter(|(_, binding)| self.flow.has_owner(binding.id, &[], binding.ty, self.types))
            .min_by_key(|(_, binding)| binding.offset)
        {
            return Err(Diagnostic::new(
                binding.offset,
                format!(
                    "unreleased resource owner '{name}': release, transfer, or explicitly leak it"
                ),
            ));
        }
        let pending = self.scopes[depth..]
            .iter()
            .flat_map(|scope| scope.iter())
            .filter(|(_, binding)| {
                self.flow
                    .has_result(binding.id, &[], binding.ty, self.types)
            })
            .min_by_key(|(_, binding)| binding.offset);
        if let Some((name, binding)) = pending {
            return Err(Diagnostic::new(
                binding.offset,
                format!(
                    "unhandled Result '{name}': handle, propagate, or explicitly discard with _ = {name}"
                ),
            ));
        }
        Ok(())
    }

    pub(super) fn register_cleanup(
        &mut self,
        body: &[syntax::Statement],
        error_only: bool,
    ) -> Result<()> {
        let state = self.flow.clone();
        let mut deferred = Deferred {
            body: body.to_vec(),
            scopes: self.scopes.clone(),
            error_only,
            unsafe_depth: self.unsafe_depth,
            moves: Vec::new(),
            live_bindings: self.bindings_for_names(
                &liveness::boundaries(
                    self.liveness_ctx(),
                    body,
                    &std::collections::BTreeSet::default(),
                    &[],
                )[0],
            ),
            registration_flow: state.clone(),
            registration_borrowed: self.borrowed.clone(),
            exercised: false,
        };
        // Even a defer with no reachable execution must receive type checks.
        // Initialization of outer bindings is checked at execution or scope exit.
        let validating = self.validating_deferred;
        let binding_start = self.deferred_binding_start;
        let loan_start = self.deferred_loan_start;
        let borrowed = self.borrowed.clone();
        self.validating_deferred = true;
        self.deferred_binding_start = Some(self.next_local);
        self.deferred_loan_start = Some(self.next_loan);
        let move_depth = self.deferred_moves.len();
        let result = self.check_cleanup(&deferred);
        deferred.moves = self.deferred_moves.split_off(move_depth);
        self.flow = state;
        self.borrowed = borrowed;
        self.validating_deferred = validating;
        self.deferred_binding_start = binding_start;
        self.deferred_loan_start = loan_start;
        result?;
        self.cleanups.last_mut().unwrap().push(deferred);
        Ok(())
    }

    fn check_cleanup(&mut self, deferred: &Deferred) -> Result<Vec<Statement>> {
        let active_bindings: std::collections::BTreeSet<_> = deferred
            .scopes
            .iter()
            .flat_map(|scope| scope.values().map(|binding| binding.id))
            .collect();
        let hidden: Vec<_> = self
            .borrowed
            .keys()
            .copied()
            .filter(|id| !active_bindings.contains(id))
            .collect();
        // A late binding can still be the referent of a visible, rebound
        // loan. Keep its stored loans available when following that edge.
        for &id in &hidden {
            let ty = self.binding_by_id(id).map(|binding| binding.ty);
            let loan = self.borrowed.remove(&id).unwrap();
            self.deferred_referent_loans.insert(id, (loan, ty));
        }
        let scopes = std::mem::replace(&mut self.scopes, deferred.scopes.clone());
        let in_deferred = self.in_deferred;
        let unsafe_depth = self.unsafe_depth;
        self.unsafe_depth = deferred.unsafe_depth;
        let loop_boundary = self.loop_boundary;
        self.in_deferred = true;
        self.loop_boundary = self.loops.len();
        let live_names = std::mem::take(&mut self.live_names);
        let checked = self.block(&deferred.body);
        self.live_names = live_names;
        self.loop_boundary = loop_boundary;
        self.in_deferred = in_deferred;
        self.unsafe_depth = unsafe_depth;
        self.scopes = scopes;
        for id in hidden {
            let (loan, _) = self.deferred_referent_loans.remove(&id).unwrap();
            self.borrowed.entry(id).or_insert(loan);
        }
        checked.map(|(body, _)| body)
    }

    pub(super) fn check_reserved_move(&self, value: &ownership::Move) -> Result<()> {
        for deferred in self
            .cleanups
            .iter()
            .flatten()
            .filter(|deferred| !deferred.error_only)
        {
            if let Some(reserved) = deferred.moves.iter().find(|reserved| {
                reserved.binding.id == value.binding.id
                    && (reserved.path.starts_with(&value.path)
                        || value.path.starts_with(&reserved.path))
            }) {
                return Err(Diagnostic::new(
                    value.offset,
                    "owner is reserved by unconditional deferred cleanup",
                )
                .local(reserved.offset, "deferred transfer registered here"));
            }
        }
        Ok(())
    }

    pub(super) fn exit_cleanup(&mut self, depth: usize, error: bool) -> Result<Vec<Statement>> {
        if self.checking_unreachable {
            return Ok(Vec::new());
        }
        let pending: Vec<_> = self.cleanups[depth..]
            .iter()
            .enumerate()
            .rev()
            .flat_map(|(offset, frame)| {
                frame
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, defer)| error || !defer.error_only)
                    .map(move |(item_index, defer)| (depth + offset, item_index, defer.clone()))
            })
            .collect();
        let mut checked = Vec::new();
        let cleanups = std::mem::take(&mut self.cleanups);
        let pinned = self.pinned_bindings.clone();
        let outer: std::collections::BTreeSet<_> = cleanups[..depth]
            .iter()
            .flatten()
            .flat_map(|deferred| deferred.live_bindings.iter().copied())
            .collect();
        let mut result = Ok(());
        for (index, (_, _, deferred)) in pending.iter().enumerate() {
            self.pinned_bindings = pinned.clone();
            self.pinned_bindings.extend(outer.iter().copied());
            self.pinned_bindings
                .extend(self.bindings_for_names(&self.live_names));
            for (_, _, later) in &pending[index + 1..] {
                self.pinned_bindings
                    .extend(later.live_bindings.iter().copied());
            }
            match self.check_cleanup(deferred) {
                Ok(body) => checked.extend(body),
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        self.cleanups = cleanups;
        self.pinned_bindings = pinned;
        result?;
        if !self.validating_deferred {
            for (frame_index, item_index, _) in pending {
                self.cleanups[frame_index][item_index].exercised = true;
            }
        }
        Ok(checked)
    }

    pub(super) fn return_cleanup(
        &mut self,
        offset: usize,
        value: Option<&Expression>,
    ) -> Result<ExitCleanup> {
        let protected_depth = self.protected_loans.len();
        if let Some(loan) = value
            .filter(|value| self.types.carries_borrow(value.ty))
            .and_then(|value| self.reference_origin(value))
        {
            self.protected_loans.push(loan);
        }
        let state = self.flow.clone();
        let borrowed = self.borrowed.clone();
        let error_tag = value.and_then(|v| {
            if self.types.result_parts(v.ty).is_some() {
                Some(1usize)
            } else if self.types.option_parts(v.ty).is_some() {
                Some(0usize)
            } else {
                None
            }
        });
        let known = if let Some(error_tag) = error_tag {
            value.and_then(|v| {
                let mut v = v;
                while let ExpressionKind::Reference(inner, _) = &v.kind {
                    v = inner;
                }
                if let ExpressionKind::Variant(tag, _) = v.kind {
                    Some(tag == error_tag)
                } else {
                    None
                }
            })
        } else {
            Some(false)
        };
        let has_errdefer = self.cleanups.iter().flatten().any(|d| d.error_only);
        let normal_result = if known == Some(true) {
            Ok(Vec::new())
        } else {
            (|| -> Result<Vec<Statement>> {
                let body = self.exit_cleanup(0, false)?;
                self.check_exit_obligations(0)?;
                Ok(body)
            })()
        };
        self.flow = state.clone();
        self.borrowed = borrowed.clone();
        let error_result = if known == Some(false) {
            Ok(Vec::new())
        } else {
            (|| -> Result<Vec<Statement>> {
                let body = self.exit_cleanup(0, true)?;
                self.check_exit_obligations(0)?;
                Ok(body)
            })()
        };
        self.flow = state;
        self.borrowed = borrowed;
        self.protected_loans.truncate(protected_depth);
        if known.is_none() && has_errdefer {
            match (&normal_result, &error_result) {
                (Err(_), Ok(_)) | (Ok(_), Err(_)) => {
                    return Err(Diagnostic::new(
                        offset,
                        "cannot return an unbranched Result while errdefer transfers resource ownership; propagate with try or match before returning Result.Ok(...) or Result.Err(...)",
                    ));
                }
                _ => {}
            }
        }
        Ok(ExitCleanup {
            normal: normal_result?,
            error: error_result?,
        })
    }

    pub(super) fn finish_cleanup(&mut self, exits: bool) -> Result<Vec<Statement>> {
        let depth = self.cleanups.len() - 1;
        let result = if exits {
            Ok(Vec::new())
        } else {
            let body = self.exit_cleanup(depth, false)?;
            self.check_exit_obligations(self.scopes.len() - 1)?;
            Ok(body)
        };
        let frame = self.cleanups.pop().unwrap();
        let body = result?;
        if !self.validating_deferred {
            let unexercised: Vec<_> = frame.into_iter().filter(|d| !d.exercised).collect();
            if !unexercised.is_empty() {
                let state = self.flow.clone();
                let borrowed = self.borrowed.clone();
                let pinned = self.pinned_bindings.clone();
                let outer: std::collections::BTreeSet<_> = self
                    .cleanups
                    .iter()
                    .flatten()
                    .flat_map(|deferred| deferred.live_bindings.iter().copied())
                    .collect();
                let mut validation = Ok(());
                for (index, deferred) in unexercised.iter().rev().enumerate() {
                    self.flow = deferred.registration_flow.clone();
                    self.borrowed.clone_from(&deferred.registration_borrowed);
                    self.pinned_bindings = pinned.clone();
                    self.pinned_bindings.extend(outer.iter().copied());
                    self.pinned_bindings
                        .extend(self.bindings_for_names(&self.live_names));
                    for later in unexercised.iter().rev().skip(index + 1) {
                        self.pinned_bindings
                            .extend(later.live_bindings.iter().copied());
                    }
                    if let Err(error) = self.check_cleanup(deferred) {
                        validation = Err(error);
                        break;
                    }
                }
                self.flow = state;
                self.borrowed = borrowed;
                self.pinned_bindings = pinned;
                validation?;
            }
        }
        Ok(body)
    }
}

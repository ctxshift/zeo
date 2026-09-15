//! Resolve deferred names at registration and validate reads at each real exit.
use super::*;

#[derive(Clone)]
pub(super) struct Deferred<'a> {
    body: &'a [syntax::Statement],
    scopes: Vec<HashMap<String, Binding>>,
    error_only: bool,
    unsafe_depth: usize,
    moves: Vec<ownership::Move>,
    pub(super) live_bindings: std::collections::BTreeSet<usize>,
}

impl<'a> Checker<'a> {
    pub(super) fn check_loop_obligations(&self) -> Result<()> {
        let frame = self.loops.last().unwrap();
        if let Some(binding) = self
            .scopes
            .iter()
            .flat_map(|scope| scope.values())
            .find(|binding| {
                binding.id < frame.locals
                    && self
                        .flow
                        .has_new_move(&frame.entry, binding.id, binding.ty, self.types)
            })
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
            .find(|binding| {
                binding.id < frame.locals
                    && self
                        .flow
                        .has_new_owner(&frame.entry, binding.id, binding.ty, self.types)
            })
        {
            return Err(Diagnostic::new(
                binding.offset,
                "unreleased resource crosses a loop iteration; release or transfer it before continuing",
            ));
        }
        Ok(())
    }

    pub(super) fn check_exit_obligations(&self, depth: usize) -> Result<()> {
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
        body: &'a [syntax::Statement],
        error_only: bool,
    ) -> Result<()> {
        let mut deferred = Deferred {
            body,
            scopes: self.scopes.clone(),
            error_only,
            unsafe_depth: self.unsafe_depth,
            moves: Vec::new(),
            live_bindings: self.bindings_for_names(
                &liveness::boundaries(body, &Default::default(), &Default::default())[0],
            ),
        };
        // Even a defer with no reachable execution must receive type checks.
        // Initialization is checked against the state at execution, below.
        let state = self.flow.clone();
        let validating = self.validating_deferred;
        self.validating_deferred = true;
        let move_depth = self.deferred_moves.len();
        let result = self.check_cleanup(&deferred);
        deferred.moves = self.deferred_moves.split_off(move_depth);
        self.flow = state;
        self.validating_deferred = validating;
        result?;
        self.cleanups.last_mut().unwrap().push(deferred);
        Ok(())
    }

    fn check_cleanup(&mut self, deferred: &Deferred<'a>) -> Result<Vec<Statement>> {
        let active_bindings: std::collections::BTreeSet<_> = self
            .scopes
            .iter()
            .take(deferred.scopes.len())
            .flat_map(|scope| scope.values().map(|binding| binding.id))
            .collect();
        let borrowed = self.borrowed.clone();
        self.borrowed.retain(|id, _| active_bindings.contains(id));
        let scopes = std::mem::replace(&mut self.scopes, deferred.scopes.clone());
        let in_deferred = self.in_deferred;
        let unsafe_depth = self.unsafe_depth;
        self.unsafe_depth = deferred.unsafe_depth;
        let loop_boundary = self.loop_boundary;
        self.in_deferred = true;
        self.loop_boundary = self.loops.len();
        let live_names = std::mem::take(&mut self.live_names);
        let checked = self.block(deferred.body);
        self.live_names = live_names;
        self.loop_boundary = loop_boundary;
        self.in_deferred = in_deferred;
        self.unsafe_depth = unsafe_depth;
        self.scopes = scopes;
        self.borrowed = borrowed;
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
        let pending: Vec<_> = self.cleanups[depth..]
            .iter()
            .rev()
            .flat_map(|frame| frame.iter().rev())
            .filter(|defer| error || !defer.error_only)
            .cloned()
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
        for (index, deferred) in pending.iter().enumerate() {
            self.pinned_bindings = pinned.clone();
            self.pinned_bindings.extend(outer.iter().copied());
            self.pinned_bindings
                .extend(self.bindings_for_names(&self.live_names));
            for later in &pending[index + 1..] {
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
        Ok(checked)
    }

    pub(super) fn return_cleanup(&mut self, value: Option<&Expression>) -> Result<ExitCleanup> {
        let protected_depth = self.protected_loans.len();
        if let Some(loan) = value.and_then(|value| self.reference_origin(value)) {
            self.protected_loans.push(loan);
        }
        let state = self.flow.clone();
        let result = value.is_some_and(|v| self.types.result_parts(v.ty).is_some());
        let known = if result {
            value.and_then(|v| {
                let mut v = v;
                while let ExpressionKind::Reference(inner, _) = &v.kind {
                    v = inner;
                }
                if let ExpressionKind::Variant(tag, _) = v.kind {
                    Some(tag == 1)
                } else {
                    None
                }
            })
        } else {
            Some(false)
        };
        let normal = if known != Some(true) {
            let body = self.exit_cleanup(0, false)?;
            self.check_exit_obligations(0)?;
            body
        } else {
            Vec::new()
        };
        self.flow = state.clone();
        let error = if known != Some(false) {
            let body = self.exit_cleanup(0, true)?;
            self.check_exit_obligations(0)?;
            body
        } else {
            Vec::new()
        };
        self.flow = state;
        self.protected_loans.truncate(protected_depth);
        Ok(ExitCleanup { normal, error })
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
        self.cleanups.pop();
        result
    }
}

//! Resolve deferred names at registration and validate reads at each real exit.
use super::*;

#[derive(Clone)]
pub(super) struct Deferred<'a> {
    body: &'a [syntax::Statement],
    scopes: Vec<HashMap<String, Binding>>,
    error_only: bool,
}

impl<'a> Checker<'a> {
    pub(super) fn check_loop_results(&self) -> Result<()> {
        let frame = self.loops.last().unwrap();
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
        Ok(())
    }

    pub(super) fn check_pending_results(&self, depth: usize) -> Result<()> {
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
        let deferred = Deferred {
            body,
            scopes: self.scopes.clone(),
            error_only,
        };
        // Even a defer with no reachable execution must receive type checks.
        // Initialization is checked against the state at execution, below.
        let state = self.flow.clone();
        let validating = self.validating_deferred;
        self.validating_deferred = true;
        let result = self.check_cleanup(&deferred);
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
        let loop_boundary = self.loop_boundary;
        self.in_deferred = true;
        self.loop_boundary = self.loops.len();
        let checked = self.block(deferred.body);
        self.loop_boundary = loop_boundary;
        self.in_deferred = in_deferred;
        self.scopes = scopes;
        self.borrowed = borrowed;
        checked.map(|(body, _)| body)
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
        for deferred in pending {
            checked.extend(self.check_cleanup(&deferred)?);
        }
        Ok(checked)
    }

    pub(super) fn return_cleanup(&mut self, value: Option<&Expression>) -> Result<ExitCleanup> {
        let state = self.flow.clone();
        let result = value.is_some_and(|v| self.types.result_parts(v.ty).is_some());
        let known = if result {
            value.and_then(|v| {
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
            self.check_pending_results(0)?;
            body
        } else {
            Vec::new()
        };
        self.flow = state.clone();
        let error = if known != Some(false) {
            let body = self.exit_cleanup(0, true)?;
            self.check_pending_results(0)?;
            body
        } else {
            Vec::new()
        };
        self.flow = state;
        Ok(ExitCleanup { normal, error })
    }

    pub(super) fn finish_cleanup(&mut self, exits: bool) -> Result<Vec<Statement>> {
        let depth = self.cleanups.len() - 1;
        let result = if exits {
            Ok(Vec::new())
        } else {
            let body = self.exit_cleanup(depth, false)?;
            self.check_pending_results(self.scopes.len() - 1)?;
            Ok(body)
        };
        self.cleanups.pop();
        result
    }
}

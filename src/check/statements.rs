//! Statement flow and definite initialization across structured exits.
use super::*;

impl<'a> Checker<'a> {
    pub(super) fn block(
        &mut self,
        statements: &'a [syntax::Statement],
    ) -> Result<(Vec<Statement>, bool)> {
        self.scopes.push(HashMap::new());
        let result = self.statements(statements);
        for binding in self.scopes.pop().unwrap().values() {
            self.borrowed.remove(&binding.id);
        }
        result
    }

    pub(super) fn statements(
        &mut self,
        statements: &'a [syntax::Statement],
    ) -> Result<(Vec<Statement>, bool)> {
        self.cleanups.push(Vec::new());
        let mut checked = Vec::new();
        let mut returns = false;
        let mut exit_state = None;
        for statement in statements {
            let mut exits = false;
            let ignored_breaks = returns.then(|| {
                self.loops
                    .iter()
                    .map(|frame| frame.breaks.len())
                    .collect::<Vec<_>>()
            });
            checked.push(match statement {
                S::Unsafe(body) => {
                    self.unsafe_depth += 1;
                    let result = self.block(body);
                    self.unsafe_depth -= 1;
                    let (body, body_returns) = result?;
                    exits = body_returns;
                    Statement::Block(body)
                }
                S::Defer { token, error_only, body } => {
                    if *error_only && self.types.result_parts(self.result).is_none() { return Err(Diagnostic::new(token.offset, "errdefer requires a function returning Result")); }
                    self.register_cleanup(body, *error_only)?;
                    continue;
                }
                S::Local {
                    name,
                    mutable,
                    ty,
                    value,
                } => {
                    let expected = ty.as_ref().map(|t| self.types.resolve(self.project, self.file, t)).transpose()?;
                    let Some(value) = value else {
                        let expected = expected.ok_or_else(|| Diagnostic::new(name.offset, "uninitialized local requires an explicit type"))?;
                        self.types.value_type(expected, name)?;
                        let id = self.bind(name, expected, *mutable, ty.as_ref().unwrap().token.offset)?;
                        checked.push(Statement::Uninitialized(id, expected));
                        continue;
                    };
                    let value_span = value.span();
                    let value = self.expression_with(value, expected)?;
                    self.pending_values.clear();
                    if value.ty == Type::Void {
                        return Err(Diagnostic::new(
                            name.offset,
                            "void bindings are not supported",
                        ));
                    }
                    if let Some(token) = ty {
                        self.require(value.ty, expected.unwrap(), value_span)
                            .map_err(|e| e.local(token.token.offset, "binding type declared here"))?;
                    }
                    let id = self.bind(
                            name,
                            value.ty,
                            *mutable,
                            ty.as_ref().map_or(name.offset, |token| token.token.offset),
                        )?;
                    if self.types.is_reference(value.ty) {
                        if *mutable { return Err(Diagnostic::new(name.offset, "local shared references must use const until general lifetime checking is available")); }
                        let root = self.reference_origin(&value).expect("local borrow origin");
                        self.borrowed.insert(id, root);
                    }
                    self.flow.initialize(id, &[], value.ty, self.types);
                    Statement::Local(id, value)
                }
                S::Return(token, value) => {
                    if self.in_deferred { return Err(Diagnostic::new(token.offset, "deferred code cannot return from the enclosing function")); }
                    let value_span = value
                        .as_ref()
                        .map_or(token.offset..token.end, |value| value.span());
                    let value = value
                        .as_ref()
                        .map(|value| self.expression_with(value, Some(self.result)))
                        .transpose()?;
                    self.require(
                        value.as_ref().map_or(Type::Void, |value| value.ty),
                        self.result,
                        value_span,
                    )
                    .map_err(|e| e.local(self.result_offset, "return type declared here"))?;
                    exits = true;
                    self.pending_values.clear();
                    let cleanup = self.return_cleanup(value.as_ref())?;
                    Statement::Return { value, cleanup }
                }
                S::If(condition, yes, no) => {
                    let condition = self.condition(condition)?;
                    let before = self.flow.clone();
                    let (yes, yes_returns) = self.block(yes)?;
                    let after_yes = self.flow.clone();
                    self.flow = before;
                    let (no, no_returns) = self.block(no)?;
                    self.flow = match (yes_returns, no_returns) {
                        (true, false) => self.flow.clone(),
                        (false, true) => after_yes,
                        _ => after_yes.merge(&self.flow),
                    };
                    exits = yes_returns && no_returns;
                    Statement::If(condition, yes, no)
                }
                S::While(condition, body) => {
                    let before_condition = self.flow.clone();
                    let condition = self.condition(condition)?;
                    if let Some(binding) = self.scopes.iter().flat_map(|scope| scope.values()).find(|binding| self.flow.has_new_move(&before_condition, binding.id, binding.ty, self.types)) {
                        return Err(Diagnostic::new(binding.offset, "loop condition cannot consume an outer resource; use a loop body with explicit break"));
                    }
                    let before = self.flow.clone();
                    self.loops.push(Loop { locals: self.next_local, cleanup_depth: self.cleanups.len(), scope_depth: self.scopes.len(), entry: before.clone(), breaks: Vec::new() });
                    let (body, exits) = self.block(body)?;
                    if !exits { self.check_loop_obligations()?; }
                    let frame = self.loops.pop().unwrap();
                    self.flow = if exits { before } else { before.merge(&self.flow) };
                    for exit in frame.breaks { self.flow = self.flow.merge(&exit); }
                    Statement::While(condition, body)
                }
                S::Break(token) | S::Continue(token) => {
                    if self.loops.len() == self.loop_boundary {
                        return Err(Diagnostic::new(token.offset, "loop control outside a loop"));
                    }
                    exits = true;
                    let depth = self.loops.last().unwrap().cleanup_depth;
                    let scope_depth = self.loops.last().unwrap().scope_depth;
                    let mut cleanup = self.exit_cleanup(depth, false)?;
                    self.check_exit_obligations(scope_depth)?;
                    if matches!(statement, S::Continue(_)) { self.check_loop_obligations()?; }
                    else { self.loops.last_mut().unwrap().breaks.push(self.flow.clone()); }
                    cleanup.push(if matches!(statement, S::Break(_)) { Statement::Break } else { Statement::Continue });
                    Statement::Block(cleanup)
                }
                S::Block(body) => {
                    let (body, body_returns) = self.block(body)?;
                    exits = body_returns;
                    Statement::Block(body)
                }
                S::Match(value, arms) => {
                    let checked = self.expression(value)?;
                    self.pending_values.clear();
                    if self.types.owns_resources(checked.ty) && arms.iter().any(|arm| arm.guard.is_some() || arm.name.text == "_") {
                        return Err(Diagnostic::new(value.token.offset, "owning match must handle every variant without guards or discarding fallback"));
                    }
                    let variants = self.types.variants(checked.ty, &value.token)?.len();
                    let before = self.flow.clone();
                    let mut after: Option<flow::State> = None;
                    let mut covered = vec![false; variants];
                    let mut result = Vec::new();
                    for arm in arms {
                        self.flow = before.clone();
                        self.scopes.push(HashMap::new());
                        let (tag, payload) = if arm.name.text == "_" { (None, None) }
                        else {
                            let (ty, tag, variant) = self.types.variant(self.project, self.file, &arm.name, Some(checked.ty))?
                                .ok_or_else(|| Diagnostic::new(arm.name.offset, "expected a variant of the matched type"))?;
                            self.require(ty, checked.ty, arm.name.offset..arm.name.end)?;
                            (Some(tag), variant.payload)
                        };
                        if tag.is_some_and(|tag| covered[tag]) || covered.iter().all(|c| *c) { return Err(Diagnostic::new(arm.name.offset, "unreachable match arm")); }
                        let bindings = self.pattern_bindings(arm, payload)?;
                        let guard = arm.guard.as_ref().map(|g| self.condition(g)).transpose()?;
                        let (body, exits) = self.statements(&arm.body)?;
                        for binding in self.scopes.pop().unwrap().values() { self.borrowed.remove(&binding.id); }
                        if !exits { after = Some(after.map_or_else(|| self.flow.clone(), |state| state.merge(&self.flow))); }
                        if guard.is_none() {
                            if let Some(tag) = tag { covered[tag] = true; } else { covered.fill(true); }
                        }
                        result.push(Arm { tag, bindings, guard, body });
                    }
                    if covered.iter().any(|c| !c) { return Err(Diagnostic::new(value.token.offset, "non-exhaustive match: cover every variant or add an unguarded fallback").end(value.token.end)); }
                    exits = after.is_none();
                    self.flow = after.unwrap_or(before);
                    Statement::Match(checked, result)
                }
                S::Expression(value) => {
                    let checked = self.expression(value)?;
                    if self.types.owns_resources(checked.ty) { return Err(Diagnostic::new(value.token.offset, "expression leaves an unreleased resource owner")); }
                    if self.types.contains_result(checked.ty) { return Err(Diagnostic::new(value.token.offset, "Result must be handled, propagated, or explicitly discarded with _ = value")); }
                    Statement::Expression(checked)
                }
            });
            if let Some(lengths) = ignored_breaks {
                for (frame, length) in self.loops.iter_mut().zip(lengths) {
                    frame.breaks.truncate(length);
                }
            }
            if exits && !returns {
                exit_state = Some(self.flow.clone());
            }
            returns |= exits;
        }
        // Unreachable syntax is still checked, but cannot establish facts on a
        // reachable exit (in particular, after break or continue).
        if let Some(state) = exit_state {
            self.flow = state;
        }
        checked.extend(self.finish_cleanup(returns)?);
        Ok((checked, returns))
    }
}

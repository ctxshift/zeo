//! Statement flow and definite initialization across structured exits.
use super::{
    Arm, Binding, Checker, Diagnostic, ExprBlock, Expression, ExpressionKind, HashMap, Integer,
    Loop, Result, ReturnMode, S, Statement, Token, Type, VerificationBarrier, borrow, flow,
    liveness, places, syntax,
};
use std::collections::BTreeSet;

use super::comptime_values::ComptimeEval;

pub(super) enum ComptimeCondition {
    Known(bool),
    Abstract(Expression),
}

impl Checker<'_> {
    pub(super) fn liveness_ctx(&self) -> liveness::Context<'_> {
        liveness::Context::new(self.project, self.file, &self.scopes, &self.constant_values)
    }

    pub(super) fn try_eval_comptime_bool(
        &self,
        condition: &syntax::Expression,
    ) -> Result<Option<bool>> {
        crate::constants::try_eval_comptime_bool_with(self.project, self.file, condition, &|name| {
            liveness::local_constant(&self.scopes, &self.constant_values, name)
        })
    }

    pub(super) fn eval_comptime_condition(
        &mut self,
        condition: &syntax::Expression,
    ) -> Result<ComptimeCondition> {
        if let Some(taken) = self.try_eval_comptime_bool(condition)? {
            return Ok(ComptimeCondition::Known(taken));
        }
        let barrier_base = self.folded_verification_barriers.len();
        let checked = self.condition(condition)?;
        match self.eval_comptime_expr(&checked) {
            ComptimeEval::Known(crate::constants::Data::Bool(taken)) => {
                self.folded_verification_barriers.truncate(barrier_base);
                Ok(ComptimeCondition::Known(taken))
            }
            ComptimeEval::Abstract if self.abstract_validation => {
                Ok(ComptimeCondition::Abstract(checked))
            }
            _ => Err(Diagnostic::new(
                condition.token.offset,
                "comptime if requires a compile-time boolean condition",
            )),
        }
    }

    fn if_branches(
        &mut self,
        condition: Expression,
        yes: &[syntax::Statement],
        no: &[syntax::Statement],
    ) -> Result<(Statement, bool)> {
        let before = self.flow.clone();
        let before_borrowed = self.borrowed.clone();
        let (yes, yes_returns) = self.block(yes)?;
        let after_yes = self.flow.clone();
        let after_yes_borrowed = self.borrowed.clone();
        self.flow = before;
        self.borrowed = before_borrowed.clone();
        let (no, no_returns) = self.block(no)?;
        self.flow = match (yes_returns, no_returns) {
            (true, false) => self.flow.clone(),
            (false, true) => after_yes,
            _ => after_yes.merge(&self.flow),
        };
        match (yes_returns, no_returns) {
            (true, false) => {}
            (false, true) => self.borrowed = after_yes_borrowed,
            (false, false) => {
                let after_no_borrowed = std::mem::take(&mut self.borrowed);
                self.merge_borrowed(&[after_yes_borrowed, after_no_borrowed]);
            }
            (true, true) => self.borrowed = before_borrowed,
        }
        Ok((Statement::If(condition, yes, no), yes_returns && no_returns))
    }

    pub(super) fn block(
        &mut self,
        statements: &[syntax::Statement],
    ) -> Result<(Vec<Statement>, bool)> {
        // Continuation names refer to the enclosing scope, even if this block
        // shadows them. Preserve those binding identities through the block.
        let pinned = self.pinned_bindings.clone();
        let shadowed = statements
            .iter()
            .filter_map(|statement| {
                if let S::Local { name, .. } = statement {
                    Some(name.text.clone())
                } else {
                    None
                }
            })
            .filter(|name| self.live_names.contains(name))
            .collect();
        self.pinned_bindings
            .extend(self.bindings_for_names(&shadowed));
        self.scopes.push(HashMap::new());
        let result = self.statements(statements);
        let popped: Vec<_> = self.scopes.pop().unwrap().into_values().collect();
        for binding in &popped {
            self.borrowed.remove(&binding.id);
            self.constant_values.remove(&binding.id);
            self.binding_lifetimes.remove(&binding.id);
        }
        self.pinned_bindings = pinned;
        let (body, exits) = result?;
        if !exits {
            self.check_scope_escape(&popped)?;
        }
        Ok((body, exits))
    }

    pub(super) fn block_expr(
        &mut self,
        block: &syntax::Block,
        expected: Option<Type>,
    ) -> Result<(ExprBlock, bool)> {
        let pinned = self.pinned_bindings.clone();
        let shadowed = block
            .statements
            .iter()
            .filter_map(|statement| {
                if let S::Local { name, .. } = statement {
                    Some(name.text.clone())
                } else {
                    None
                }
            })
            .filter(|name| self.live_names.contains(name))
            .collect();
        self.pinned_bindings
            .extend(self.bindings_for_names(&shadowed));
        self.scopes.push(HashMap::new());
        let result = self.statements_with_tail(&block.statements, block.tail.as_deref(), expected);
        let popped: Vec<_> = self.scopes.pop().unwrap().into_values().collect();
        for binding in &popped {
            self.borrowed.remove(&binding.id);
            self.constant_values.remove(&binding.id);
            self.binding_lifetimes.remove(&binding.id);
        }
        self.pinned_bindings = pinned;
        let (expr_block, exits) = result?;
        if !exits {
            self.check_scope_escape(&popped)?;
            if let Some(tail) = &expr_block.tail {
                self.check_expr_scope_escape(
                    tail,
                    &popped,
                    block.tail.as_ref().map_or(0, |t| t.token.offset),
                )?;
            }
        }
        Ok((expr_block, exits))
    }

    pub(super) fn check_expr_scope_escape(
        &self,
        expr: &Expression,
        popped: &[Binding],
        offset: usize,
    ) -> Result<()> {
        if popped.is_empty() {
            return Ok(());
        }
        let popped_ids: std::collections::BTreeSet<usize> = popped.iter().map(|b| b.id).collect();
        if self.types.carries_borrow(expr.ty)
            && let Some(loan) = self.reference_origin(expr)
            && loan.origins.iter().any(
                |origin| matches!(origin.root, borrow::Root::Local(id) if popped_ids.contains(&id)),
            )
        {
            return Err(Diagnostic::new(
                offset,
                "borrow cannot outlive its referent scope",
            ));
        }
        Ok(())
    }

    pub(super) fn statements(
        &mut self,
        statements: &[syntax::Statement],
    ) -> Result<(Vec<Statement>, bool)> {
        let (mut expr_block, exits) = self.statements_with_tail(statements, None, None)?;
        expr_block.statements.extend(expr_block.cleanup);
        Ok((expr_block.statements, exits))
    }

    pub(super) fn statements_with_tail(
        &mut self,
        statements: &[syntax::Statement],
        tail: Option<&syntax::Expression>,
        expected: Option<Type>,
    ) -> Result<(ExprBlock, bool)> {
        // Earlier operands of an enclosing expression stay pending across this
        // block. Each statement and the block's tail consume their own values.
        let pending_depth = self.pending_values.len();
        let enclosing_unreachable = self.checking_unreachable;
        self.cleanups.push(Vec::new());
        let mut checked = Vec::new();
        let mut returns = false;
        let mut exit_state = None;
        let continuation = self.live_names.clone();
        let loop_frames: Vec<_> = self
            .loops
            .iter()
            .filter(|frame| frame.accepts_control)
            .map(|frame| frame.live.clone())
            .collect();
        let liveness = self.liveness_ctx();
        let mut after_statements = continuation.clone();
        if let Some(tail) = tail {
            liveness::expression_with_loops(liveness, tail, &mut after_statements, &loop_frames);
        }
        let boundaries =
            liveness::boundaries(liveness, statements, &after_statements, &loop_frames);
        for (index, statement) in statements.iter().enumerate() {
            let barrier_base = self.folded_verification_barriers.len();
            self.checking_unreachable = enclosing_unreachable || returns;
            self.live_names.clone_from(&boundaries[index + 1]);
            self.activate_borrows(&boundaries[index]);
            let mut exits = false;
            let ignored_breaks = returns.then(|| {
                self.loops
                    .iter()
                    .map(|frame| {
                        (
                            frame.breaks.len(),
                            frame.break_borrowed.len(),
                            frame.continue_borrowed.len(),
                        )
                    })
                    .collect::<Vec<_>>()
            });
            // A diverging operand can erase a dispatch or tail-return directive.
            let mut erased_directive = None;
            checked.push(match statement {
                S::Unsafe(body) => {
                    self.unsafe_depth += 1;
                    let result = self.block(body);
                    self.unsafe_depth -= 1;
                    let (body, body_returns) = result?;
                    exits = body_returns;
                    Statement::Unsafe(body)
                }
                S::Defer { token, error_only, body } => {
                    if *error_only
                        && self.types.result_parts(self.result).is_none()
                        && self.types.option_parts(self.result).is_none()
                    {
                        return Err(Diagnostic::new(
                            token.offset,
                            "errdefer requires a function returning Result or Option",
                        ));
                    }
                    self.register_cleanup(body, *error_only)?;
                    Statement::VerificationBarrier(VerificationBarrier::Defer, token.offset)
                }
                S::Local {
                    name,
                    mutable,
                    ty,
                    value,
                } => {
                    let expected = ty.as_ref().map(|t| self.resolve_local_type(t)).transpose()?;
                    if let Some(ty) = ty {
                        let mut resolved_ty = ty.clone();
                        self.replace_local_lengths(&mut resolved_ty)?;
                        self.lifetimes.validate_local(
                            self.project,
                            self.file,
                            self.types,
                            &resolved_ty,
                        )?;
                    }
                    let Some(value) = value else {
                        let expected = expected.ok_or_else(|| Diagnostic::new(name.offset, "uninitialized local requires an explicit type"))?;
                        self.types.value_type(expected, name)?;
                        let id = self.bind(name, expected, *mutable, ty.as_ref().unwrap().token.offset)?;
                        if let Some(token) = ty {
                            self.binding_lifetimes.insert(id, token.clone());
                        }
                        checked.push(Statement::Uninitialized(id, expected));
                        continue;
                    };
                    let value_span = value.span();
                    let value = self.expression_with(value, expected)?;
                    self.temporary_loans.clear();
                    if value.ty == Type::Void {
                        return Err(Diagnostic::new(
                            name.offset,
                            "void bindings are not supported",
                        ));
                    }
                    if let Some(token) = ty {
                        self.require(value.ty, expected.unwrap(), value_span)
                            .map_err(|e| e.local(token.token.offset, "binding type declared here"))?;
                        self.check_local_lifetime(token, &value)?;
                    }
                    let id = self.bind(
                            name,
                            value.ty,
                            *mutable,
                            ty.as_ref().map_or(name.offset, |token| token.token.offset),
                        )?;
                    if let Some(token) = ty {
                        self.binding_lifetimes.insert(id, token.clone());
                    }
                    if self.types.carries_borrow(value.ty) {
                        let root = self.reference_origin(&value).expect("local borrow origin");
                        self.borrowed.insert(id, root);
                        self.active_bindings.insert(id);
                    }
                    self.flow.initialize(id, &[], value.ty, self.types);
                    if !*mutable {
                        match self.eval_comptime_expr(&value) {
                            ComptimeEval::Known(constant) => { self.constant_values.insert(id, constant); }
                            ComptimeEval::Abstract => { self.abstract_comptime_locals.insert(id); }
                            ComptimeEval::Invalid => {}
                        }
                    }
                    Statement::Local(id, value)
                }
                S::Return(token, value) => {
                    if self.in_deferred { return Err(Diagnostic::new(token.offset, "deferred code cannot return from the enclosing function")); }
                    let value_span = value
                        .as_ref()
                        .map_or(token.offset..token.end, crate::syntax::Expression::span);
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
                    self.pending_values.truncate(pending_depth);
                    self.temporary_loans.clear();
                    match value {
                        Some(value) if value.diverges() => Statement::Expression(value),
                        value => {
                            self.check_pending_jump(0, "return")?;
                            if let Some(value) = &value { self.check_return_borrow(value, token.offset)?; }
                            let cleanup = self.return_cleanup(token.offset, value.as_ref())?;
                            Statement::Return { value, cleanup, mode: ReturnMode::Ordinary }
                        }
                    }
                }
                S::TailReturn(token, value) => {
                    if self.in_deferred { return Err(Diagnostic::new(token.offset, "deferred code cannot return from the enclosing function")); }
                    if self.asynchronous {
                        return Err(Diagnostic::new(token.offset, "tail return is not supported in async functions"));
                    }
                    let value_span = value.span();
                    let checked = self.expression_with(value, Some(self.result))?;
                    let (ExpressionKind::Call(_, arguments)
                        | ExpressionKind::CallbackCall { arguments, .. }) = &checked.kind
                    else {
                        return Err(Diagnostic::new(
                            value_span.start,
                            "tail return requires a direct or callback function call",
                        )
                        .end(value_span.end));
                    };
                    self.require(checked.ty, self.result, value_span)
                        .map_err(|e| e.local(self.result_offset, "return type declared here"))?;
                    exits = true;
                    self.pending_values.truncate(pending_depth);
                    self.temporary_loans.clear();
                    if checked.diverges() {
                        erased_directive = Some((VerificationBarrier::TailReturn, token.offset));
                        Statement::Expression(checked)
                    } else {
                        self.check_pending_jump(0, "return")?;
                        self.check_return_borrow(&checked, token.offset)?;
                        let cleanup = self.return_cleanup(token.offset, Some(&checked))?;
                        if !cleanup.normal.is_empty() || !cleanup.error.is_empty() {
                            return Err(Diagnostic::new(
                                token.offset,
                                "tail return cannot be used with deferred cleanup or local resource drops",
                            ));
                        }
                        let mode = if arguments.iter().all(|argument| self.tail_argument_outlives_frame(argument)) {
                            ReturnMode::Tail
                        } else {
                            ReturnMode::TailKeepFrame
                        };
                        Statement::Return { value: Some(checked), cleanup, mode }
                    }
                }
                S::If {
                    comptime,
                    condition,
                    yes,
                    no,
                } => {
                    let (statement, returns) = if *comptime {
                        match self.eval_comptime_condition(condition)? {
                            ComptimeCondition::Known(taken) => {
                                let (branch, returns) = self.block(if taken { yes } else { no })?;
                                (Statement::Block(branch), returns)
                            }
                            ComptimeCondition::Abstract(condition) => {
                                use super::deferred_specializations::statements_have_deferred_specialization;
                                let yes_deferred = statements_have_deferred_specialization(yes);
                                let no_deferred = statements_have_deferred_specialization(no);
                                if yes_deferred || no_deferred {
                                    let (yes, yes_returns) = if yes_deferred { (Vec::new(), true) } else { self.block(yes)? };
                                    let (no, no_returns) = if no_deferred { (Vec::new(), true) } else { self.block(no)? };
                                    (Statement::If(condition, yes, no), yes_returns && no_returns)
                                } else {
                                    self.if_branches(condition, yes, no)?
                                }
                            }
                        }
                    } else {
                        let condition = self.condition(condition)?;
                        self.if_branches(condition, yes, no)?
                    };
                    exits = returns;
                    statement
                }
                S::While(label, condition, body) => {
                    let condition_offset = condition.token.offset;
                    let after_loop = self.live_names.clone();
                    let label_text = label.as_ref().map(|token| token.text.clone());
                    let outer_frames: Vec<_> =
                        self.loops.iter().filter(|frame| frame.accepts_control).map(|frame| frame.live.clone()).collect();
                    let header = liveness::loop_header(
                        self.liveness_ctx(),
                        label_text.as_deref(),
                        condition,
                        body,
                        &after_loop,
                        &outer_frames,
                    );
                    let before_condition = self.flow.clone();
                    let before_borrowed = self.borrowed.clone();
                    let loop_id = self.next_loop_id;
                    self.next_loop_id += 1;
                    let entry_borrowed = self.loop_entry_loans();
                    self.loops.push(Loop {
                        id: loop_id,
                        label: label_text.clone(),
                        targeted: false,
                        accepts_control: false,
                        live: liveness::LoopNames { label: label_text, on_break: after_loop.clone(), on_continue: header.clone() },
                        locals: self.next_local,
                        cleanup_depth: self.cleanups.len(),
                        scope_depth: self.scopes.len(),
                        pending_depth,
                        entry: before_condition.clone(),
                        breaks: Vec::new(),
                        before_borrowed: entry_borrowed,
                        break_borrowed: Vec::new(),
                        continue_borrowed: Vec::new(),
                        accesses: Vec::new(),
                        returned_loans: Vec::new(),
                        payload_sources: std::collections::BTreeMap::new(),
                    });
                    self.live_names = header;
                    let checked = (|| {
                        let condition = self.condition(condition)?;
                        if let Some(binding) = self
                            .scopes
                            .iter()
                            .flat_map(|scope| scope.values())
                            .filter(|binding| {
                                self.flow.has_new_move(
                                    &before_condition,
                                    binding.id,
                                    binding.ty,
                                    self.types,
                                )
                            })
                            .min_by_key(|binding| binding.offset)
                        {
                            return Err(Diagnostic::new(binding.offset, "loop condition cannot consume an outer resource; use a loop body with explicit break"));
                        }
                        let before = self.flow.clone();
                        let frame = self.loops.last_mut().expect("checked while condition");
                        frame.break_borrowed.push(self.borrowed.clone());
                        frame.entry = before.clone();
                        frame.accepts_control = true;
                        let (body, exits) = self.block(body)?;
                        if !exits {
                            self.check_loop_obligations(self.loops.len() - 1)?;
                        }
                        self.finish_loop_borrows(!exits, condition_offset)?;
                        Ok((condition, before, body, exits))
                    })();
                    self.live_names = after_loop;
                    let frame = self.loops.pop().expect("checked while loop");
                    let (condition, before, body, exits) = match checked {
                        Ok(checked) => checked,
                        Err(err) => {
                            self.borrowed = before_borrowed;
                            return Err(err);
                        }
                    };
                    self.flow = if exits { before } else { before.merge(&self.flow) };
                    for exit in frame.breaks { self.flow = self.flow.merge(&exit); }
                    self.merge_borrowed(&frame.break_borrowed);
                    Statement::While { id: frame.id, targeted: frame.targeted, condition, body }
                }
                S::For {
                    label,
                    var,
                    start,
                    end,
                    inclusive,
                    body,
                } => {
                    let loop_offset = var.offset;
                    let after_loop = self.live_names.clone();
                    let label_text = label.as_ref().map(|token| token.text.clone());
                    let outer_frames: Vec<_> =
                        self.loops.iter().filter(|frame| frame.accepts_control).map(|frame| frame.live.clone()).collect();
                    let header = liveness::for_header(
                        self.liveness_ctx(),
                        label_text.as_deref(),
                        &var.text,
                        body,
                        &after_loop,
                        &outer_frames,
                    );
                    let usize_ty = Type::Integer(Integer {
                        signed: false,
                        bits: self.project.settings.pointer_bits,
                        index: true,
                    });
                    let context = self
                        .hint(start)
                        .or_else(|| self.hint(end))
                        .or(Some(usize_ty));
                    let start_expr = self.expression_with(start, context)?;
                    if !matches!(start_expr.ty, Type::Integer(_)) {
                        return Err(Diagnostic::new(
                            start.span().start,
                            "for loop bounds must be integers",
                        )
                        .end(start.span().end));
                    }
                    let end_expr = self.expression_with(end, Some(start_expr.ty))?;
                    self.require(end_expr.ty, start_expr.ty, end.span())?;
                    let before = self.flow.clone();
                    let before_borrowed = self.borrowed.clone();
                    let pinned = self.pinned_bindings.clone();
                    if after_loop.contains(&var.text) {
                        let mut shadowed = std::collections::BTreeSet::new();
                        shadowed.insert(var.text.clone());
                        self.pinned_bindings
                            .extend(self.bindings_for_names(&shadowed));
                    }
                    self.scopes.push(HashMap::new());
                    let var_id = self.bind(var, start_expr.ty, false, var.offset)?;
                    self.flow
                        .initialize(var_id, &[], start_expr.ty, self.types);
                    let loop_id = self.next_loop_id;
                    self.next_loop_id += 1;
                    let entry_borrowed = self.loop_entry_loans();
                    self.loops.push(Loop {
                        id: loop_id,
                        label: label_text.clone(),
                        targeted: false,
                        accepts_control: true,
                        live: liveness::LoopNames {
                            label: label_text,
                            on_break: after_loop.clone(),
                            on_continue: header.clone(),
                        },
                        locals: self.next_local,
                        cleanup_depth: self.cleanups.len(),
                        scope_depth: self.scopes.len(),
                        pending_depth,
                        entry: before.clone(),
                        breaks: Vec::new(),
                        before_borrowed: entry_borrowed,
                        break_borrowed: Vec::new(),
                        continue_borrowed: Vec::new(),
                        accesses: Vec::new(),
                        returned_loans: Vec::new(),
                        payload_sources: std::collections::BTreeMap::new(),
                    });
                    self.live_names = header;
                    let body_result = self.block(body);
                    self.live_names = after_loop;
                    let (body, exits) = match body_result {
                        Ok(result) => result,
                        Err(err) => {
                            self.loops.pop();
                            self.scopes.pop();
                            self.pinned_bindings = pinned;
                            return Err(err);
                        }
                    };
                    if !exits {
                        self.check_loop_obligations(self.loops.len() - 1)?;
                    }
                    self.finish_loop_borrows(!exits, loop_offset)?;
                    let frame = self.loops.pop().unwrap();
                    self.scopes.pop();
                    self.borrowed.remove(&var_id);
                    self.constant_values.remove(&var_id);
                    self.binding_lifetimes.remove(&var_id);
                    self.pinned_bindings = pinned;
                    self.flow = if exits {
                        before
                    } else {
                        before.merge(&self.flow)
                    };
                    for exit in frame.breaks {
                        self.flow = self.flow.merge(&exit);
                    }
                    let mut borrowed_branches = frame.break_borrowed;
                    borrowed_branches.extend(frame.continue_borrowed);
                    if !exits {
                        borrowed_branches.push(self.borrowed.clone());
                    }
                    if borrowed_branches.is_empty() {
                        self.borrowed = before_borrowed;
                    } else {
                        borrowed_branches.push(before_borrowed);
                        self.merge_borrowed(&borrowed_branches);
                    }
                    Statement::For {
                        id: frame.id,
                        targeted: frame.targeted,
                        var: var_id,
                        start: start_expr,
                        end: end_expr,
                        inclusive: *inclusive,
                        body,
                    }
                }
                S::Break(token, label) | S::Continue(token, label) => {
                    let target_idx = if let Some(lbl) = label {
                        let pos = self.loops[self.loop_boundary..]
                            .iter()
                            .rposition(|frame| frame.accepts_control && frame.label.as_deref() == Some(lbl.text.as_str()))
                            .ok_or_else(|| {
                                Diagnostic::new(lbl.offset, format!("undeclared loop label '{}'", lbl.text))
                                    .end(lbl.end)
                            })?;
                        self.loop_boundary + pos
                    } else {
                        self.loops[self.loop_boundary..]
                            .iter()
                            .rposition(|frame| frame.accepts_control)
                            .map(|pos| self.loop_boundary + pos)
                            .ok_or_else(|| Diagnostic::new(token.offset, "loop control outside a loop"))?
                    };
                    exits = true;
                    let depth = self.loops[target_idx].cleanup_depth;
                    let scope_depth = self.loops[target_idx].scope_depth;
                    let is_break = matches!(statement, S::Break(..));
                    // Only operands begun inside the target loop are abandoned.
                    self.check_pending_jump(
                        self.loops[target_idx].pending_depth,
                        if is_break { "break" } else { "continue" },
                    )?;
                    let mut cleanup = self.exit_cleanup(depth, false)?;
                    cleanup.insert(0, Statement::VerificationBarrier(VerificationBarrier::LoopControl, token.offset));
                    self.check_exit_obligations(scope_depth)?;
                    if is_break {
                        self.check_loop_break_borrows(target_idx, token.offset)?;
                        let borrowed = self.borrowed.clone();
                        let frame = &mut self.loops[target_idx];
                        frame.breaks.push(self.flow.clone());
                        frame.break_borrowed.push(borrowed);
                    } else {
                        self.check_loop_obligations(target_idx)?;
                        self.check_loop_break_borrows(target_idx, token.offset)?;
                        let borrowed = self.borrowed.clone();
                        self.loops[target_idx].continue_borrowed.push(borrowed);
                    }
                    let needs_label = label.is_some() || target_idx + 1 != self.loops.len() || (is_break && self.dispatch_depth > 0);
                    let jump_id = if needs_label {
                        self.loops[target_idx].targeted = true;
                        Some(self.loops[target_idx].id)
                    } else {
                        None
                    };
                    cleanup.push(if is_break { Statement::Break(jump_id) } else { Statement::Continue(jump_id) });
                    Statement::Block(cleanup)
                }
                S::Block(body) => {
                    let (body, body_returns) = self.block(body)?;
                    exits = body_returns;
                    Statement::Block(body)
                }
                S::Match { dispatch, value, arms } => {
                    let (checked, result, _, match_exits) =
                        self.check_match(*dispatch, value, arms, None, true)?;
                    exits = match_exits;
                    if checked.diverges() {
                        if *dispatch {
                            erased_directive = Some((VerificationBarrier::Dispatch, value.token.offset));
                        }
                        Statement::Expression(checked)
                    } else {
                        Statement::Match {
                            dispatch: *dispatch,
                            diverges: match_exits,
                            value: checked,
                            arms: result,
                        }
                    }
                }
                S::Expression(value) => {
                    let checked = self.expression(value)?;
                    if checked.diverges() {
                        exits = true;
                    } else {
                        if self.types.owns_resources(checked.ty) { return Err(Diagnostic::new(value.token.offset, "expression leaves an unreleased resource owner")); }
                        if self.types.contains_result(checked.ty) { return Err(Diagnostic::new(value.token.offset, "Result must be handled, propagated, or explicitly discarded with _ = value")); }
                    }
                    Statement::Expression(checked)
                }
            });
            let statement_start = checked.len() - 1;
            checked.splice(
                statement_start..statement_start,
                self.folded_verification_barriers.drain(barrier_base..),
            );
            if let Some((directive, offset)) = erased_directive {
                checked.insert(
                    checked.len() - 1,
                    Statement::VerificationBarrier(directive, offset),
                );
            }
            if matches!(statement, S::Defer { .. }) {
                continue;
            }
            self.pending_values.truncate(pending_depth);
            self.temporary_loans.clear();
            if let Some(lengths) = ignored_breaks {
                for (frame, (breaks, break_borrowed, continue_borrowed)) in
                    self.loops.iter_mut().zip(lengths)
                {
                    frame.breaks.truncate(breaks);
                    frame.break_borrowed.truncate(break_borrowed);
                    frame.continue_borrowed.truncate(continue_borrowed);
                }
            }
            if exits && !returns {
                exit_state = Some(self.flow.clone());
            }
            returns |= exits;
        }
        let mut checked_tail = None;
        if let Some(tail) = tail {
            let barrier_base = self.folded_verification_barriers.len();
            self.checking_unreachable = enclosing_unreachable || returns;
            self.live_names = continuation.clone();
            self.activate_borrows(&after_statements);
            let value = self.expression_with(tail, expected)?;
            self.pending_values.truncate(pending_depth);
            self.temporary_loans.clear();
            if !returns {
                if value.diverges() {
                    exit_state = Some(self.flow.clone());
                    returns = true;
                }
                checked_tail = Some(Box::new(value));
            }
            checked.extend(self.folded_verification_barriers.drain(barrier_base..));
        }
        // Unreachable syntax is still checked, but cannot establish facts on a
        // reachable exit (in particular, after break or continue).
        if let Some(state) = exit_state {
            self.flow = state;
        }
        self.checking_unreachable = enclosing_unreachable;
        self.live_names = continuation;
        self.activate_borrows(&self.live_names.clone());
        let cleanup = self.finish_cleanup(returns)?;
        Ok((
            ExprBlock {
                statements: checked,
                tail: checked_tail,
                cleanup,
            },
            returns,
        ))
    }

    fn check_pending_jump(&self, retained: usize, jump: &str) -> Result<()> {
        if !self.checking_unreachable
            && let Some(&(ty, offset)) = self.pending_values.get(retained)
        {
            let message = if self.types.owns_resources(ty) {
                format!("resource temporary would be lost on {jump}; finish its transfer first")
            } else {
                format!("unhandled Result temporary on {jump}; bind and handle it first")
            };
            return Err(Diagnostic::new(offset, message));
        }
        Ok(())
    }

    pub(super) fn check_unreachable<T>(
        &mut self,
        check: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        // Validate syntax without adding its moves, loans, or jumps to the
        // state established by the evaluated code.
        let flow = self.flow.clone();
        let borrowed = self.borrowed.clone();
        let active_bindings = self.active_bindings.clone();
        let loops = self.loops.clone();
        let pending_values = std::mem::take(&mut self.pending_values);
        let temporary_loans = std::mem::take(&mut self.temporary_loans);
        let protected_loans = std::mem::take(&mut self.protected_loans);
        let checking_unreachable = std::mem::replace(&mut self.checking_unreachable, true);
        let result = check(self);
        self.flow = flow;
        self.borrowed = borrowed;
        self.active_bindings = active_bindings;
        self.loops = loops;
        self.pending_values = pending_values;
        self.temporary_loans = temporary_loans;
        self.protected_loans = protected_loans;
        self.checking_unreachable = checking_unreachable;
        result
    }

    pub(super) fn check_match(
        &mut self,
        dispatch: bool,
        value: &syntax::Expression,
        arms: &[syntax::Arm],
        expected: Option<Type>,
        statement_mode: bool,
    ) -> Result<(Expression, Vec<Arm>, Option<Type>, bool)> {
        let match_bindings = self.active_bindings.clone();
        let pending_depth = self.pending_values.len();
        let checked = self.expression(value)?;
        self.capture_match_completion(value, arms, checked.ty);
        self.pending_values.truncate(pending_depth);
        self.temporary_loans.clear();
        let check_arms = |checker: &mut Self| {
            checker.check_match_arms(
                (&value.token, &checked),
                arms,
                expected,
                dispatch,
                statement_mode,
                &match_bindings,
            )
        };
        if checked.diverges() {
            let (_, result_ty, _) = self.check_unreachable(check_arms)?;
            return Ok((checked, Vec::new(), result_ty, true));
        }
        let (arms, result_ty, diverges) = check_arms(self)?;
        Ok((checked, arms, result_ty, diverges))
    }

    fn check_match_arms(
        &mut self,
        (token, checked): (&Token, &Expression),
        arms: &[syntax::Arm],
        expected: Option<Type>,
        dispatch: bool,
        statement_mode: bool,
        match_bindings: &BTreeSet<usize>,
    ) -> Result<(Vec<Arm>, Option<Type>, bool)> {
        if dispatch && arms.iter().any(|arm| arm.guard.is_some()) {
            return Err(Diagnostic::new(
                token.offset,
                "dispatch match arms cannot have guards",
            ));
        }
        let before = self.flow.clone();
        let before_borrowed = self.borrowed.clone();
        let mut after: Option<flow::State> = None;
        let mut after_borrowed: Vec<HashMap<usize, borrow::Loan>> = Vec::new();
        let mut result_ty: Option<Type> = None;
        let mut result = Vec::new();
        let loop_frames: Vec<_> = self
            .loops
            .iter()
            .filter(|frame| frame.accepts_control)
            .map(|frame| frame.live.clone())
            .collect();

        if let Type::Integer(int) = checked.ty {
            if dispatch && int.bits > 64 {
                return Err(Diagnostic::new(
                    token.offset,
                    "dispatch match requires an enum or integer type up to 64 bits",
                ));
            }
            let mut seen = std::collections::BTreeSet::new();
            let mut wildcard_covered = false;
            for arm in arms {
                if wildcard_covered {
                    return Err(Diagnostic::new(arm.name.offset, "unreachable match arm"));
                }
                let literal = if let Some(negative) = arm.integer {
                    let raw = if negative {
                        format!("-{}", arm.name.text)
                    } else {
                        arm.name.text.clone()
                    };
                    let canonical = places::integer(&raw, arm.name.offset, int)
                        .map_err(|e| e.end(arm.name.end))?;
                    if !seen.insert(canonical.clone()) {
                        return Err(Diagnostic::new(arm.name.offset, "unreachable match arm"));
                    }
                    Some(canonical)
                } else if arm.name.text == "_" {
                    if !matches!(arm.bindings, syntax::PatternBindings::Unit) {
                        return Err(Diagnostic::new(
                            arm.name.offset,
                            "wildcard pattern cannot have bindings",
                        ));
                    }
                    None
                } else {
                    if !matches!(arm.bindings, syntax::PatternBindings::Unit) {
                        return Err(Diagnostic::new(
                            arm.name.offset,
                            "integer match pattern cannot have bindings",
                        ));
                    }
                    let local_const = self
                        .scopes
                        .iter()
                        .rev()
                        .find_map(|s| s.get(&arm.name.text))
                        .and_then(|b| {
                            self.constant_values.get(&b.id).and_then(|d| match d {
                                crate::constants::Data::Integer(v) => Some((b.ty, v.to_string())),
                                _ => None,
                            })
                        });
                    let (const_ty, raw) = if let Some(pair) = local_const {
                        pair
                    } else if let Some(Expression {
                        ty,
                        kind: ExpressionKind::Integer(raw),
                        ..
                    }) = self.module_constant(&arm.name)?
                    {
                        (ty, raw)
                    } else {
                        return Err(Diagnostic::new(
                            arm.name.offset,
                            "expected integer literal, integer constant, or '_' in integer match",
                        ));
                    };
                    self.require(const_ty, Type::Integer(int), arm.name.offset..arm.name.end)?;
                    let canonical = places::integer(&raw, arm.name.offset, int)
                        .map_err(|e| e.end(arm.name.end))?;
                    if !seen.insert(canonical.clone()) {
                        return Err(Diagnostic::new(arm.name.offset, "unreachable match arm"));
                    }
                    Some(canonical)
                };
                let pinned = self.pinned_bindings.clone();
                self.pinned_bindings
                    .extend(self.bindings_for_names(&self.live_names));
                self.flow = before.clone();
                self.borrowed = before_borrowed.clone();
                self.scopes.push(HashMap::new());
                let mut entry = liveness::block_entry(
                    self.liveness_ctx(),
                    &arm.body,
                    arm.tail.as_deref(),
                    &self.live_names,
                    &loop_frames,
                );
                if let Some(guard) = &arm.guard {
                    liveness::expression(self.liveness_ctx(), guard, &mut entry);
                }
                self.activate_borrows(&entry);
                self.active_bindings.extend(match_bindings.iter().copied());
                let guard = arm.guard.as_ref().map(|g| self.condition(g)).transpose()?;
                if dispatch {
                    self.dispatch_depth += 1;
                }
                let branch_expected = if statement_mode {
                    None
                } else {
                    expected.or(result_ty)
                };
                let body_result =
                    self.statements_with_tail(&arm.body, arm.tail.as_deref(), branch_expected);
                if dispatch {
                    self.dispatch_depth -= 1;
                }
                let (mut expr_block, mut arm_exits) = body_result?;
                if statement_mode && let Some(tail) = expr_block.tail.take() {
                    if tail.diverges() {
                        arm_exits = true;
                    } else {
                        let tail_offset = arm
                            .tail
                            .as_ref()
                            .map_or(arm.name.offset, |t| t.token.offset);
                        if self.types.owns_resources(tail.ty) {
                            return Err(Diagnostic::new(
                                tail_offset,
                                "expression leaves an unreleased resource owner",
                            ));
                        }
                        if self.types.contains_result(tail.ty) {
                            return Err(Diagnostic::new(
                                tail_offset,
                                "Result must be handled, propagated, or explicitly discarded with _ = value",
                            ));
                        }
                    }
                    expr_block.statements.push(Statement::Expression(*tail));
                }
                let (body, tail, cleanup) = if statement_mode {
                    expr_block.statements.extend(expr_block.cleanup);
                    (expr_block.statements, None, Vec::new())
                } else {
                    (expr_block.statements, expr_block.tail, expr_block.cleanup)
                };
                let popped: Vec<_> = self.scopes.pop().unwrap().into_values().collect();
                for binding in &popped {
                    self.borrowed.remove(&binding.id);
                    self.constant_values.remove(&binding.id);
                    self.binding_lifetimes.remove(&binding.id);
                }
                self.pinned_bindings = pinned;
                if !arm_exits {
                    self.check_scope_escape(&popped)?;
                    if let Some(tail) = &tail {
                        self.check_expr_scope_escape(
                            tail,
                            &popped,
                            arm.tail
                                .as_ref()
                                .map_or(arm.name.offset, |t| t.token.offset),
                        )?;
                    }
                    if !statement_mode {
                        let arm_ty = tail.as_ref().map_or(Type::Void, |t| t.ty);
                        if let Some(prev_ty) = result_ty {
                            let span = arm
                                .tail
                                .as_ref()
                                .map_or(arm.name.offset..arm.name.end, |t| t.span());
                            self.require(arm_ty, prev_ty, span)?;
                        } else {
                            result_ty = Some(arm_ty);
                        }
                    }
                    after = Some(after.map_or_else(|| self.flow.clone(), |s| s.merge(&self.flow)));
                    after_borrowed.push(self.borrowed.clone());
                }
                if guard.is_none() && literal.is_none() {
                    wildcard_covered = true;
                }
                result.push(Arm {
                    tag: None,
                    literal,
                    bindings: Vec::new(),
                    guard,
                    body,
                    tail,
                    cleanup,
                });
            }
            if !wildcard_covered {
                return Err(Diagnostic::new(
                    token.offset,
                    "non-exhaustive integer match: add an unguarded '_' fallback",
                )
                .end(token.end));
            }
        } else {
            if self.types.owns_resources(checked.ty)
                && arms
                    .iter()
                    .any(|arm| arm.guard.is_some() || arm.name.text == "_")
            {
                return Err(Diagnostic::new(
                    token.offset,
                    "owning match must handle every variant without guards or discarding fallback",
                ));
            }
            let variants = self.types.variants(checked.ty, token)?.len();
            let mut covered = vec![false; variants];
            for arm in arms {
                if arm.integer.is_some() {
                    return Err(Diagnostic::new(
                        arm.name.offset,
                        "expected a variant of the matched type",
                    ));
                }
                let pinned = self.pinned_bindings.clone();
                self.pinned_bindings
                    .extend(self.bindings_for_names(&self.live_names));
                self.flow = before.clone();
                self.borrowed = before_borrowed.clone();
                self.scopes.push(HashMap::new());
                self.complete_pattern(&arm.name, checked.ty);
                let (tag, payload) = if arm.name.text == "_" {
                    (None, None)
                } else {
                    let (ty, tag, variant) = self
                        .types
                        .variant(self.project, self.file, &arm.name, Some(checked.ty))?
                        .ok_or_else(|| {
                            Diagnostic::new(
                                arm.name.offset,
                                "expected a variant of the matched type",
                            )
                        })?;
                    self.require(ty, checked.ty, arm.name.offset..arm.name.end)?;
                    self.types.record_variant_symbol(
                        self.project,
                        self.file,
                        &arm.name,
                        ty,
                        &variant,
                    );
                    (Some(tag), variant.payload)
                };
                if tag.is_some_and(|tag| covered[tag]) || covered.iter().all(|c| *c) {
                    return Err(Diagnostic::new(arm.name.offset, "unreachable match arm"));
                }
                let bindings = self.pattern_bindings(arm, payload)?;
                if let Some(tag) = tag {
                    for (id, field, ty) in &bindings {
                        if self.types.carries_borrow(*ty) {
                            let payload_loan = self
                                .variant_field_loan(checked, tag, *field, *ty)
                                .unwrap_or_else(|| self.empty_payload_loan(*ty));
                            self.borrowed.insert(*id, payload_loan);
                        }
                    }
                }
                let mut entry = liveness::block_entry(
                    self.liveness_ctx(),
                    &arm.body,
                    arm.tail.as_deref(),
                    &self.live_names,
                    &loop_frames,
                );
                if let Some(guard) = &arm.guard {
                    liveness::expression(self.liveness_ctx(), guard, &mut entry);
                }
                self.activate_borrows(&entry);
                self.active_bindings.extend(match_bindings.iter().copied());
                let guard = arm.guard.as_ref().map(|g| self.condition(g)).transpose()?;
                if dispatch {
                    self.dispatch_depth += 1;
                }
                let branch_expected = if statement_mode {
                    None
                } else {
                    expected.or(result_ty)
                };
                let body_result =
                    self.statements_with_tail(&arm.body, arm.tail.as_deref(), branch_expected);
                if dispatch {
                    self.dispatch_depth -= 1;
                }
                let (mut expr_block, mut arm_exits) = body_result?;
                if statement_mode && let Some(tail) = expr_block.tail.take() {
                    if tail.diverges() {
                        arm_exits = true;
                    } else {
                        let tail_offset = arm
                            .tail
                            .as_ref()
                            .map_or(arm.name.offset, |t| t.token.offset);
                        if self.types.owns_resources(tail.ty) {
                            return Err(Diagnostic::new(
                                tail_offset,
                                "expression leaves an unreleased resource owner",
                            ));
                        }
                        if self.types.contains_result(tail.ty) {
                            return Err(Diagnostic::new(
                                tail_offset,
                                "Result must be handled, propagated, or explicitly discarded with _ = value",
                            ));
                        }
                    }
                    expr_block.statements.push(Statement::Expression(*tail));
                }
                let (body, tail, cleanup) = if statement_mode {
                    expr_block.statements.extend(expr_block.cleanup);
                    (expr_block.statements, None, Vec::new())
                } else {
                    (expr_block.statements, expr_block.tail, expr_block.cleanup)
                };
                let popped: Vec<_> = self.scopes.pop().unwrap().into_values().collect();
                for binding in &popped {
                    self.borrowed.remove(&binding.id);
                    self.constant_values.remove(&binding.id);
                    self.binding_lifetimes.remove(&binding.id);
                }
                self.pinned_bindings = pinned;
                if !arm_exits {
                    self.check_scope_escape(&popped)?;
                    if let Some(tail) = &tail {
                        self.check_expr_scope_escape(
                            tail,
                            &popped,
                            arm.tail
                                .as_ref()
                                .map_or(arm.name.offset, |t| t.token.offset),
                        )?;
                    }
                    if !statement_mode {
                        let arm_ty = tail.as_ref().map_or(Type::Void, |t| t.ty);
                        if let Some(prev_ty) = result_ty {
                            let span = arm
                                .tail
                                .as_ref()
                                .map_or(arm.name.offset..arm.name.end, |t| t.span());
                            self.require(arm_ty, prev_ty, span)?;
                        } else {
                            result_ty = Some(arm_ty);
                        }
                    }
                    after = Some(after.map_or_else(|| self.flow.clone(), |s| s.merge(&self.flow)));
                    after_borrowed.push(self.borrowed.clone());
                }
                if guard.is_none() {
                    if let Some(tag) = tag {
                        covered[tag] = true;
                    } else {
                        covered.fill(true);
                    }
                }
                result.push(Arm {
                    tag,
                    literal: None,
                    bindings,
                    guard,
                    body,
                    tail,
                    cleanup,
                });
            }
            if covered.iter().any(|c| !c) {
                return Err(Diagnostic::new(
                    token.offset,
                    "non-exhaustive match: cover every variant or add an unguarded fallback",
                )
                .end(token.end));
            }
        }

        let diverges = after.is_none();
        self.flow = after.unwrap_or(before);
        if after_borrowed.is_empty() {
            self.borrowed = before_borrowed;
        } else {
            self.merge_borrowed(&after_borrowed);
        }
        Ok((result, result_ty, diverges))
    }

    pub(super) fn require(
        &self,
        actual: Type,
        expected: Type,
        span: std::ops::Range<usize>,
    ) -> Result<()> {
        if actual == expected {
            Ok(())
        } else {
            Err(Diagnostic::new(
                span.start,
                format!(
                    "expected {}, found {}",
                    self.types.name(expected),
                    self.types.name(actual)
                ),
            )
            .end(span.end)
            .code("E0301"))
        }
    }

    fn pattern_bindings(
        &mut self,
        arm: &syntax::Arm,
        payload: Option<Type>,
    ) -> Result<Vec<(usize, usize, Type)>> {
        use crate::aggregate::Shape;
        use syntax::PatternBindings;
        let invalid = || {
            Diagnostic::new(
                arm.name.offset,
                "pattern bindings do not match the variant payload",
            )
        };
        let fields = match (&arm.bindings, payload) {
            (PatternBindings::Unit, None) => return Ok(Vec::new()),
            (PatternBindings::Tuple(names), Some(Type::Aggregate(key))) => {
                let Shape::Tuple(types) = self.types.get(key) else {
                    return Err(invalid());
                };
                if names.len() != types.len() {
                    return Err(invalid());
                }
                names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| (name, i, types[i]))
                    .collect::<Vec<_>>()
            }
            (PatternBindings::Record(names), Some(ty @ Type::Aggregate(key))) => {
                if !matches!(self.types.get(key), Shape::Record { .. }) {
                    return Err(invalid());
                }
                let mut fields = Vec::new();
                for (field, name) in names {
                    let (index, ty) = self.types.field(self.project, self.file, ty, field)?;
                    if fields.iter().any(|(_, i, _)| *i == index) {
                        return Err(Diagnostic::new(field.offset, "duplicate pattern field"));
                    }
                    fields.push((name, index, ty));
                }
                if (0..self.types.children(ty).0).any(|i| {
                    self.types.owns_resources(self.types.child(ty, i))
                        && !fields.iter().any(|(_, field, _)| *field == i)
                }) {
                    return Err(Diagnostic::new(
                        arm.name.offset,
                        "pattern must bind every owning payload field",
                    ));
                }
                if (0..self.types.children(ty).0).any(|i| {
                    self.types.contains_result(self.types.child(ty, i))
                        && !fields.iter().any(|(_, field, _)| *field == i)
                }) {
                    return Err(Diagnostic::new(
                        arm.name.offset,
                        "pattern must handle or explicitly discard every Result field",
                    ));
                }
                fields
            }
            _ => return Err(invalid()),
        };
        let mut bindings = Vec::new();
        for (name, field, ty) in fields {
            if name.text == "_" {
                if self.types.owns_resources(ty) {
                    return Err(Diagnostic::new(
                        name.offset,
                        "cannot discard an owning payload; bind and release or transfer it",
                    ));
                }
                continue;
            }
            let id = self.bind(name, ty, false, name.offset)?;
            self.flow.initialize(id, &[], ty, self.types);
            bindings.push((id, field, ty));
        }
        Ok(bindings)
    }

    pub(super) fn unknown<'b>(
        token: &Token,
        kind: &str,
        names: impl Iterator<Item = &'b str>,
    ) -> Diagnostic {
        let mut diagnostic =
            Diagnostic::new(token.offset, format!("unknown {kind} '{}'", token.text))
                .end(token.end)
                .code("E0201");
        let mut candidates: Vec<_> = names
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter_map(|name| {
                if token.text.len() > 128 || name.len() > 128 {
                    return None;
                }
                let distance = places::edit_distance(&token.text, name);
                (distance <= 2).then_some((distance, name))
            })
            .collect();
        candidates.sort_unstable();
        if let Some(&(distance, name)) = candidates.first()
            && candidates.get(1).is_none_or(|next| next.0 > distance)
        {
            diagnostic = diagnostic.suggestion(
                token.offset,
                token.end,
                name,
                &format!(
                    "If you meant '{name}', replace '{}' with '{name}'.",
                    token.text
                ),
            );
        } else {
            diagnostic = diagnostic.note(format!(
                "Check the spelling and ensure the {kind} is declared and visible in this scope."
            ));
        }
        diagnostic
    }

    pub(super) fn bind(
        &mut self,
        name: &Token,
        ty: Type,
        mutable: bool,
        type_offset: usize,
    ) -> Result<usize> {
        let scope = self.scopes.last_mut().unwrap();
        if let Some(previous) = scope.get(&name.text) {
            return Err(
                Diagnostic::new(name.offset, "duplicate binding in this scope")
                    .code("E0202")
                    .local(previous.offset, "first binding declared here"),
            );
        }
        let id = self.next_local;
        self.next_local += 1;
        scope.insert(
            name.text.clone(),
            Binding {
                id,
                ty,
                mutable,
                offset: name.offset,
                type_offset,
            },
        );
        if self.project.symbols.is_some() && !name.text.starts_with('$') {
            self.project.record_symbol(
                self.file,
                name,
                (self.file, name),
                crate::symbols::SymbolKind::Variable,
                format!(
                    "{}: {}",
                    name.text,
                    self.project.display_type(&self.types.name(ty))
                ),
            );
        }
        Ok(id)
    }

    pub(super) fn lookup(&self, name: &Token) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name.text).copied())
            .or_else(|| {
                self.static_name(&name.text)
                    .filter(|(_, fields)| fields.is_empty())
                    .and_then(|(id, _)| self.static_binding(id))
            })
    }

    pub(super) fn condition(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let checked = self.expression(value)?;
        self.require(checked.ty, Type::Bool, value.span())?;
        Ok(checked)
    }
}

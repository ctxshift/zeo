use super::types::compatible_c_parameters;
use super::{E, Emitter, Expression, Function, S, Type, c_type};
use crate::check::ReturnMode;
use crate::codegen::dispatch::jump_table_plan;

#[derive(Clone)]
pub(super) struct ThreadedDispatch {
    loop_id: usize,
    table_id: usize,
    min: i128,
    table_len: usize,
    value_ty: Type,
    condition: Expression,
    preamble: Vec<S>,
    value: Expression,
    subject_var: String,
    default_label: String,
    break_label: String,
    used_break: bool,
}

fn jump_table_index_expr(value_ty: Type, subject: &str, min: i128) -> String {
    match value_ty {
        Type::Integer(int) if int.signed => {
            if min == 0 {
                format!("(uint64_t)(int64_t){subject}")
            } else {
                let min_lit = int.literal(&min.to_string());
                format!("(uint64_t)(int64_t){subject} - (uint64_t)(int64_t)({min_lit})")
            }
        }
        Type::Integer(_) => {
            if min == 0 {
                format!("(uint64_t){subject}")
            } else {
                format!("(uint64_t){subject} - (uint64_t)({min}ULL)")
            }
        }
        _ => {
            if min == 0 {
                format!("(uint64_t){subject}.tag")
            } else {
                format!("(uint64_t){subject}.tag - (uint64_t)({min}ULL)")
            }
        }
    }
}

fn count_threadable_stmts(stmts: &[S], total: &mut usize) -> bool {
    for stmt in stmts {
        if matches!(stmt, S::VerificationBarrier(..)) {
            continue;
        }
        *total += 1;
        if *total > 16 {
            return false;
        }
        match stmt {
            S::If(_, yes, no) => {
                if !count_threadable_stmts(yes, total) || !count_threadable_stmts(no, total) {
                    return false;
                }
            }
            S::Block(inner) | S::Unsafe(inner) => {
                if !count_threadable_stmts(inner, total) {
                    return false;
                }
            }
            S::While { .. } | S::For { .. } | S::Match { .. } | S::Break(_) | S::Continue(_) => {
                return false;
            }
            S::Local(_, _)
            | S::Uninitialized(_, _)
            | S::Return { .. }
            | S::Expression(_)
            | S::VerificationBarrier(..) => {}
        }
    }
    true
}

fn preamble_is_threadable(preamble: &[S]) -> bool {
    let mut total = 0usize;
    count_threadable_stmts(preamble, &mut total)
}

impl<'a> Emitter<'a> {
    pub(super) fn function_body(&mut self, function: &'a Function) {
        self.current_function = Some(function);
        self.statements(&function.body);
        self.current_function = None;
        if function.result != Type::Void
            && !matches!(
                S::reachable_prefix(&function.body).last(),
                Some(S::Return { .. })
            )
        {
            // The Zeo checker proves the function returns, including exhaustive matches
            // lowered to separate C conditions that a C compiler may see as falling through.
            self.unreachable();
        }
    }

    fn unreachable(&mut self) {
        self.line(
            "#if defined(__GNUC__) || defined(__clang__)\n__builtin_unreachable();\n#elif defined(_MSC_VER)\n__assume(0);\n#endif",
        );
    }

    pub(super) fn storage(&mut self, ty: Type) -> String {
        let name = format!("zeo_t{}", self.next);
        self.next += 1;
        if let Some(state) = &mut self.task_state {
            state.fields.push((c_type(ty), name.clone()));
            format!("zeo_frame->{name}")
        } else {
            self.line(&format!("{} {name};", c_type(ty)));
            name
        }
    }

    pub(super) fn line(&mut self, text: &str) {
        self.output.push_str(&self.mapping);
        self.output.push_str(text);
        self.output.push('\n');
    }

    pub(super) fn temporary(&mut self, ty: Type, value: &str) -> String {
        self.temporary_c(&c_type(ty), value)
    }

    pub(super) fn temporary_c(&mut self, ty: &str, value: &str) -> String {
        let name = format!("zeo_t{}", self.next);
        self.next += 1;
        if let Some(state) = &mut self.task_state {
            state.fields.push((ty.into(), name.clone()));
            let name = format!("zeo_frame->{name}");
            let value = if value.starts_with('{') {
                format!("({ty}){value}")
            } else {
                value.into()
            };
            self.line(&format!("{name} = {value};"));
            name
        } else {
            self.line(&format!("{ty} {name} = {value};"));
            name
        }
    }

    fn tail_return(&mut self, value: &Expression) {
        let (arguments, needs_float_restore) = match &value.kind {
            E::Call(id, arguments) => (
                arguments,
                self.strict_float_boundaries
                    && self.program.functions[*id].boundary
                        == Some(crate::syntax::Boundary::Import),
            ),
            E::CallbackCall { arguments, .. } => (arguments, self.strict_float_boundaries),
            _ => unreachable!("tail return requires a direct or callback call"),
        };
        let caller = self
            .current_function
            .expect("tail return in a function body");
        // Checked arguments have the callee's declared parameter types.
        let compatible_parameters = caller.parameters.len() == arguments.len()
            && caller
                .parameters
                .iter()
                .zip(arguments)
                .all(|((_, ty), arg)| compatible_c_parameters(&self.program.types, *ty, arg.ty));
        if needs_float_restore || !compatible_parameters {
            let result = self.expression(value);
            self.finish_task_or_return(&result);
            return;
        }

        let callee = match &value.kind {
            E::Call(id, _) => self.program.functions[*id].symbol.clone(),
            E::CallbackCall { callee, .. } => {
                let expression = self.expression(callee);
                self.temporary(callee.ty, &expression)
            }
            _ => unreachable!("tail return requires a direct or callback call"),
        };
        let values: Vec<_> = arguments
            .iter()
            .map(|argument| {
                let expression = self.expression(argument);
                self.temporary(argument.ty, &expression)
            })
            .collect();
        if matches!(value.kind, E::CallbackCall { .. }) {
            self.panic_if(
                &format!("{callee} == NULL"),
                "null callback invocation",
                value.source_offset,
            );
        }
        let call = format!("{callee}({})", values.join(", "));
        if value.ty == Type::Void {
            self.line("#ifdef ZEO_HAS_MUSTTAIL");
            // The attribute requires return-with-expression even for void calls.
            self.line("#pragma GCC diagnostic push");
            self.line("#pragma GCC diagnostic ignored \"-Wpedantic\"");
            self.line(&format!("ZEO_MUSTTAIL return {call};"));
            self.line("#pragma GCC diagnostic pop");
            self.line("#else");
            self.line(&format!("{call};"));
            self.line("return;");
            self.line("#endif");
        } else {
            self.line(&format!("ZEO_MUSTTAIL return {call};"));
        }
    }

    pub(super) fn statements(&mut self, statements: &[S]) {
        for statement in S::reachable_prefix(statements) {
            match statement {
                S::VerificationBarrier(..) => {}
                S::Local(id, value) => {
                    let expression = self.expression(value);
                    self.local(*id, value.ty, Some(&expression));
                }
                S::Uninitialized(id, ty) => self.local(*id, *ty, None),
                S::Return {
                    value,
                    cleanup,
                    mode: ReturnMode::Tail,
                } => {
                    debug_assert!(cleanup.normal.is_empty() && cleanup.error.is_empty());
                    self.tail_return(
                        value
                            .as_ref()
                            .expect("tail return requires a call expression"),
                    );
                }
                S::Return {
                    value,
                    cleanup,
                    mode: ReturnMode::Ordinary | ReturnMode::TailKeepFrame,
                } => {
                    let mut expression = value
                        .as_ref()
                        .map(|value| self.expression(value))
                        .unwrap_or_default();
                    let has_cleanup = !cleanup.normal.is_empty() || !cleanup.error.is_empty();
                    if has_cleanup
                        && let Some(value) = value
                        && value.ty != Type::Void
                    {
                        expression = self.temporary(value.ty, &expression);
                    }
                    if has_cleanup
                        && let Some(value) = value
                        && self.program.types.result_parts(value.ty).is_some()
                    {
                        self.line(&format!("if ({expression}.tag == 1) {{"));
                        self.statements(&cleanup.error);
                        self.line("} else {");
                        self.statements(&cleanup.normal);
                        self.line("}");
                    } else if has_cleanup
                        && let Some(value) = value
                        && self.program.types.option_parts(value.ty).is_some()
                    {
                        self.line(&format!("if ({expression}.tag == 0) {{"));
                        self.statements(&cleanup.error);
                        self.line("} else {");
                        self.statements(&cleanup.normal);
                        self.line("}");
                    } else {
                        self.statements(&cleanup.normal);
                    }
                    self.finish_task_or_return(&expression);
                }
                S::If(condition, yes, no) => {
                    let condition = self.expression(condition);
                    self.line(&format!("if ({condition}) {{"));
                    self.statements(yes);
                    self.line("} else {");
                    self.statements(no);
                    self.line("}");
                }
                S::While {
                    id,
                    targeted,
                    condition,
                    body,
                } => {
                    if self.try_threaded_dispatch_while(
                        *id,
                        *targeted,
                        condition,
                        S::reachable_prefix(body),
                    ) {
                        continue;
                    }
                    self.line("for (;;) {");
                    if !matches!(condition.kind, E::Bool(true)) {
                        let condition = self.expression(condition);
                        self.line(&format!("if (!({condition})) break;"));
                    }
                    self.inner_loop_depth += 1;
                    self.statements(body);
                    self.inner_loop_depth -= 1;
                    if *targeted {
                        self.line(&format!("zeo_continue_{id}:;"));
                    }
                    self.line("}");
                    if *targeted {
                        self.line(&format!("zeo_break_{id}:;"));
                    }
                }
                S::For {
                    id,
                    targeted,
                    var,
                    start,
                    end,
                    inclusive,
                    body,
                } => {
                    let Type::Integer(int) = start.ty else {
                        unreachable!()
                    };
                    let start_val = self.expression(start);
                    let iter = self.temporary(start.ty, &start_val);
                    let end_val = self.expression(end);
                    let end_tmp = self.temporary(end.ty, &end_val);
                    if int.bits > 64 {
                        let one_lit = int.literal("1");
                        let one = self.temporary(start.ty, &one_lit);
                        let step = self.temporary(Type::Bool, "false");
                        self.line(&format!("for (; ; {step} = true) {{"));
                        self.line(&format!("if ({step}) {{"));
                        if *inclusive {
                            self.line(&format!(
                                "if (zeo_wide_compare({iter}, {end_tmp}, {}, {}) == 0) break;",
                                int.bits, int.signed
                            ));
                        }
                        let next =
                            self.integer_operation("+", start.ty, &iter, start.ty, &one, None);
                        self.line(&format!("{iter} = {next};"));
                        if *inclusive {
                            self.line(&format!(
                                "}} else if (zeo_wide_compare({iter}, {end_tmp}, {}, {}) > 0) {{",
                                int.bits, int.signed
                            ));
                            self.line("break;");
                            self.line("}");
                        } else {
                            self.line("}");
                            self.line(&format!(
                                "if (zeo_wide_compare({iter}, {end_tmp}, {}, {}) >= 0) break;",
                                int.bits, int.signed
                            ));
                        }
                    } else if *inclusive {
                        let step = self.temporary(Type::Bool, "false");
                        self.line(&format!("for (; ; {step} = true) {{"));
                        self.line(&format!("if ({step}) {{"));
                        self.line(&format!("if ({iter} == {end_tmp}) break;"));
                        self.line(&format!("{iter}++;"));
                        self.line(&format!("}} else if ({iter} > {end_tmp}) {{"));
                        self.line("break;");
                        self.line("}");
                    } else {
                        self.line(&format!("for (; {iter} < {end_tmp}; {iter}++) {{"));
                    }
                    self.local(*var, start.ty, Some(&iter));
                    self.inner_loop_depth += 1;
                    self.statements(body);
                    self.inner_loop_depth -= 1;
                    if *targeted {
                        self.line(&format!("zeo_continue_{id}:;"));
                    }
                    self.line("}");
                    if *targeted {
                        self.line(&format!("zeo_break_{id}:;"));
                    }
                }
                S::Break(None) => {
                    if self.inner_loop_depth == 0
                        && let Some(td) = self.threaded_dispatch.last_mut()
                    {
                        td.used_break = true;
                        let label = td.break_label.clone();
                        self.line(&format!("goto {label};"));
                    } else {
                        self.line("break;");
                    }
                }
                S::Break(Some(id)) => self.line(&format!("goto zeo_break_{id};")),
                S::Continue(None) => {
                    if self.inner_loop_depth == 0
                        && let Some(td) = self.threaded_dispatch.last().cloned()
                    {
                        self.line("#if defined(__GNUC__) || defined(__clang__)");
                        self.emit_threaded_step(&td);
                        self.line("#else");
                        self.line("continue;");
                        self.line("#endif");
                    } else {
                        self.line("continue;");
                    }
                }
                S::Continue(Some(id)) => {
                    if let Some(td) = self
                        .threaded_dispatch
                        .iter()
                        .rev()
                        .find(|td| td.loop_id == *id)
                        .cloned()
                    {
                        self.line("#if defined(__GNUC__) || defined(__clang__)");
                        self.emit_threaded_step(&td);
                        self.line("#else");
                        self.line(&format!("goto zeo_continue_{id};"));
                        self.line("#endif");
                    } else {
                        self.line(&format!("goto zeo_continue_{id};"));
                    }
                }
                S::Block(body) | S::Unsafe(body) => {
                    self.line("{");
                    self.statements(body);
                    self.line("}");
                }
                S::Expression(value) => {
                    let result = self.expression(value);
                    if !result.is_empty() {
                        self.line(&format!("(void)({result});"));
                    }
                    if value.diverges() {
                        self.unreachable();
                    }
                }
                S::Match {
                    dispatch,
                    diverges,
                    value,
                    arms,
                } => {
                    if *dispatch {
                        self.dispatch_match(value, arms);
                    } else {
                        self.emit_match(value, arms, None);
                    }
                    if *diverges {
                        self.unreachable();
                    }
                }
            }
        }
    }

    pub(super) fn emit_match(
        &mut self,
        value: &Expression,
        arms: &[crate::check::Arm],
        target: Option<&str>,
    ) {
        let subject = self.expression(value);
        if value.diverges() {
            return;
        }
        let subject = self.temporary(value.ty, &subject);
        let matched = self.temporary(Type::Bool, "false");
        for arm in arms {
            let condition = if let Type::Integer(int) = value.ty {
                arm.literal.as_ref().map_or_else(
                    || format!("!{matched}"),
                    |lit| format!("!{matched} && {subject} == {}", int.literal(lit)),
                )
            } else {
                arm.tag.map_or_else(
                    || format!("!{matched}"),
                    |tag| format!("!{matched} && {subject}.tag == {tag}"),
                )
            };
            self.line(&format!("if ({condition}) {{"));
            for (id, field, ty) in &arm.bindings {
                self.local(
                    *id,
                    *ty,
                    Some(&format!("{subject}.payload.v{}.f{field}", arm.tag.unwrap())),
                );
            }
            if let Some(guard) = &arm.guard {
                let guard = self.expression(guard);
                self.line(&format!("if ({guard}) {{"));
            }
            self.line(&format!("{matched} = true;"));
            self.emit_value_block(&arm.body, arm.tail.as_deref(), &arm.cleanup, target);
            if arm.guard.is_some() {
                self.line("}");
            }
            self.line("}");
        }
    }

    pub(super) fn emit_expr_block(
        &mut self,
        block: &crate::check::ExprBlock,
        target: Option<&str>,
    ) {
        self.emit_value_block(
            &block.statements,
            block.tail.as_deref(),
            &block.cleanup,
            target,
        );
    }

    fn emit_value_block(
        &mut self,
        statements: &[S],
        tail: Option<&Expression>,
        cleanup: &[S],
        target: Option<&str>,
    ) {
        self.statements(statements);
        if let Some(tail) = tail {
            let v = self.expression(tail);
            if tail.diverges() {
                self.unreachable();
                return;
            }
            if let Some(res) = target {
                self.line(&format!("{res} = {v};"));
            } else if !v.is_empty() {
                self.line(&format!("(void)({v});"));
            }
        }
        self.statements(cleanup);
    }

    fn emit_preamble_hoisted(&mut self, preamble: &[S]) {
        for (idx, stmt) in preamble.iter().enumerate() {
            match stmt {
                S::Local(id, expr) => {
                    let val = self.expression(expr);
                    let rhs = if val.starts_with('{') {
                        format!("({}){val}", c_type(expr.ty))
                    } else {
                        val
                    };
                    self.line(&format!("zeo_v{id} = {rhs};"));
                }
                S::Uninitialized(_, _) => {}
                _ => self.statements(&preamble[idx..=idx]),
            }
        }
    }

    fn emit_threaded_step(&mut self, td: &ThreadedDispatch) {
        self.line("{");
        if !matches!(td.condition.kind, E::Bool(true)) {
            let cond = self.expression(&td.condition);
            self.line(&format!("if (!({cond})) goto {};", td.break_label));
        }
        self.emit_preamble_hoisted(&td.preamble);
        let subj_val = self.expression(&td.value);
        self.line(&format!("{} = {subj_val};", td.subject_var));
        let idx_expr = jump_table_index_expr(td.value_ty, &td.subject_var, td.min);
        let idx_id = self.next;
        self.next += 1;
        self.line(&format!("uint64_t zeo_idx_{idx_id} = {idx_expr};"));
        self.line(&format!(
            "if (zeo_idx_{idx_id} >= {}ULL) goto {};",
            td.table_len, td.default_label
        ));
        self.line("#pragma GCC diagnostic push");
        self.line("#pragma GCC diagnostic ignored \"-Wpedantic\"");
        self.line(&format!("goto *zeo_jt_{}[zeo_idx_{idx_id}];", td.table_id));
        self.line("#pragma GCC diagnostic pop");
        self.line("}");
    }

    fn try_threaded_dispatch_while(
        &mut self,
        id: usize,
        targeted: bool,
        condition: &Expression,
        body: &[S],
    ) -> bool {
        if self.task_state.is_some() {
            return false;
        }
        let Some((
            S::Match {
                dispatch: true,
                value,
                arms,
                ..
            },
            preamble,
        )) = body.split_last()
        else {
            return false;
        };
        if arms.len() < 2 {
            return false;
        }
        let Some((case_values, min, _max, table_len)) = jump_table_plan(arms) else {
            return false;
        };
        if !preamble_is_threadable(preamble) {
            return false;
        }
        self.try_threaded_dispatch_while_inner(
            id,
            targeted,
            condition,
            preamble,
            value,
            arms,
            &case_values,
            min,
            table_len,
        );
        true
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "threaded-dispatch lowering consumes all unpacked match-loop fields"
    )]
    fn try_threaded_dispatch_while_inner(
        &mut self,
        id: usize,
        targeted: bool,
        condition: &Expression,
        preamble: &[S],
        value: &Expression,
        arms: &[crate::check::Arm],
        case_values: &[Option<i128>],
        min: i128,
        table_len: usize,
    ) {
        let table_id = self.next;
        self.next += 1;
        let subject_var = format!("zeo_subj_{table_id}");
        let default_label = format!("zeo_default_{table_id}");
        let entry_label = format!("zeo_entry_{table_id}");
        let break_label = format!("zeo_break_{id}");
        let key = if matches!(value.ty, Type::Integer(_)) {
            subject_var.clone()
        } else {
            format!("{subject_var}.tag")
        };
        let has_default = case_values.iter().any(std::option::Option::is_none);
        let mut entries = vec![format!("&&{default_label}"); table_len];
        for (arm_idx, case_val) in case_values.iter().enumerate() {
            if let Some(v) = case_val {
                let idx = usize::try_from(*v - min).expect("jump table offset fits in usize");
                entries[idx] = format!("&&zeo_arm_{table_id}_{arm_idx}");
            }
        }

        self.line("{");
        for stmt in preamble {
            match stmt {
                S::Local(lid, expr) => self.local(*lid, expr.ty, None),
                S::Uninitialized(lid, ty) => self.local(*lid, *ty, None),
                _ => {}
            }
        }
        self.line(&format!("{} {subject_var};", c_type(value.ty)));

        self.line("#if defined(__GNUC__) || defined(__clang__)");
        self.line(&format!(
            "__extension__ static const void *const zeo_jt_{table_id}[] = {{ {} }};",
            entries.join(", ")
        ));
        self.line(&format!("goto {entry_label};"));
        self.line("#else");
        self.line("for (;;) {");
        if targeted {
            self.line(&format!("zeo_continue_{id}:;"));
        }
        if !matches!(condition.kind, E::Bool(true)) {
            let cond = self.expression(condition);
            self.line(&format!("if (!({cond})) break;"));
        }
        self.emit_preamble_hoisted(preamble);
        let init_subj = self.expression(value);
        self.line(&format!("{subject_var} = {init_subj};"));
        self.line(&format!("switch ({key}) {{"));
        self.line("#endif");

        let td = ThreadedDispatch {
            loop_id: id,
            table_id,
            min,
            table_len,
            value_ty: value.ty,
            condition: condition.clone(),
            preamble: preamble.to_vec(),
            value: value.clone(),
            subject_var: subject_var.clone(),
            default_label: default_label.clone(),
            break_label: break_label.clone(),
            used_break: false,
        };
        let saved_depth = self.inner_loop_depth;
        self.inner_loop_depth = 0;
        self.threaded_dispatch.push(td);

        for (arm_idx, (arm, case_val)) in arms.iter().zip(case_values).enumerate() {
            self.line("#if defined(__GNUC__) || defined(__clang__)");
            if case_val.is_some() {
                self.line(&format!("zeo_arm_{table_id}_{arm_idx}:"));
            } else {
                self.line(&format!("{default_label}:"));
            }
            self.line("#else");
            if let Some(v) = case_val {
                let case_lit = match (value.ty, &arm.literal) {
                    (Type::Integer(int), Some(lit)) => int.literal(lit),
                    _ => v.to_string(),
                };
                self.line(&format!("case {case_lit}:"));
            } else {
                self.line("default:");
            }
            self.line("#endif");
            self.line("{");
            for (bid, field, ty) in &arm.bindings {
                self.local(
                    *bid,
                    *ty,
                    Some(&format!(
                        "{subject_var}.payload.v{}.f{field}",
                        arm.tag.unwrap()
                    )),
                );
            }
            self.statements(&arm.body);
            self.line("}");
            if S::sequence_exits(&arm.body) {
                self.line("#if !(defined(__GNUC__) || defined(__clang__))");
                self.line("break;");
                self.line("#endif");
            } else {
                self.line("#if defined(__GNUC__) || defined(__clang__)");
                let td_cur = self.threaded_dispatch.last().unwrap().clone();
                self.emit_threaded_step(&td_cur);
                self.line("#else");
                self.line("break;");
                self.line("#endif");
            }
        }

        let td_done = self.threaded_dispatch.pop().unwrap();
        self.inner_loop_depth = saved_depth;

        self.line("#if defined(__GNUC__) || defined(__clang__)");
        if !has_default {
            self.line(&format!("{default_label}: __builtin_unreachable();"));
        }
        self.line(&format!("{entry_label}:"));
        self.emit_threaded_step(&td_done);
        self.line("#else");
        if !has_default {
            self.line("#ifdef _MSC_VER");
            self.line("default: __assume(0);");
            self.line("#endif");
        }
        self.line("}");
        self.line("}");
        self.line("#endif");
        if targeted || !matches!(condition.kind, E::Bool(true)) || td_done.used_break {
            self.line(&format!("{break_label}:;"));
        }
        self.line("}");
    }

    fn dispatch_match(&mut self, value: &Expression, arms: &[crate::check::Arm]) {
        let subject_expr = self.expression(value);
        let subject = self.temporary(value.ty, &subject_expr);
        let key = if matches!(value.ty, Type::Integer(_)) {
            subject.clone()
        } else {
            format!("{subject}.tag")
        };
        let Some((case_values, min, _max, table_len)) = jump_table_plan(arms) else {
            let case_values: Vec<Option<i128>> = arms
                .iter()
                .map(|arm| {
                    if let Some(lit) = &arm.literal {
                        Some(lit.parse::<i128>().expect("checked integer literal"))
                    } else {
                        arm.tag.map(|tag| tag as i128)
                    }
                })
                .collect();
            self.line(&format!("switch ({key}) {{"));
            for (arm, case_val) in arms.iter().zip(&case_values) {
                if let Some(v) = case_val {
                    let case_lit = match (value.ty, &arm.literal) {
                        (Type::Integer(int), Some(lit)) => int.literal(lit),
                        _ => v.to_string(),
                    };
                    self.line(&format!("case {case_lit}: {{"));
                } else {
                    self.line("default: {");
                }
                for (id, field, ty) in &arm.bindings {
                    self.local(
                        *id,
                        *ty,
                        Some(&format!("{subject}.payload.v{}.f{field}", arm.tag.unwrap())),
                    );
                }
                self.statements(&arm.body);
                self.line("} break;");
            }
            self.line("}");
            return;
        };
        let table_id = self.next;
        self.next += 1;
        let default_label = format!("zeo_default_{table_id}");
        let end_label = format!("zeo_match_end_{table_id}");
        let mut entries = vec![format!("&&{default_label}"); table_len];
        for (arm_idx, case_val) in case_values.iter().enumerate() {
            if let Some(v) = case_val {
                let idx = usize::try_from(*v - min).expect("jump table offset fits in usize");
                entries[idx] = format!("&&zeo_arm_{table_id}_{arm_idx}");
            }
        }
        let idx_expr = jump_table_index_expr(value.ty, &subject, min);
        let has_default = case_values.iter().any(std::option::Option::is_none);
        self.line("#if defined(__GNUC__) || defined(__clang__)");
        self.line(&format!(
            "__extension__ static const void *const zeo_jt_{table_id}[] = {{ {} }};",
            entries.join(", ")
        ));
        self.line(&format!("uint64_t zeo_idx_{table_id} = {idx_expr};"));
        self.line(&format!(
            "if (zeo_idx_{table_id} >= {table_len}ULL) goto {default_label};"
        ));
        self.line("#pragma GCC diagnostic push");
        self.line("#pragma GCC diagnostic ignored \"-Wpedantic\"");
        self.line(&format!("goto *zeo_jt_{table_id}[zeo_idx_{table_id}];"));
        self.line("#pragma GCC diagnostic pop");
        self.line("#else");
        self.line(&format!("switch ({key}) {{"));
        self.line("#endif");
        for (arm_idx, (arm, case_val)) in arms.iter().zip(case_values).enumerate() {
            self.line("#if defined(__GNUC__) || defined(__clang__)");
            if case_val.is_some() {
                self.line(&format!("zeo_arm_{table_id}_{arm_idx}:"));
            } else {
                self.line(&format!("{default_label}:"));
            }
            self.line("#else");
            if let Some(v) = case_val {
                let case_lit = match (value.ty, &arm.literal) {
                    (Type::Integer(int), Some(lit)) => int.literal(lit),
                    _ => v.to_string(),
                };
                self.line(&format!("case {case_lit}:"));
            } else {
                self.line("default:");
            }
            self.line("#endif");
            self.line("{");
            for (id, field, ty) in &arm.bindings {
                self.local(
                    *id,
                    *ty,
                    Some(&format!("{subject}.payload.v{}.f{field}", arm.tag.unwrap())),
                );
            }
            self.statements(&arm.body);
            self.line("}");
            self.line("#if defined(__GNUC__) || defined(__clang__)");
            self.line(&format!("goto {end_label};"));
            self.line("#else");
            self.line("break;");
            self.line("#endif");
        }
        if !has_default {
            self.line("#if defined(__GNUC__) || defined(__clang__)");
            self.line(&format!("{default_label}: __builtin_unreachable();"));
            self.line("#else");
            self.line("#ifdef _MSC_VER");
            self.line("default: __assume(0);");
            self.line("#endif");
            self.line("#endif");
        }
        self.line("#if defined(__GNUC__) || defined(__clang__)");
        self.line(&format!("{end_label}:;"));
        self.line("#else");
        self.line("}");
        self.line("#endif");
    }
}

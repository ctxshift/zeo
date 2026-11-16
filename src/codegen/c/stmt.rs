use super::*;

impl Emitter<'_> {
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

    pub(super) fn statements(&mut self, statements: &[S]) {
        for statement in statements {
            match statement {
                S::Local(id, value) => {
                    let expression = self.expression(value);
                    self.local(*id, value.ty, Some(&expression));
                }
                S::Uninitialized(id, ty) => self.local(*id, *ty, None),
                S::Return {
                    value,
                    cleanup,
                    tail: true,
                } => {
                    debug_assert!(cleanup.normal.is_empty() && cleanup.error.is_empty());
                    let Some(value) = value else {
                        unreachable!("tail return requires a call expression");
                    };
                    let call = match &value.kind {
                        E::Call(id, arguments) => {
                            let mut values = Vec::new();
                            for argument in arguments {
                                let arg = self.expression(argument);
                                values.push(self.temporary(argument.ty, &arg));
                            }
                            format!(
                                "{}({})",
                                self.program.functions[*id].symbol,
                                values.join(", ")
                            )
                        }
                        E::CallbackCall { callee, arguments } => {
                            let callee_expr = self.expression(callee);
                            let callee_temp = self.temporary(callee.ty, &callee_expr);
                            let mut values = Vec::new();
                            for argument in arguments {
                                let arg = self.expression(argument);
                                values.push(self.temporary(argument.ty, &arg));
                            }
                            format!("{callee_temp}({})", values.join(", "))
                        }
                        _ => unreachable!("tail return requires a direct or callback call"),
                    };
                    if value.ty == Type::Void {
                        self.line("#if defined(__clang__) && defined(__has_attribute)");
                        self.line("#if __has_attribute(musttail)");
                        self.line(&format!("__attribute__((musttail)) return {call};"));
                        self.line("#else");
                        self.line(&format!("{call};"));
                        self.line("return;");
                        self.line("#endif");
                        self.line("#else");
                        self.line(&format!("{call};"));
                        self.line("return;");
                        self.line("#endif");
                    } else {
                        self.line(&format!("ZEO_MUSTTAIL return {call};"));
                    }
                }
                S::Return {
                    value,
                    cleanup,
                    tail: false,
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
                    self.line("for (;;) {");
                    let condition = self.expression(condition);
                    self.line(&format!("if (!({condition})) break;"));
                    self.statements(body);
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
                        let next = self.integer_operation("+", start.ty, &iter, start.ty, &one);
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
                    self.statements(body);
                    if *targeted {
                        self.line(&format!("zeo_continue_{id}:;"));
                    }
                    self.line("}");
                    if *targeted {
                        self.line(&format!("zeo_break_{id}:;"));
                    }
                }
                S::Break(None) => self.line("break;"),
                S::Break(Some(id)) => self.line(&format!("goto zeo_break_{id};")),
                S::Continue(None) => self.line("continue;"),
                S::Continue(Some(id)) => self.line(&format!("goto zeo_continue_{id};")),
                S::Block(body) => {
                    self.line("{");
                    self.statements(body);
                    self.line("}");
                }
                S::Expression(value) => {
                    let result = self.expression(value);
                    if !result.is_empty() {
                        self.line(&format!("(void)({result});"));
                    }
                }
                S::Match {
                    dispatch: true,
                    value,
                    arms,
                } => self.dispatch_match(value, arms),
                S::Match {
                    dispatch: false,
                    value,
                    arms,
                } => self.emit_match(value, arms, None),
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
            self.statements(&arm.body);
            if let Some(tail) = &arm.tail {
                let v = self.expression(tail);
                if let Some(res) = target {
                    self.line(&format!("{res} = {v};"));
                } else if !v.is_empty() {
                    self.line(&format!("(void)({v});"));
                }
            }
            self.statements(&arm.cleanup);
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
        self.statements(&block.statements);
        if let Some(tail) = &block.tail {
            let v = self.expression(tail);
            if let Some(res) = target {
                self.line(&format!("{res} = {v};"));
            } else if !v.is_empty() {
                self.line(&format!("(void)({v});"));
            }
        }
        self.statements(&block.cleanup);
    }

    fn dispatch_match(&mut self, value: &Expression, arms: &[crate::check::Arm]) {
        let subject_expr = self.expression(value);
        let subject = self.temporary(value.ty, &subject_expr);
        let key = if matches!(value.ty, Type::Integer(_)) {
            subject.clone()
        } else {
            format!("{subject}.tag")
        };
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
        let mut bounds: Option<(i128, i128)> = None;
        for v in case_values.iter().flatten() {
            bounds = Some(match bounds {
                Some((min, max)) => (min.min(*v), max.max(*v)),
                None => (*v, *v),
            });
        }
        let use_jump_table = bounds.is_some_and(|(min, max)| {
            min >= i64::MIN as i128 && max <= i64::MAX as i128 && (max - min) <= 256
        });
        if !use_jump_table {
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
        }
        let (min, max) = bounds.unwrap();
        let table_id = self.next;
        self.next += 1;
        let table_len = (max - min + 1) as usize;
        let default_label = format!("zeo_default_{table_id}");
        let end_label = format!("zeo_match_end_{table_id}");
        let mut entries = vec![format!("&&{default_label}"); table_len];
        for (arm_idx, case_val) in case_values.iter().enumerate() {
            if let Some(v) = case_val {
                entries[(*v - min) as usize] = format!("&&zeo_arm_{table_id}_{arm_idx}");
            }
        }
        let idx_expr = match value.ty {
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
        };
        let has_default = case_values.iter().any(|v| v.is_none());
        self.line("#if defined(__GNUC__) || defined(__clang__)");
        self.line(&format!(
            "__extension__ static void *zeo_jt_{table_id}[] = {{ {} }};",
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
        for (arm_idx, (arm, case_val)) in arms.iter().zip(&case_values).enumerate() {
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
            self.line(&format!("{default_label}:;"));
            self.line("#endif");
        }
        self.line("#if defined(__GNUC__) || defined(__clang__)");
        self.line(&format!("{end_label}:;"));
        self.line("#else");
        self.line("}");
        self.line("#endif");
    }
}

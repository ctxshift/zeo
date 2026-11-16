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
                        && value.as_ref().is_some_and(|value| {
                            self.program.types.result_parts(value.ty).is_some()
                        })
                    {
                        self.line(&format!("if ({expression}.tag == 1) {{"));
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
                S::While(condition, body) => {
                    self.line("for (;;) {");
                    let condition = self.expression(condition);
                    self.line(&format!("if (!({condition})) break;"));
                    self.statements(body);
                    self.line("}");
                }
                S::Break => self.line("break;"),
                S::Continue => self.line("continue;"),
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
                S::Match(value, arms) => {
                    let subject = self.expression(value);
                    let subject = self.temporary(value.ty, &subject);
                    let matched = self.temporary(Type::Bool, "false");
                    for arm in arms {
                        let condition = arm.tag.map_or_else(
                            || format!("!{matched}"),
                            |tag| format!("!{matched} && {subject}.tag == {tag}"),
                        );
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
                        if arm.guard.is_some() {
                            self.line("}");
                        }
                        self.line("}");
                    }
                }
            }
        }
    }
}

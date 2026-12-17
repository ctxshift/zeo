use super::{Checker, Diagnostic, E, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::tasks::{Kind, Operation as Op};
impl Checker<'_> {
    pub(super) fn task_storage_type(
        &mut self,
        argument: &syntax::Expression,
        token: &Token,
        kind: Kind,
        operation: &str,
    ) -> Result<Type> {
        if !matches!(argument.kind, E::Name) {
            return Err(Diagnostic::new(
                token.offset,
                format!("{operation} requires an async function name"),
            ));
        }
        let root = Token {
            text: argument.token.text.split('.').next().unwrap().into(),
            ..argument.token.clone()
        };
        if self.lookup(&root).is_some() {
            return Err(Diagnostic::new(
                token.offset,
                format!("{operation} requires an unshadowed async function"),
            ));
        }
        self.types
            .task_type(self.project, self.file, &argument.token, kind)
    }
    pub(super) fn task_value(
        &mut self,
        ty: Type,
        function: usize,
        arguments: Vec<Expression>,
    ) -> Expression {
        let loans = arguments
            .iter()
            .filter_map(|a| self.reference_origin(a))
            .collect();
        let value = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::TaskCreate(function, arguments),
        };
        if self.types.carries_borrow(ty) {
            let loan = self.combine_loans(loans, false);
            self.attach_loan(value, loan)
        } else {
            value
        }
    }
    pub(super) fn await_task(
        &mut self,
        inner: &syntax::Expression,
        token: &Token,
    ) -> Result<Expression> {
        if self.in_deferred {
            return Err(Diagnostic::new(
                token.offset,
                "deferred cleanup cannot suspend; await shutdown explicitly",
            ));
        }
        if !self.asynchronous {
            return Err(Diagnostic::new(
                token.offset,
                "await requires an async function; use task.run with explicit storage at a synchronous boundary",
            ));
        }
        if let E::Call(callee, args) = &inner.kind
            && self.intrinsic_name(&callee.token.text) == "cpu.join"
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "cpu")
            && self
                .lookup(&Token {
                    text: "cpu".into(),
                    ..callee.token.clone()
                })
                .is_none()
        {
            return self.cpu_operation("join", args, token, true);
        }
        if let E::Call(callee, args) = &inner.kind
            && self.intrinsic_name(&callee.token.text) == "task.scoped"
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "task")
            && self
                .lookup(&Token {
                    text: "task".into(),
                    ..callee.token.clone()
                })
                .is_none()
        {
            return self.scoped_tasks(args, token);
        }
        if let E::Call(callee, args) = &inner.kind
            && self.intrinsic_name(&callee.token.text) == "task.suspend"
            && args.is_empty()
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "task")
            && self
                .lookup(&Token {
                    text: "task".into(),
                    ..callee.token.clone()
                })
                .is_none()
        {
            return Ok(Expression {
                source_offset: None,
                ty: Type::Void,
                kind: ExpressionKind::Yield,
            });
        }
        let value = self.expression(inner)?;
        let (kind, task) = self
            .types
            .task(value.ty)
            .ok_or_else(|| Diagnostic::new(token.offset, "await requires a task value"))?;
        if kind != Kind::Value {
            return Err(Diagnostic::new(
                token.offset,
                "await requires an unstarted child task",
            ));
        }
        Ok(Expression {
            source_offset: None,
            ty: task.result,
            kind: ExpressionKind::Await(Box::new(value)),
        })
    }
    fn scoped_tasks(&mut self, args: &[syntax::Expression], token: &Token) -> Result<Expression> {
        if !(3..=9).contains(&args.len()) {
            return Err(Diagnostic::new(
                token.offset,
                "task.scoped expects 2 to 8 tasks followed by a shared cancellation source",
            ));
        }
        let values = args
            .iter()
            .map(|a| self.expression(a))
            .collect::<Result<Vec<_>>>()?;
        let mut results = Vec::new();
        let last = values.len() - 1;
        for value in &values[..last] {
            let Some((Kind::Value, task)) = self.types.task(value.ty) else {
                return Err(Diagnostic::new(
                    token.offset,
                    "task.scoped requires unstarted tasks",
                ));
            };
            if self.types.result_parts(task.result).is_none() {
                return Err(Diagnostic::new(
                    token.offset,
                    "scoped tasks must return Result values",
                ));
            }
            results.push(task.result);
        }
        if !self
            .types
            .reference_parts(values[last].ty)
            .is_some_and(|(ty, mutable)| {
                !mutable
                    && self.types.cancellation_kind(ty) == Some(crate::cancellation::Kind::Source)
            })
        {
            return Err(Diagnostic::new(
                token.offset,
                "task.scoped requires a shared cancellation source",
            ));
        }
        let ty = self.types.tuple(results, token)?;
        Ok(Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::ScopedTasks(values),
        })
    }
    pub(super) fn task_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
        expected: Option<Type>,
    ) -> Result<Expression> {
        if name == "create" {
            let ty = expected.ok_or_else(|| {
                Diagnostic::new(token.offset, "task.create needs an expected Task type")
            })?;
            let Some((Kind::Value, task)) = self.types.task(ty) else {
                return Err(Diagnostic::new(
                    token.offset,
                    "task.create needs an expected unstarted Task type",
                ));
            };
            let task = task.clone();
            let abstract_task = task.function.starts_with("$abstract_task_");
            if !abstract_task && arguments.len() != task.parameters.len() {
                return Err(Diagnostic::new(
                    token.offset,
                    format!(
                        "task.create expects {} root arguments, found {}",
                        task.parameters.len(),
                        arguments.len()
                    ),
                ));
            }
            let mut checked = Vec::new();
            for (index, argument) in arguments.iter().enumerate() {
                let expected = (!abstract_task).then(|| task.parameters[index]);
                let value = self.expression_with(argument, expected)?;
                if let Some(expected) = expected {
                    self.require(value.ty, expected, argument.span())?;
                }
                checked.push(value);
            }
            let id = if abstract_task {
                0
            } else {
                self.project
                    .sources
                    .iter()
                    .flat_map(|source| {
                        source.unit.functions.iter().map(move |function| {
                            format!("{}::{}", source.logical, function.name.text)
                        })
                    })
                    .position(|identity| identity == task.function)
                    .ok_or_else(|| Diagnostic::new(token.offset, "task function is unavailable"))?
            };
            return Ok(self.task_value(ty, id, checked));
        }
        if self.in_deferred && matches!(name, "run" | "poll" | "start") {
            return Err(Diagnostic::new(
                token.offset,
                "deferred cleanup cannot drive task completion",
            ));
        }
        let arity = if name == "start" { 2 } else { 1 };
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong task operation argument count",
            ));
        }
        if name == "storage" {
            let ty = self.task_storage_type(&arguments[0], token, Kind::Storage, "task.storage")?;
            return Ok(Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Task(Op::Storage, vec![]),
            });
        }
        if name == "storage_for" {
            if !matches!(
                &arguments[0].kind,
                E::Borrow { inner, mutable: false } if matches!(inner.kind, E::Name)
            ) {
                return Err(Diagnostic::new(
                    token.offset,
                    "task.storage_for requires &name of an unstarted task",
                ));
            }
            let value = self.expression(&arguments[0])?;
            let Some((task_type, false)) = self.types.reference_parts(value.ty) else {
                return Err(Diagnostic::new(
                    token.offset,
                    "task.storage_for requires a shared task reference",
                ));
            };
            let Some((Kind::Value, task)) = self.types.task(task_type) else {
                return Err(Diagnostic::new(
                    token.offset,
                    "task.storage_for requires an unstarted task",
                ));
            };
            let ty = self.types.task_kind(Kind::Storage, task.clone());
            return Ok(Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Task(Op::Storage, vec![]),
            });
        }
        let first = self.expression(&arguments[0])?;
        let mut values = vec![first];
        let (op, ty) = match name {
            "start" => {
                let Some((storage, true)) = self.types.reference_parts(values[0].ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "task.start requires exclusive caller-owned storage",
                    ));
                };
                let Some((Kind::Storage, task)) = self.types.task(storage) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "task.start requires task storage",
                    ));
                };
                let task = task.clone();
                let expected = self.types.task_kind(Kind::Value, task.clone());
                let value = self.expression_with(&arguments[1], Some(expected))?;
                let abstract_value = matches!(value.ty, Type::Aggregate(key) if self.types.abstract_tasks.contains_key(&key));
                if !abstract_value {
                    self.require(value.ty, expected, arguments[1].span())?;
                } else if !matches!(self.types.task(value.ty), Some((Kind::Value, candidate)) if candidate.function == task.function)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "task storage does not match the abstract task",
                    ));
                }
                values.push(value);
                (Op::Start, self.types.task_kind(Kind::Running, task))
            }
            "poll" => {
                let Some((handle, false)) = self.types.reference_parts(values[0].ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "task.poll requires a shared running handle reference",
                    ));
                };
                if !matches!(self.types.task(handle), Some((Kind::Running, _))) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "task.poll requires a running task",
                    ));
                }
                (Op::Poll, Type::Bool)
            }
            "run" => {
                let Some((Kind::Running, task)) = self.types.task(values[0].ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "task.run requires a moved running task",
                    ));
                };
                (Op::Run, task.result)
            }
            "discard" => {
                let Some((Kind::Value, task)) = self.types.task(values[0].ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "only unstarted tasks may be discarded",
                    ));
                };
                if task
                    .parameters
                    .iter()
                    .any(|t| self.types.owns_resources(*t))
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "cannot discard owning task captures; execute their explicit cleanup",
                    ));
                }
                (Op::Discard, Type::Void)
            }
            _ => return Err(Diagnostic::new(token.offset, "unknown task operation")),
        };
        let loans = values
            .iter()
            .filter_map(|v| self.reference_origin(v))
            .collect();
        let value = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Task(op, values),
        };
        if self.types.carries_borrow(ty) {
            let loan = self.combine_loans(loans, true);
            Ok(self.attach_loan(value, loan))
        } else {
            Ok(value)
        }
    }
}

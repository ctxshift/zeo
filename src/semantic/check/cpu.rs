use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::cpu::Operation as Op;
use crate::tasks::Kind;
impl Checker<'_> {
    pub(super) fn cpu_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
        awaited: bool,
    ) -> Result<Expression> {
        if self.in_deferred {
            return Err(Diagnostic::new(
                token.offset,
                "worker completion must be explicit outside deferred cleanup",
            ));
        }
        if !self.project.settings.atomic32 {
            return Err(Diagnostic::new(
                token.offset,
                "worker executor requires lock-free 32-bit atomics",
            ));
        }
        let op = match name {
            "storage" => Op::Storage,
            "start" => Op::Start,
            "run" => Op::Run,
            "join" if awaited => Op::Join,
            "shutdown" => Op::Shutdown,
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    "unknown worker operation; cpu.join requires await",
                ));
            }
        };
        let arity = if matches!(op, Op::Start) { 2 } else { 1 };
        if args.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong worker operation argument count",
            ));
        }
        if matches!(op, Op::Storage) {
            let ty = self.task_storage_type(&args[0], token, Kind::WorkerStorage, "cpu.storage")?;
            return Ok(Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Cpu(op, vec![], token.offset),
            });
        }
        let first = self.expression(&args[0])?;
        let mut values = vec![first];
        let ty = match op {
            Op::Start | Op::Shutdown => {
                let Some((storage, true)) = self.types.reference_parts(values[0].ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "worker executor requires exclusive caller storage",
                    ));
                };
                let Some((Kind::WorkerStorage, task)) = self.types.task(storage) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "expected worker executor storage",
                    ));
                };
                if matches!(op, Op::Shutdown) {
                    Type::Void
                } else {
                    let task = task.clone();
                    let future = self.types.task_kind(Kind::Value, task.clone());
                    let value = self.expression_with(&args[1], Some(future))?;
                    self.require(value.ty, future, args[1].span())?;
                    values.push(value);
                    let running = self.types.task_kind(Kind::Worker, task);
                    self.types.result(running, future, token)?
                }
            }
            Op::Run | Op::Join => {
                let Some((Kind::Worker, task)) = self.types.task(values[0].ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "worker completion requires a moved worker task",
                    ));
                };
                task.result
            }
            Op::Storage => unreachable!(),
        };
        let loans = values
            .iter()
            .filter_map(|v| self.reference_origin(v))
            .collect();
        let value = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Cpu(op, values, token.offset),
        };
        if self.types.carries_borrow(ty) {
            let loan = self.combine_loans(loans, true);
            Ok(self.attach_loan(value, loan))
        } else {
            Ok(value)
        }
    }
}

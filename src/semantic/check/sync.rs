use super::*;
use crate::sync::{Kind, Operation as Op};

impl Checker<'_> {
    pub(super) fn sync_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let (op, arity) = match name {
            "mutex" => (Op::Mutex, 0),
            "lock" => (Op::Lock, 1),
            "unlock" => (Op::Unlock, 1),
            "destroy" => (Op::Destroy, 1),
            "rwlock" => (Op::RwLock, 0),
            "read_lock" => (Op::ReadLock, 1),
            "read_unlock" => (Op::ReadUnlock, 1),
            "write_lock" => (Op::WriteLock, 1),
            "write_unlock" => (Op::WriteUnlock, 1),
            "destroy_rwlock" => (Op::DestroyRwLock, 1),
            "condvar" => (Op::Condvar, 0),
            "cond_wait" => (Op::CondWait, 2),
            "cond_signal" => (Op::CondSignal, 1),
            "cond_broadcast" => (Op::CondBroadcast, 1),
            "destroy_condvar" => (Op::DestroyCondvar, 1),
            "spawn_thread" => (Op::SpawnThread, 2),
            "join_thread" => (Op::JoinThread, 1),
            _ => {
                return Err(Diagnostic::new(token.offset, "unknown sync operation"));
            }
        };
        if args.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong sync operation argument count",
            ));
        }
        let require_shared_sync = |checker: &Self, ty: Type, expected: Kind, msg: &str| {
            if !checker
                .types
                .reference_parts(ty)
                .is_some_and(|(inner, mutable)| {
                    !mutable && checker.types.sync_kind(inner) == Some(expected)
                })
            {
                return Err(Diagnostic::new(token.offset, msg));
            }
            Ok(())
        };
        match op {
            Op::Mutex => Ok(Expression {
                ty: self.types.sync(Kind::Mutex),
                kind: ExpressionKind::Sync(op, vec![]),
            }),
            Op::RwLock => Ok(Expression {
                ty: self.types.sync(Kind::RwLock),
                kind: ExpressionKind::Sync(op, vec![]),
            }),
            Op::Condvar => Ok(Expression {
                ty: self.types.sync(Kind::Condvar),
                kind: ExpressionKind::Sync(op, vec![]),
            }),
            Op::Lock | Op::Unlock => {
                let target = self.expression(&args[0])?;
                require_shared_sync(
                    self,
                    target.ty,
                    Kind::Mutex,
                    "sync operation requires a shared reference to a Mutex",
                )?;
                Ok(Expression {
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            Op::ReadLock | Op::ReadUnlock | Op::WriteLock | Op::WriteUnlock => {
                let target = self.expression(&args[0])?;
                require_shared_sync(
                    self,
                    target.ty,
                    Kind::RwLock,
                    "sync operation requires a shared reference to an RwLock",
                )?;
                Ok(Expression {
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            Op::CondSignal | Op::CondBroadcast => {
                let target = self.expression(&args[0])?;
                require_shared_sync(
                    self,
                    target.ty,
                    Kind::Condvar,
                    "sync operation requires a shared reference to a Condvar",
                )?;
                Ok(Expression {
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            Op::CondWait => {
                let condvar = self.expression(&args[0])?;
                require_shared_sync(
                    self,
                    condvar.ty,
                    Kind::Condvar,
                    "cond_wait first argument must be a shared reference to a Condvar",
                )?;
                let mutex = self.expression(&args[1])?;
                require_shared_sync(
                    self,
                    mutex.ty,
                    Kind::Mutex,
                    "cond_wait second argument must be a shared reference to a Mutex",
                )?;
                Ok(Expression {
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(op, vec![condvar, mutex]),
                })
            }
            Op::Destroy => {
                let target = self.expression(&args[0])?;
                let resolved = match self.types.sync_kind(target.ty) {
                    Some(Kind::Mutex) => Op::Destroy,
                    Some(Kind::RwLock) => Op::DestroyRwLock,
                    Some(Kind::Condvar) => Op::DestroyCondvar,
                    _ => {
                        return Err(Diagnostic::new(
                            args[0].span().start,
                            "std.sync.destroy requires a Mutex, RwLock, or Condvar",
                        ));
                    }
                };
                Ok(Expression {
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(resolved, vec![target]),
                })
            }
            Op::DestroyRwLock => {
                let rwlock_ty = self.types.sync(Kind::RwLock);
                let target = self.expression_with(&args[0], Some(rwlock_ty))?;
                self.require(target.ty, rwlock_ty, args[0].span())?;
                Ok(Expression {
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            Op::DestroyCondvar => {
                let condvar_ty = self.types.sync(Kind::Condvar);
                let target = self.expression_with(&args[0], Some(condvar_ty))?;
                self.require(target.ty, condvar_ty, args[0].span())?;
                Ok(Expression {
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            Op::SpawnThread => {
                let raw_ptr_ty = self.types.memory(crate::memory::Kind::RawPointer);
                let cb_ty = self.types.callback(vec![raw_ptr_ty], Type::I32, token)?;
                let cb = self.expression_with(&args[0], Some(cb_ty))?;
                self.require(cb.ty, cb_ty, args[0].span())?;
                let send_ptr_ty = self.types.memory(crate::memory::Kind::SendRawPtr);
                let arg = self.expression_with(&args[1], Some(send_ptr_ty))?;
                self.require(arg.ty, send_ptr_ty, args[1].span())?;
                Ok(Expression {
                    ty: self.types.sync(Kind::Thread),
                    kind: ExpressionKind::Sync(op, vec![cb, arg]),
                })
            }
            Op::JoinThread => {
                let thread_ty = self.types.sync(Kind::Thread);
                let target = self.expression_with(&args[0], Some(thread_ty))?;
                self.require(target.ty, thread_ty, args[0].span())?;
                Ok(Expression {
                    ty: Type::I32,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
        }
    }
}

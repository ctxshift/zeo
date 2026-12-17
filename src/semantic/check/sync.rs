use super::{
    Checker, Diagnostic, Expression, ExpressionKind, Integer, Result, Token, Type, borrow, syntax,
};
use crate::sync::{Kind, Operation as Op};
use std::collections::BTreeSet;

impl Checker<'_> {
    fn sync_usize_type(&self) -> Type {
        Type::Integer(Integer {
            signed: false,
            bits: self.project.settings.pointer_bits,
            index: true,
        })
    }

    fn sync_u64_type() -> Type {
        Type::Integer(Integer {
            signed: false,
            bits: 64,
            index: false,
        })
    }

    fn sync_ref_kind(&self, ty: Type) -> Option<(Kind, bool)> {
        let (inner, mutable) = self.types.reference_parts(ty)?;
        let kind = self.types.sync_kind(inner)?;
        Some((kind, mutable))
    }

    fn require_atomic32(&self, offset: usize) -> Result<()> {
        if !self.project.settings.atomic32 && !self.project.settings.single_threaded {
            return Err(Diagnostic::new(
                offset,
                "target does not provide declared lock-free 32-bit atomics",
            ));
        }
        Ok(())
    }

    fn attach_sync_loan(
        &mut self,
        expr: Expression,
        src_loan: Option<borrow::Loan>,
        opaque: bool,
        mutable: bool,
    ) -> Expression {
        let mut src =
            src_loan.unwrap_or_else(|| self.new_loan(Vec::new(), mutable, BTreeSet::default()));
        if opaque {
            for origin in &mut src.origins {
                origin.opaque = true;
            }
        }
        let loan = self.combine_loans(vec![src], mutable);
        self.attach_loan(expr, loan)
    }

    fn check_typed_sync_value(
        &mut self,
        arg: &syntax::Expression,
        expected: Option<Type>,
        unwrap_result: bool,
        pred: fn(Kind) -> Option<Type>,
        token: &Token,
    ) -> Result<Expression> {
        let hint = if unwrap_result {
            expected.and_then(|t| self.types.result_parts(t).map(|(ok, _)| ok))
        } else {
            expected
        }
        .and_then(|t| self.types.sync_kind(t))
        .and_then(pred);
        let val = self.expression_with(arg, hint)?;
        self.types.value_type(val.ty, token)?;
        self.types.owner_element(val.ty, token)?;
        Ok(val)
    }

    fn require_non_resource_destroy(
        &self,
        inner: Type,
        op_name: &str,
        alt: &str,
        offset: usize,
    ) -> Result<()> {
        if self.types.owns_resources(inner) || self.types.contains_result(inner) {
            return Err(Diagnostic::new(
                offset,
                format!(
                    "intrinsic.sync.{op_name} cannot discard resource-owning inner value; use intrinsic.sync.{alt}"
                ),
            ));
        }
        Ok(())
    }

    fn sync_lock_op(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let target = self.expression(&args[0])?;
        let src_loan = self.reference_origin(&target);
        match name {
            "lock" | "try_lock" => {
                let is_try = name == "try_lock";
                match self.sync_ref_kind(target.ty) {
                    Some((Kind::Mutex, false)) => Ok(Expression {
                        source_offset: None,
                        ty: if is_try { Type::Bool } else { Type::Void },
                        kind: ExpressionKind::Sync(
                            if is_try { Op::TryLock } else { Op::Lock },
                            vec![target],
                        ),
                    }),
                    Some((Kind::MutexValue(inner), false)) => {
                        let guard_ty = self.types.sync(Kind::MutexGuard(inner));
                        let out_ty = if is_try {
                            self.types.optional(guard_ty, token)?
                        } else {
                            guard_ty
                        };
                        let expr = Expression {
                            source_offset: None,
                            ty: out_ty,
                            kind: ExpressionKind::Sync(
                                if is_try {
                                    Op::TryLockValue
                                } else {
                                    Op::LockValue
                                },
                                vec![target],
                            ),
                        };
                        Ok(self.attach_sync_loan(expr, src_loan, false, false))
                    }
                    Some((Kind::SpinLock(inner), false)) => {
                        self.require_atomic32(token.offset)?;
                        let guard_ty = self.types.sync(Kind::SpinGuard(inner));
                        let out_ty = if is_try {
                            self.types.optional(guard_ty, token)?
                        } else {
                            guard_ty
                        };
                        let expr = Expression {
                            source_offset: None,
                            ty: out_ty,
                            kind: ExpressionKind::Sync(
                                if is_try {
                                    Op::TryLockSpin
                                } else {
                                    Op::LockSpin
                                },
                                vec![target],
                            ),
                        };
                        Ok(self.attach_sync_loan(expr, src_loan, false, false))
                    }
                    _ => Err(Diagnostic::new(
                        token.offset,
                        "sync operation requires a shared reference to a Mutex or SpinLock",
                    )),
                }
            }
            "read_lock" | "try_read_lock" | "write_lock" | "try_write_lock" => {
                let is_write = matches!(name, "write_lock" | "try_write_lock");
                let is_try = matches!(name, "try_read_lock" | "try_write_lock");
                match self.sync_ref_kind(target.ty) {
                    Some((Kind::RwLock, false)) => {
                        let op = match (is_write, is_try) {
                            (false, false) => Op::ReadLock,
                            (false, true) => Op::TryReadLock,
                            (true, false) => Op::WriteLock,
                            (true, true) => Op::TryWriteLock,
                        };
                        Ok(Expression {
                            source_offset: None,
                            ty: if is_try { Type::Bool } else { Type::Void },
                            kind: ExpressionKind::Sync(op, vec![target]),
                        })
                    }
                    Some((Kind::RwLockValue(inner), false)) => {
                        let guard_ty = self.types.sync(if is_write {
                            Kind::RwWriteGuard(inner)
                        } else {
                            Kind::RwReadGuard(inner)
                        });
                        let out_ty = if is_try {
                            self.types.optional(guard_ty, token)?
                        } else {
                            guard_ty
                        };
                        let op = match (is_write, is_try) {
                            (false, false) => Op::ReadLockValue,
                            (false, true) => Op::TryReadLockValue,
                            (true, false) => Op::WriteLockValue,
                            (true, true) => Op::TryWriteLockValue,
                        };
                        let expr = Expression {
                            source_offset: None,
                            ty: out_ty,
                            kind: ExpressionKind::Sync(op, vec![target]),
                        };
                        Ok(self.attach_sync_loan(expr, src_loan, false, false))
                    }
                    _ => Err(Diagnostic::new(
                        token.offset,
                        "sync operation requires a shared reference to an RwLock",
                    )),
                }
            }
            "guard_get" | "guard_get_mut" => {
                let want_mut = name == "guard_get_mut";
                let inner = match self.sync_ref_kind(target.ty) {
                    Some((
                        Kind::MutexGuard(inner)
                        | Kind::RwWriteGuard(inner)
                        | Kind::SpinGuard(inner),
                        m,
                    )) if m == want_mut => inner,
                    Some((Kind::RwReadGuard(inner), false)) if !want_mut => inner,
                    Some((Kind::RwReadGuard(_), true)) if want_mut => {
                        return Err(Diagnostic::new(
                            token.offset,
                            "cannot mutably borrow through RwReadGuard",
                        ));
                    }
                    _ => {
                        return Err(Diagnostic::new(
                            token.offset,
                            if want_mut {
                                "intrinsic.sync.guard_get_mut requires &mut MutexGuard<T>, &mut RwWriteGuard<T>, or &mut SpinGuard<T>"
                            } else {
                                "intrinsic.sync.guard_get requires &MutexGuard<T>, &RwReadGuard<T>, &RwWriteGuard<T>, or &SpinGuard<T>"
                            },
                        ));
                    }
                };
                let ref_ty = self.types.reference(inner, want_mut, token)?;
                let op = if want_mut {
                    Op::GuardGetMut
                } else {
                    Op::GuardGet
                };
                let expr = Expression {
                    source_offset: None,
                    ty: ref_ty,
                    kind: ExpressionKind::Sync(op, vec![target]),
                };
                Ok(self.attach_sync_loan(expr, src_loan, true, want_mut))
            }
            "unlock" => {
                let op = if matches!(self.sync_ref_kind(target.ty), Some((Kind::Mutex, false))) {
                    Op::Unlock
                } else {
                    match self.types.sync_kind(target.ty) {
                        Some(Kind::MutexGuard(_)) => Op::UnlockMutexGuard,
                        Some(Kind::RwReadGuard(_)) => Op::UnlockRwReadGuard,
                        Some(Kind::RwWriteGuard(_)) => Op::UnlockRwWriteGuard,
                        Some(Kind::SpinGuard(_)) => Op::UnlockSpinGuard,
                        _ => {
                            return Err(Diagnostic::new(
                                token.offset,
                                "intrinsic.sync.unlock requires &Mutex or a moved lock guard",
                            ));
                        }
                    }
                };
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            "into_inner" => {
                let (op, out_ty) = match self.types.sync_kind(target.ty) {
                    Some(Kind::MutexValue(inner)) => (Op::IntoInnerMutex, inner),
                    Some(Kind::RwLockValue(inner)) => (Op::IntoInnerRwLock, inner),
                    Some(Kind::SpinLock(inner)) => (Op::IntoInnerSpinLock, inner),
                    _ => {
                        return Err(Diagnostic::new(
                            args[0].span().start,
                            "intrinsic.sync.into_inner requires a moved Mutex<T>, RwLock<T>, or SpinLock<T>",
                        ));
                    }
                };
                Ok(Expression {
                    source_offset: None,
                    ty: out_ty,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            _ => unreachable!(),
        }
    }

    fn sync_arc_op(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let target = self.expression(&args[0])?;
        let src_loan = self.reference_origin(&target);
        match name {
            "arc_clone" | "arc_get" | "arc_count" => {
                let Some((Kind::Arc(inner), false)) = self.sync_ref_kind(target.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "Arc operation requires a shared reference &Arc<T>",
                    ));
                };
                match name {
                    "arc_clone" => Ok(Expression {
                        source_offset: None,
                        ty: self.types.sync(Kind::Arc(inner)),
                        kind: ExpressionKind::Sync(Op::ArcClone, vec![target]),
                    }),
                    "arc_count" => Ok(Expression {
                        source_offset: None,
                        ty: self.sync_usize_type(),
                        kind: ExpressionKind::Sync(Op::ArcCount, vec![target]),
                    }),
                    "arc_get" => {
                        let ref_ty = self.types.reference(inner, false, token)?;
                        let expr = Expression {
                            source_offset: None,
                            ty: ref_ty,
                            kind: ExpressionKind::Sync(Op::ArcGet, vec![target]),
                        };
                        Ok(self.attach_sync_loan(expr, src_loan, true, false))
                    }
                    _ => unreachable!(),
                }
            }
            "arc_release" | "arc_drop" => {
                let Some(Kind::Arc(inner)) = self.types.sync_kind(target.ty) else {
                    return Err(Diagnostic::new(
                        args[0].span().start,
                        "Arc cleanup requires a moved Arc<T>",
                    ));
                };
                if name == "arc_drop" {
                    self.require_non_resource_destroy(
                        inner,
                        "arc_drop",
                        "arc_release",
                        args[0].span().start,
                    )?;
                    Ok(Expression {
                        source_offset: None,
                        ty: Type::Void,
                        kind: ExpressionKind::Sync(Op::ArcDrop, vec![target]),
                    })
                } else {
                    Ok(Expression {
                        source_offset: None,
                        ty: self.types.optional(inner, token)?,
                        kind: ExpressionKind::Sync(Op::ArcRelease, vec![target]),
                    })
                }
            }
            _ => unreachable!(),
        }
    }

    fn sync_spawn_op(
        &mut self,
        scoped: bool,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let closure = self.expression(&args[0])?;
        let closure_loan = self.reference_origin(&closure);
        let closure_excl = self.types.exclusive_reference(closure.ty);
        let Some(info) = self.types.closure(closure.ty).cloned() else {
            return Err(Diagnostic::new(
                token.offset,
                "intrinsic.sync.spawn requires a zero-argument closure",
            ));
        };
        if !info.parameters.is_empty() {
            return Err(Diagnostic::new(
                token.offset,
                "intrinsic.sync.spawn requires a zero-argument closure",
            ));
        }
        if !scoped && self.types.carries_borrow(closure.ty) {
            return Err(Diagnostic::new(
                token.offset,
                "intrinsic.sync.spawn requires a closure without borrowed captures; use intrinsic.sync.spawn_scoped or Arc<T>",
            ));
        }
        if info.result != Type::Void {
            self.types.value_type(info.result, token)?;
        }
        if self.types.carries_borrow(info.result) {
            return Err(Diagnostic::new(
                token.offset,
                "thread return type cannot carry borrowed references",
            ));
        }
        let function = self
            .project
            .sources
            .iter()
            .flat_map(|source| {
                source
                    .unit
                    .functions
                    .iter()
                    .map(move |function| (source, function))
            })
            .enumerate()
            .find(|(_, (source, function))| {
                format!("{}::{}", source.logical, function.name.text) == info.function
            })
            .map(|(id, _)| id)
            .ok_or_else(|| Diagnostic::new(token.offset, "closure body is unavailable"))?;
        let handle_ty = self.types.sync(if scoped {
            Kind::ScopedThread(info.result)
        } else {
            Kind::JoinHandle(info.result)
        });
        let op = Op::SpawnClosure {
            function,
            scoped,
            offset: token.offset,
        };
        let expr = Expression {
            source_offset: None,
            ty: handle_ty,
            kind: ExpressionKind::Sync(op, vec![closure]),
        };
        if scoped {
            let loans = closure_loan.into_iter().collect();
            let loan = self.combine_loans(loans, closure_excl);
            Ok(self.attach_loan(expr, loan))
        } else {
            Ok(expr)
        }
    }

    pub(super) fn sync_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let valid_arity = match name {
            "mutex" | "rwlock" => matches!(args.len(), 0 | 1),
            "condvar" => args.is_empty(),
            "cond_wait" | "spawn_thread" => args.len() == 2,
            "cond_wait_timeout" => args.len() == 3,
            "lock" | "try_lock" | "read_lock" | "try_read_lock" | "write_lock"
            | "try_write_lock" | "read_unlock" | "write_unlock" | "unlock" | "guard_get"
            | "guard_get_mut" | "into_inner" | "spinlock" | "cond_signal" | "cond_broadcast"
            | "destroy" | "destroy_rwlock" | "destroy_condvar" | "arc" | "try_arc"
            | "arc_clone" | "arc_get" | "arc_count" | "arc_release" | "arc_drop" | "spawn"
            | "spawn_scoped" | "join_thread" | "join" => args.len() == 1,
            _ => return Err(Diagnostic::new(token.offset, "unknown sync operation")),
        };
        if !valid_arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong sync operation argument count",
            ));
        }
        match name {
            "mutex" if args.is_empty() => Ok(Expression {
                source_offset: None,
                ty: self.types.sync(Kind::Mutex),
                kind: ExpressionKind::Sync(Op::Mutex, vec![]),
            }),
            "mutex" => {
                let val = self.check_typed_sync_value(
                    &args[0],
                    expected,
                    false,
                    |k| match k {
                        Kind::MutexValue(inner) => Some(inner),
                        _ => None,
                    },
                    token,
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.sync(Kind::MutexValue(val.ty)),
                    kind: ExpressionKind::Sync(Op::MutexValue, vec![val]),
                })
            }
            "rwlock" if args.is_empty() => Ok(Expression {
                source_offset: None,
                ty: self.types.sync(Kind::RwLock),
                kind: ExpressionKind::Sync(Op::RwLock, vec![]),
            }),
            "rwlock" => {
                let val = self.check_typed_sync_value(
                    &args[0],
                    expected,
                    false,
                    |k| match k {
                        Kind::RwLockValue(inner) => Some(inner),
                        _ => None,
                    },
                    token,
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.sync(Kind::RwLockValue(val.ty)),
                    kind: ExpressionKind::Sync(Op::RwLockValue, vec![val]),
                })
            }
            "condvar" => Ok(Expression {
                source_offset: None,
                ty: self.types.sync(Kind::Condvar),
                kind: ExpressionKind::Sync(Op::Condvar, vec![]),
            }),
            "spinlock" => {
                self.require_atomic32(token.offset)?;
                let val = self.check_typed_sync_value(
                    &args[0],
                    expected,
                    false,
                    |k| match k {
                        Kind::SpinLock(inner) => Some(inner),
                        _ => None,
                    },
                    token,
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.sync(Kind::SpinLock(val.ty)),
                    kind: ExpressionKind::Sync(Op::SpinLock, vec![val]),
                })
            }
            "lock" | "try_lock" | "read_lock" | "try_read_lock" | "write_lock"
            | "try_write_lock" | "guard_get" | "guard_get_mut" | "unlock" | "into_inner" => {
                self.sync_lock_op(name, args, token)
            }
            "read_unlock" | "write_unlock" => {
                let target = self.expression(&args[0])?;
                if !matches!(self.sync_ref_kind(target.ty), Some((Kind::RwLock, false))) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "sync operation requires a shared reference to an RwLock",
                    ));
                }
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(
                        if name == "read_unlock" {
                            Op::ReadUnlock
                        } else {
                            Op::WriteUnlock
                        },
                        vec![target],
                    ),
                })
            }
            "cond_signal" | "cond_broadcast" => {
                let target = self.expression(&args[0])?;
                if !matches!(self.sync_ref_kind(target.ty), Some((Kind::Condvar, false))) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "sync operation requires a shared reference to a Condvar",
                    ));
                }
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(
                        if name == "cond_signal" {
                            Op::CondSignal
                        } else {
                            Op::CondBroadcast
                        },
                        vec![target],
                    ),
                })
            }
            "cond_wait" | "cond_wait_timeout" => {
                let condvar = self.expression(&args[0])?;
                if !matches!(self.sync_ref_kind(condvar.ty), Some((Kind::Condvar, false))) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "condvar wait first argument must be a shared reference to a Condvar",
                    ));
                }
                let lock = self.expression(&args[1])?;
                let is_guard = match self.sync_ref_kind(lock.ty) {
                    Some((Kind::Mutex, false)) => false,
                    Some((Kind::MutexGuard(_), true)) => true,
                    _ => {
                        return Err(Diagnostic::new(
                            args[1].span().start,
                            "condvar wait second argument must be &Mutex or &mut MutexGuard<T>",
                        ));
                    }
                };
                if name == "cond_wait_timeout" {
                    let u64_ty = Self::sync_u64_type();
                    let timeout = self.expression_with(&args[2], Some(u64_ty))?;
                    self.require(timeout.ty, u64_ty, args[2].span())?;
                    let op = if is_guard {
                        Op::CondWaitTimeoutGuard
                    } else {
                        Op::CondWaitTimeout
                    };
                    Ok(Expression {
                        source_offset: None,
                        ty: Type::Bool,
                        kind: ExpressionKind::Sync(op, vec![condvar, lock, timeout]),
                    })
                } else {
                    let op = if is_guard {
                        Op::CondWaitGuard
                    } else {
                        Op::CondWait
                    };
                    Ok(Expression {
                        source_offset: None,
                        ty: Type::Void,
                        kind: ExpressionKind::Sync(op, vec![condvar, lock]),
                    })
                }
            }
            "destroy" => {
                let target = self.expression(&args[0])?;
                let resolved = match self.types.sync_kind(target.ty) {
                    Some(Kind::Mutex) => Op::Destroy,
                    Some(Kind::RwLock) => Op::DestroyRwLock,
                    Some(Kind::Condvar) => Op::DestroyCondvar,
                    Some(Kind::MutexValue(inner)) => {
                        self.require_non_resource_destroy(
                            inner,
                            "destroy",
                            "into_inner",
                            args[0].span().start,
                        )?;
                        Op::DestroyMutexValue
                    }
                    Some(Kind::RwLockValue(inner)) => {
                        self.require_non_resource_destroy(
                            inner,
                            "destroy",
                            "into_inner",
                            args[0].span().start,
                        )?;
                        Op::DestroyRwLockValue
                    }
                    _ => {
                        return Err(Diagnostic::new(
                            args[0].span().start,
                            "intrinsic.sync.destroy requires a Mutex, RwLock, or Condvar",
                        ));
                    }
                };
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(resolved, vec![target]),
                })
            }
            "destroy_rwlock" => {
                let target = self.expression(&args[0])?;
                let resolved = match self.types.sync_kind(target.ty) {
                    Some(Kind::RwLock) => Op::DestroyRwLock,
                    Some(Kind::RwLockValue(inner)) => {
                        self.require_non_resource_destroy(
                            inner,
                            "destroy",
                            "into_inner",
                            args[0].span().start,
                        )?;
                        Op::DestroyRwLockValue
                    }
                    _ => {
                        return Err(Diagnostic::new(
                            args[0].span().start,
                            "intrinsic.sync.destroy_rwlock requires an RwLock",
                        ));
                    }
                };
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(resolved, vec![target]),
                })
            }
            "destroy_condvar" => {
                let condvar_ty = self.types.sync(Kind::Condvar);
                let target = self.expression_with(&args[0], Some(condvar_ty))?;
                self.require(target.ty, condvar_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Sync(Op::DestroyCondvar, vec![target]),
                })
            }
            "arc" | "try_arc" => {
                let is_try = name == "try_arc";
                let val = self.check_typed_sync_value(
                    &args[0],
                    expected,
                    is_try,
                    |k| match k {
                        Kind::Arc(inner) => Some(inner),
                        _ => None,
                    },
                    token,
                )?;
                let inner_ty = val.ty;
                let arc_ty = self.types.sync(Kind::Arc(inner_ty));
                let out_ty = if is_try {
                    self.types.result(arc_ty, inner_ty, token)?
                } else {
                    arc_ty
                };
                Ok(Expression {
                    source_offset: None,
                    ty: out_ty,
                    kind: ExpressionKind::Sync(
                        if is_try { Op::TryArc } else { Op::Arc },
                        vec![val],
                    ),
                })
            }
            "arc_clone" | "arc_get" | "arc_count" | "arc_release" | "arc_drop" => {
                self.sync_arc_op(name, args, token)
            }
            "spawn_thread" => {
                let raw_ptr_ty = self.types.memory(crate::memory::Kind::RawPointer);
                let cb_ty = self.types.callback(vec![raw_ptr_ty], Type::I32, token)?;
                let cb = self.expression_with(&args[0], Some(cb_ty))?;
                self.require(cb.ty, cb_ty, args[0].span())?;
                let send_ptr_ty = self.types.memory(crate::memory::Kind::SendRawPtr);
                let arg = self.expression_with(&args[1], Some(send_ptr_ty))?;
                self.require(arg.ty, send_ptr_ty, args[1].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.types.sync(Kind::Thread),
                    kind: ExpressionKind::Sync(Op::SpawnThread, vec![cb, arg]),
                })
            }
            "spawn" | "spawn_scoped" => self.sync_spawn_op(name == "spawn_scoped", args, token),
            "join_thread" => {
                let thread_ty = self.types.sync(Kind::Thread);
                let target = self.expression_with(&args[0], Some(thread_ty))?;
                self.require(target.ty, thread_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::I32,
                    kind: ExpressionKind::Sync(Op::JoinThread, vec![target]),
                })
            }
            "join" => {
                let target = self.expression(&args[0])?;
                let (op, out_ty) = match self.types.sync_kind(target.ty) {
                    Some(Kind::Thread) => (Op::JoinThread, Type::I32),
                    Some(Kind::JoinHandle(res) | Kind::ScopedThread(res)) => (Op::JoinClosure, res),
                    _ => {
                        return Err(Diagnostic::new(
                            args[0].span().start,
                            "intrinsic.sync.join requires a moved Thread, JoinHandle<R>, or ScopedThread<R>",
                        ));
                    }
                };
                Ok(Expression {
                    source_offset: None,
                    ty: out_ty,
                    kind: ExpressionKind::Sync(op, vec![target]),
                })
            }
            _ => unreachable!(),
        }
    }
}

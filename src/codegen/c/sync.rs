use super::{Emitter, Expression, Type, c_type};
use crate::sync::Operation as Op;

pub(super) fn thread_entry_prefix(function: usize, closure_ty: Type, handle_ty: Type) -> String {
    format!(
        "zeo_spawn_{function}_{}_{}",
        c_type(closure_ty),
        c_type(handle_ty)
    )
}

impl Emitter<'_> {
    pub(super) fn thread_entry_adapter(
        &mut self,
        function_id: usize,
        closure_ty: Type,
        handle_ty: Type,
    ) {
        let prefix = thread_entry_prefix(function_id, closure_ty, handle_ty);
        let closure_c = c_type(closure_ty);
        let handle_c = c_type(handle_ty);
        let info = self
            .program
            .types
            .closure(closure_ty)
            .expect("closure type");
        let args: Vec<_> = (0..info.captures.len())
            .map(|i| format!("zeo_ctx->env.f{i}"))
            .collect();
        let call = format!(
            "{}({})",
            self.program.functions[function_id].symbol,
            args.join(", ")
        );
        self.line(&format!(
            "typedef struct {{ {closure_c} env; {handle_c}_slot slot; }} {prefix}_ctx;"
        ));
        self.line(&format!(
            "static int32_t {prefix}_fn(uint8_t *zeo_raw) {{ {prefix}_ctx *zeo_ctx = ({prefix}_ctx *)zeo_raw; {} return 0; }}",
            if info.result == Type::Void {
                format!("{call};")
            } else {
                format!("zeo_ctx->slot.value = {call};")
            }
        ));
    }

    fn typed_lock_inner_c(&self, ref_ty: Type) -> String {
        let inner = self
            .program
            .types
            .reference_parts(ref_ty)
            .and_then(|(ty, _)| self.program.types.sync_kind(ty))
            .and_then(crate::semantic::sync::Kind::inner)
            .expect("typed lock inner");
        c_type(inner)
    }

    pub(super) fn sync_operation(
        &mut self,
        op: Op,
        args: &[Expression],
        ty: Type,
        offset: Option<usize>,
    ) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        match op {
            Op::Mutex => self.temporary(ty, "zeo_mutex_init()"),
            Op::MutexValue => {
                let res = self.temporary(ty, "{0}");
                self.line(&format!(
                    "{res}.lock = zeo_mutex_init(); {res}.value = {};",
                    values[0]
                ));
                res
            }
            Op::Lock => {
                self.line(&format!("zeo_mutex_lock({});", values[0]));
                String::new()
            }
            Op::LockValue => {
                let res = self.temporary(ty, "{0}");
                let inner_c = self.typed_lock_inner_c(args[0].ty);
                let ptr = &values[0];
                self.line(&format!(
                    "zeo_mutex_lock(&({ptr}->lock)); {res}.lock = (zeo_mutex *)&({ptr}->lock); {res}.value = ({inner_c} *)&({ptr}->value);"
                ));
                res
            }
            Op::TryLock => self.temporary(ty, &format!("zeo_mutex_try_lock({})", values[0])),
            Op::TryLockValue => {
                let res = self.temporary(ty, "{0}");
                let inner_c = self.typed_lock_inner_c(args[0].ty);
                let ptr = &values[0];
                self.line(&format!(
                    "if (zeo_mutex_try_lock(&({ptr}->lock))) {{ {res}.tag = 1; {res}.payload.v1.f0.lock = (zeo_mutex *)&({ptr}->lock); {res}.payload.v1.f0.value = ({inner_c} *)&({ptr}->value); }} else {{ {res}.tag = 0; }}"
                ));
                res
            }
            Op::Unlock => {
                self.line(&format!("zeo_mutex_unlock({});", values[0]));
                String::new()
            }
            Op::UnlockMutexGuard => {
                self.line(&format!("zeo_mutex_unlock({}.lock);", values[0]));
                String::new()
            }
            Op::IntoInnerMutex => {
                let res = self.temporary(ty, &format!("{}.value", values[0]));
                self.line(&format!("zeo_mutex_destroy({}.lock);", values[0]));
                res
            }
            Op::SpinLock => {
                let res = self.temporary(ty, "{0}");
                self.line(&format!("{res}.value = {};", values[0]));
                res
            }
            Op::LockSpin => {
                let res = self.temporary(ty, "{0}");
                let inner_c = self.typed_lock_inner_c(args[0].ty);
                let ptr = &values[0];
                let site = self.panic_site(offset);
                self.line(&format!(
                    "zeo_spinlock_lock(&({ptr}->state), {site}); {res}.lock = (zeo_atomic_u32 *)&({ptr}->state); {res}.value = ({inner_c} *)&({ptr}->value);"
                ));
                res
            }
            Op::TryLockSpin => {
                let res = self.temporary(ty, "{0}");
                let inner_c = self.typed_lock_inner_c(args[0].ty);
                let ptr = &values[0];
                self.line(&format!(
                    "if (zeo_spinlock_try_lock(&({ptr}->state))) {{ {res}.tag = 1; {res}.payload.v1.f0.lock = (zeo_atomic_u32 *)&({ptr}->state); {res}.payload.v1.f0.value = ({inner_c} *)&({ptr}->value); }} else {{ {res}.tag = 0; }}"
                ));
                res
            }
            Op::UnlockSpinGuard => {
                self.line(&format!("zeo_spinlock_unlock({}.lock);", values[0]));
                String::new()
            }
            Op::IntoInnerSpinLock => self.temporary(ty, &format!("{}.value", values[0])),
            Op::Destroy => {
                self.line(&format!("zeo_mutex_destroy({});", values[0]));
                String::new()
            }
            Op::DestroyMutexValue => {
                self.line(&format!("zeo_mutex_destroy({}.lock);", values[0]));
                String::new()
            }
            Op::RwLock => self.temporary(ty, "zeo_rwlock_init()"),
            Op::RwLockValue => {
                let res = self.temporary(ty, "{0}");
                self.line(&format!(
                    "{res}.lock = zeo_rwlock_init(); {res}.value = {};",
                    values[0]
                ));
                res
            }
            Op::ReadLock => {
                self.line(&format!("zeo_rwlock_read_lock({});", values[0]));
                String::new()
            }
            Op::ReadLockValue => {
                let res = self.temporary(ty, "{0}");
                let ptr = &values[0];
                self.line(&format!(
                    "zeo_rwlock_read_lock(&({ptr}->lock)); {res}.lock = (zeo_rwlock *)&({ptr}->lock); {res}.value = &({ptr}->value);"
                ));
                res
            }
            Op::TryReadLock => {
                self.temporary(ty, &format!("zeo_rwlock_try_read_lock({})", values[0]))
            }
            Op::TryReadLockValue => {
                let res = self.temporary(ty, "{0}");
                let ptr = &values[0];
                self.line(&format!(
                    "if (zeo_rwlock_try_read_lock(&({ptr}->lock))) {{ {res}.tag = 1; {res}.payload.v1.f0.lock = (zeo_rwlock *)&({ptr}->lock); {res}.payload.v1.f0.value = &({ptr}->value); }} else {{ {res}.tag = 0; }}"
                ));
                res
            }
            Op::ReadUnlock => {
                self.line(&format!("zeo_rwlock_read_unlock({});", values[0]));
                String::new()
            }
            Op::UnlockRwReadGuard => {
                self.line(&format!("zeo_rwlock_read_unlock({}.lock);", values[0]));
                String::new()
            }
            Op::WriteLock => {
                self.line(&format!("zeo_rwlock_write_lock({});", values[0]));
                String::new()
            }
            Op::WriteLockValue => {
                let res = self.temporary(ty, "{0}");
                let inner_c = self.typed_lock_inner_c(args[0].ty);
                let ptr = &values[0];
                self.line(&format!(
                    "zeo_rwlock_write_lock(&({ptr}->lock)); {res}.lock = (zeo_rwlock *)&({ptr}->lock); {res}.value = ({inner_c} *)&({ptr}->value);"
                ));
                res
            }
            Op::TryWriteLock => {
                self.temporary(ty, &format!("zeo_rwlock_try_write_lock({})", values[0]))
            }
            Op::TryWriteLockValue => {
                let res = self.temporary(ty, "{0}");
                let inner_c = self.typed_lock_inner_c(args[0].ty);
                let ptr = &values[0];
                self.line(&format!(
                    "if (zeo_rwlock_try_write_lock(&({ptr}->lock))) {{ {res}.tag = 1; {res}.payload.v1.f0.lock = (zeo_rwlock *)&({ptr}->lock); {res}.payload.v1.f0.value = ({inner_c} *)&({ptr}->value); }} else {{ {res}.tag = 0; }}"
                ));
                res
            }
            Op::WriteUnlock => {
                self.line(&format!("zeo_rwlock_write_unlock({});", values[0]));
                String::new()
            }
            Op::UnlockRwWriteGuard => {
                self.line(&format!("zeo_rwlock_write_unlock({}.lock);", values[0]));
                String::new()
            }
            Op::IntoInnerRwLock => {
                let res = self.temporary(ty, &format!("{}.value", values[0]));
                self.line(&format!("zeo_rwlock_destroy({}.lock);", values[0]));
                res
            }
            Op::DestroyRwLock => {
                self.line(&format!("zeo_rwlock_destroy({});", values[0]));
                String::new()
            }
            Op::DestroyRwLockValue => {
                self.line(&format!("zeo_rwlock_destroy({}.lock);", values[0]));
                String::new()
            }
            Op::GuardGet | Op::GuardGetMut => self.temporary(ty, &format!("{}->value", values[0])),
            Op::Condvar => self.temporary(ty, "zeo_condvar_init()"),
            Op::CondWait => {
                self.line(&format!("zeo_condvar_wait({}, {});", values[0], values[1]));
                String::new()
            }
            Op::CondWaitGuard => {
                self.line(&format!(
                    "zeo_condvar_wait({}, {}->lock);",
                    values[0], values[1]
                ));
                String::new()
            }
            Op::CondWaitTimeout => self.temporary(
                ty,
                &format!(
                    "zeo_condvar_wait_timeout({}, {}, {})",
                    values[0], values[1], values[2]
                ),
            ),
            Op::CondWaitTimeoutGuard => self.temporary(
                ty,
                &format!(
                    "zeo_condvar_wait_timeout({}, {}->lock, {})",
                    values[0], values[1], values[2]
                ),
            ),
            Op::CondSignal => {
                self.line(&format!("zeo_condvar_signal({});", values[0]));
                String::new()
            }
            Op::CondBroadcast => {
                self.line(&format!("zeo_condvar_broadcast({});", values[0]));
                String::new()
            }
            Op::DestroyCondvar => {
                self.line(&format!("zeo_condvar_destroy({});", values[0]));
                String::new()
            }
            Op::Arc => {
                let res = self.temporary(ty, "{0}");
                let blk = format!("{}_block", c_type(ty));
                self.line(&format!(
                    "{{ {blk} *zeo_blk = ({blk} *)malloc(sizeof({blk})); if (zeo_blk == NULL) zeo_sync_abort(); zeo_atomic_usize_store(&zeo_blk->count, 1, 0); zeo_blk->value = {}; {res}.block = zeo_blk; }}",
                    values[0]
                ));
                res
            }
            Op::TryArc => {
                let res = self.temporary(ty, "{0}");
                let arc_ty = self.program.types.result_parts(ty).unwrap().0;
                let blk = format!("{}_block", c_type(arc_ty));
                self.line(&format!(
                    "{{ {blk} *zeo_blk = ({blk} *)malloc(sizeof({blk})); if (zeo_blk == NULL) {{ {res}.tag = 1; {res}.payload.v1.f0 = {}; }} else {{ zeo_atomic_usize_store(&zeo_blk->count, 1, 0); zeo_blk->value = {}; {res}.tag = 0; {res}.payload.v0.f0.block = zeo_blk; }} }}",
                    values[0], values[0]
                ));
                res
            }
            Op::ArcClone => {
                let res = self.temporary(ty, "{0}");
                let ptr = &values[0];
                self.line(&format!(
                    "{{ uintptr_t zeo_prev = zeo_atomic_usize_wrapping_fetch_add(&({ptr}->block->count), 1, 0); if (zeo_prev == 0 || zeo_prev == UINTPTR_MAX) zeo_sync_abort(); {res}.block = {ptr}->block; }}"
                ));
                res
            }
            Op::ArcGet => self.temporary(ty, &format!("&({}->block->value)", values[0])),
            Op::ArcCount => self.temporary(
                ty,
                &format!("zeo_atomic_usize_load(&({}->block->count), 1)", values[0]),
            ),
            Op::ArcRelease => {
                let res = self.temporary(ty, "{0}");
                let arc = &values[0];
                self.line(&format!(
                    "{{ uintptr_t zeo_prev = zeo_atomic_usize_wrapping_fetch_add(&({arc}.block->count), (uintptr_t)-1, 3); if (zeo_prev == 0) zeo_sync_abort(); if (zeo_prev == 1) {{ {res}.tag = 1; {res}.payload.v1.f0 = {arc}.block->value; free({arc}.block); }} else {{ {res}.tag = 0; }} }}"
                ));
                res
            }
            Op::ArcDrop => {
                let arc = &values[0];
                self.line(&format!(
                    "{{ uintptr_t zeo_prev = zeo_atomic_usize_wrapping_fetch_add(&({arc}.block->count), (uintptr_t)-1, 3); if (zeo_prev == 0) zeo_sync_abort(); if (zeo_prev == 1) {{ free({arc}.block); }} }}"
                ));
                String::new()
            }
            Op::SpawnThread => self.temporary(
                ty,
                &format!("zeo_thread_spawn({}, {})", values[0], values[1]),
            ),
            Op::JoinThread => self.temporary(ty, &format!("zeo_thread_join({})", values[0])),
            Op::SpawnClosure { function, .. } => {
                let res = self.temporary(ty, "{0}");
                let prefix = thread_entry_prefix(function, args[0].ty, ty);
                self.line(&format!(
                    "{{ {prefix}_ctx *zeo_ctx = ({prefix}_ctx *)malloc(sizeof({prefix}_ctx)); if (zeo_ctx == NULL) zeo_sync_abort(); zeo_ctx->env = {}; {res}.slot = &zeo_ctx->slot; {res}.ctx = zeo_ctx; {res}.handle = zeo_thread_spawn({prefix}_fn, (uint8_t *)zeo_ctx); }}",
                    values[0]
                ));
                res
            }
            Op::JoinClosure => {
                self.line(&format!("zeo_thread_join({}.handle);", values[0]));
                if ty == Type::Void {
                    self.line(&format!("free({}.ctx);", values[0]));
                    String::new()
                } else {
                    let res = self.temporary(ty, &format!("{}.slot->value", values[0]));
                    self.line(&format!("free({}.ctx);", values[0]));
                    res
                }
            }
        }
    }
}

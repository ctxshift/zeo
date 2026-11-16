use super::*;
use crate::sync::Operation as Op;

impl Emitter<'_> {
    pub(super) fn sync_operation(&mut self, op: Op, args: &[Expression], ty: Type) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        match op {
            Op::Mutex => self.temporary(ty, "zeo_mutex_init()"),
            Op::Lock => {
                self.line(&format!("zeo_mutex_lock({});", values[0]));
                String::new()
            }
            Op::Unlock => {
                self.line(&format!("zeo_mutex_unlock({});", values[0]));
                String::new()
            }
            Op::Destroy => {
                self.line(&format!("zeo_mutex_destroy({});", values[0]));
                String::new()
            }
            Op::RwLock => self.temporary(ty, "zeo_rwlock_init()"),
            Op::ReadLock => {
                self.line(&format!("zeo_rwlock_read_lock({});", values[0]));
                String::new()
            }
            Op::ReadUnlock => {
                self.line(&format!("zeo_rwlock_read_unlock({});", values[0]));
                String::new()
            }
            Op::WriteLock => {
                self.line(&format!("zeo_rwlock_write_lock({});", values[0]));
                String::new()
            }
            Op::WriteUnlock => {
                self.line(&format!("zeo_rwlock_write_unlock({});", values[0]));
                String::new()
            }
            Op::DestroyRwLock => {
                self.line(&format!("zeo_rwlock_destroy({});", values[0]));
                String::new()
            }
            Op::Condvar => self.temporary(ty, "zeo_condvar_init()"),
            Op::CondWait => {
                self.line(&format!("zeo_condvar_wait({}, {});", values[0], values[1]));
                String::new()
            }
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
            Op::SpawnThread => self.temporary(
                ty,
                &format!("zeo_thread_spawn({}, {})", values[0], values[1]),
            ),
            Op::JoinThread => self.temporary(ty, &format!("zeo_thread_join({})", values[0])),
        }
    }
}

//! Freestanding Wasm lowering for `SpinLock<T>` and linear `SpinGuard<T>`.
use super::{E, Expression, I, Lowerer, Type, ValType, memory, visit};
use crate::sync::{Kind, Operation as Op};
use wasm_encoder::{BlockType, MemArg};

fn spinlock_memarg() -> MemArg {
    MemArg {
        align: 2,
        ..memory::memarg(0)
    }
}

impl Lowerer<'_> {
    fn spinlock_inner(&self, ty: Type) -> Result<Type, String> {
        let Some((inner_ref, _)) = self.types.reference_parts(ty) else {
            return Err("direct-wasm expected a reference to SpinLock or SpinGuard".into());
        };
        let Some(kind) = self.types.sync_kind(inner_ref) else {
            return Err("direct-wasm expected SpinLock or SpinGuard".into());
        };
        match kind {
            Kind::SpinLock(inner) | Kind::SpinGuard(inner) => Ok(inner),
            _ => Err("direct-wasm does not support OS synchronization primitives".into()),
        }
    }

    // Keep SpinGuard<T> in a Wasm local register without spilling it to the
    // shadow stack when borrowed only for direct guard_get / guard_get_mut.
    fn guard_lock_address(&mut self, arg: &Expression) -> Result<(), String> {
        let target = visit::without_reference(arg);
        match &target.kind {
            E::Borrow(inner) => {
                if let E::Local(id) = visit::without_reference(inner).kind {
                    let slot = self.slot(id)?;
                    self.push(I::LocalGet(slot));
                    return Ok(());
                }
            }
            E::Local(id) => {
                if let Some(&slot) = self.scalar_references.get(id) {
                    self.push(I::LocalGet(slot));
                    return Ok(());
                }
            }
            _ => {}
        }
        self.expr(arg)?;
        self.push(self.arch.ptr_load(memory::memarg(0)));
        Ok(())
    }

    pub(super) fn sync(&mut self, op: Op, args: &[Expression], ty: Type) -> Result<(), String> {
        let mem = spinlock_memarg();
        match op {
            Op::SpinLock => {
                let offset = self.reserve(ty)?;
                self.frame_address(offset)?;
                self.push(I::I32Const(0));
                self.push(I::I32Store(mem));
                let val_offset = memory::spinlock_value_offset(self.arch, self.types, args[0].ty)?;
                let align = memory::storage_layout(self.arch, self.types, ty)?.align;
                let access = self.frame_access(
                    super::frame::frame_offset(offset, val_offset)?,
                    args[0].ty,
                    align,
                )?;
                self.expr(&args[0])?;
                self.store_at(args[0].ty, access)?;
                self.frame_address(offset)
            }
            Op::LockSpin => {
                let _ = self.spinlock_inner(args[0].ty)?;
                let lock_ptr = self.save(&args[0], self.arch.ptr_val_type())?;
                if self.emit_atomics {
                    self.push(I::Loop(BlockType::Empty));
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I32Const(0));
                    self.push(I::I32Const(1));
                    self.push(I::I32AtomicRmwCmpxchg(mem));
                    self.push(I::If(BlockType::Empty));
                    self.push(I::Loop(BlockType::Empty));
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I32AtomicLoad(mem));
                    self.push(I::BrIf(0));
                    self.push(I::End);
                    self.push(I::Br(1));
                    self.push(I::End);
                    self.push(I::End);
                } else {
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I32Load(mem));
                    self.trap_if();
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I32Const(1));
                    self.push(I::I32Store(mem));
                }
                self.push(I::LocalGet(lock_ptr));
                Ok(())
            }
            Op::TryLockSpin => {
                let _ = self.spinlock_inner(args[0].ty)?;
                let lock_ptr = self.save(&args[0], self.arch.ptr_val_type())?;
                let acquired = self.temp(ValType::I32)?;
                if self.emit_atomics {
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I32Const(0));
                    self.push(I::I32Const(1));
                    self.push(I::I32AtomicRmwCmpxchg(mem));
                    self.push(I::I32Eqz);
                    self.push(I::LocalSet(acquired));
                } else {
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I32Load(mem));
                    self.push(I::I32Eqz);
                    self.push(I::LocalTee(acquired));
                    self.push(I::If(BlockType::Empty));
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I32Const(1));
                    self.push(I::I32Store(mem));
                    self.push(I::End);
                }
                if super::super::packed_variant(self.arch, self.types, ty) {
                    self.push(I::LocalGet(acquired));
                    self.push(I::If(BlockType::Result(ValType::I64)));
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::I64ExtendI32U);
                    self.push(I::I64Const(1 << 32));
                    self.push(I::I64Or);
                    self.push(I::Else);
                    self.push(I::I64Const(0));
                    self.push(I::End);
                } else {
                    let out = self.reserve(ty)?;
                    self.frame_address(out)?;
                    self.push(I::LocalGet(acquired));
                    self.push(I::I32Store(memory::memarg(0)));
                    let offset = memory::variant_payload_offset(self.arch, self.types, ty)?;
                    self.frame_address_with_offset(out, offset)?;
                    self.push(I::LocalGet(acquired));
                    self.push(I::If(BlockType::Result(self.arch.ptr_val_type())));
                    self.push(I::LocalGet(lock_ptr));
                    self.push(I::Else);
                    self.push(self.arch.ptr_const(0u32));
                    self.push(I::End);
                    self.push(
                        self.arch
                            .ptr_store(memory::aligned_memarg(0, u64::from(self.arch.ptr_bytes()))),
                    );
                    self.frame_address(out)?;
                }
                Ok(())
            }
            Op::UnlockSpinGuard => {
                self.expr(&args[0])?;
                self.push(I::I32Const(0));
                if self.emit_atomics {
                    self.push(I::I32AtomicStore(mem));
                } else {
                    self.push(I::I32Store(mem));
                }
                Ok(())
            }
            Op::GuardGet | Op::GuardGetMut => {
                let inner = self.spinlock_inner(args[0].ty)?;
                let val_offset = memory::spinlock_value_offset(self.arch, self.types, inner)?;
                self.guard_lock_address(&args[0])?;
                if val_offset != 0 {
                    self.push(self.arch.ptr_const(val_offset));
                    self.push(self.arch.ptr_add());
                }
                Ok(())
            }
            Op::IntoInnerSpinLock => {
                if !matches!(self.types.sync_kind(args[0].ty), Some(Kind::SpinLock(_))) {
                    return Err("direct-wasm does not support OS synchronization primitives".into());
                }
                let lock_ptr = self.save(&args[0], self.arch.ptr_val_type())?;
                let val_offset = memory::spinlock_value_offset(self.arch, self.types, ty)?;
                if memory::by_address(self.arch, self.types, ty) {
                    let out = self.reserve(ty)?;
                    self.frame_address(out)?;
                    self.push(I::LocalGet(lock_ptr));
                    if val_offset != 0 {
                        self.push(self.arch.ptr_const(val_offset));
                        self.push(self.arch.ptr_add());
                    }
                    self.store_value(ty)?;
                    self.frame_address(out)
                } else if ty == Type::Void {
                    Ok(())
                } else {
                    self.push(I::LocalGet(lock_ptr));
                    if val_offset != 0 {
                        self.push(self.arch.ptr_const(val_offset));
                        self.push(self.arch.ptr_add());
                    }
                    self.load_value(ty)
                }
            }
            _ => Err("direct-wasm does not support OS synchronization primitives".into()),
        }
    }
}

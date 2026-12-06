//! Scalar interior mutability for freestanding Wasm.
use super::{E, Expression, I, Lowerer, Type, ValType, layout, memory};
use crate::interior::{Kind, Operation as Op};
use wasm_encoder::{BlockType, MemArg};

impl Lowerer<'_> {
    pub(super) fn interior(&mut self, op: Op, args: &[Expression], ty: Type) -> Result<(), String> {
        let kind = match op {
            Op::Create(k) | Op::Load(k) | Op::Store(k) => k,
            Op::WrappingFetchAdd(k) | Op::CompareExchange { kind: k, .. } => Kind::Atomic(k),
        };
        let scalar = kind.value_type(self.arch.ptr_bits());
        let repr =
            layout(self.arch, self.types, scalar)?.ok_or("expected scalar interior value")?;
        if matches!(op, Op::Create(_)) {
            let offset = self.reserve(ty)?;
            self.frame_address(offset)?;
            self.expr(&args[0])?;
            self.store_value(scalar)?;
            return self.frame_address(offset);
        }
        let address = self.save(&args[0], self.arch.ptr_val_type())?;
        let operands = match op {
            Op::Load(_) => 0,
            Op::Store(_) | Op::WrappingFetchAdd(_) => 1,
            Op::CompareExchange { .. } => 2,
            Op::Create(_) => unreachable!(),
        };
        let mut values = Vec::with_capacity(operands);
        for arg in &args[1..=operands] {
            values.push(self.save(arg, repr)?);
        }
        // Ordering expressions can have side effects even without thread synchronization.
        for order in &args[1 + operands..] {
            if !matches!(order.kind, E::Variant(_, None)) {
                self.expr(order)?;
                self.push(I::Drop);
            }
        }
        self.push(I::LocalGet(address));
        let wide = repr == ValType::I64;
        let byte = scalar == Type::Bool;
        let atomic = self.emit_atomics && kind.is_atomic();
        if atomic {
            for &value in &values {
                self.push(I::LocalGet(value));
            }
            let arg = MemArg {
                align: if wide {
                    3
                } else if byte {
                    0
                } else {
                    2
                },
                ..memory::memarg(0)
            };
            self.push(match (op, wide, byte) {
                (Op::Load(_), false, true) => I::I32AtomicLoad8U(arg),
                (Op::Load(_), false, false) => I::I32AtomicLoad(arg),
                (Op::Load(_), true, false) => I::I64AtomicLoad(arg),
                (Op::Store(_), false, true) => I::I32AtomicStore8(arg),
                (Op::Store(_), false, false) => I::I32AtomicStore(arg),
                (Op::Store(_), true, false) => I::I64AtomicStore(arg),
                (Op::WrappingFetchAdd(_), false, false) => I::I32AtomicRmwAdd(arg),
                (Op::WrappingFetchAdd(_), true, false) => I::I64AtomicRmwAdd(arg),
                (Op::CompareExchange { .. }, false, true) => I::I32AtomicRmw8CmpxchgU(arg),
                (Op::CompareExchange { .. }, false, false) => I::I32AtomicRmwCmpxchg(arg),
                (Op::CompareExchange { .. }, true, false) => I::I64AtomicRmwCmpxchg(arg),
                _ => return Err("unsupported direct-wasm atomic operation width".into()),
            });
            if matches!(op, Op::Load(_)) {
                if byte {
                    self.normalize_bool();
                }
                return Ok(());
            }
            if !matches!(op, Op::CompareExchange { .. }) {
                return Ok(());
            }
        } else {
            if matches!(op, Op::Store(_)) {
                self.push(I::LocalGet(values[0]));
                return self.store_value(scalar);
            }
            self.load_value(scalar)?;
            if matches!(op, Op::Load(_)) {
                return Ok(());
            }
        }
        let old = self.temp(repr)?;
        self.push(I::LocalSet(old));
        if matches!(op, Op::WrappingFetchAdd(_)) {
            if byte {
                return Err("unsupported wrapping_fetch_add on AtomicBool".into());
            }
            self.push(I::LocalGet(address));
            self.push(I::LocalGet(old));
            self.push(I::LocalGet(values[0]));
            self.push(if wide { I::I64Add } else { I::I32Add });
            self.store_value(scalar)?;
            self.push(I::LocalGet(old));
            return Ok(());
        }
        self.push(I::LocalGet(old));
        self.push(I::LocalGet(values[0]));
        self.push(if wide { I::I64Ne } else { I::I32Ne });
        let tag = self.temp(ValType::I32)?;
        self.push(I::LocalSet(tag));
        if !atomic {
            self.push(I::LocalGet(tag));
            self.push(I::I32Eqz);
            self.push(I::If(BlockType::Empty));
            self.push(I::LocalGet(address));
            self.push(I::LocalGet(values[1]));
            self.store_value(scalar)?;
            self.push(I::End);
        }
        if byte {
            self.push(I::LocalGet(old));
            self.normalize_bool();
            self.push(I::LocalSet(old));
        }
        if super::super::packed_variant(self.arch, self.types, ty) {
            self.push(I::LocalGet(tag));
            self.push(I::I64ExtendI32U);
            self.push(I::I64Const(32));
            self.push(I::I64Shl);
            self.push(I::LocalGet(old));
            self.push(I::I64ExtendI32U);
            self.push(I::I64Or);
        } else {
            let offset = self.reserve(ty)?;
            self.frame_address(offset)?;
            self.push(I::LocalGet(tag));
            self.push(I::I32Store(memory::memarg(0)));
            self.frame_address_with_offset(
                offset,
                memory::variant_payload_offset(self.arch, self.types, ty)?,
            )?;
            self.push(I::LocalGet(old));
            self.store_value(scalar)?;
            self.frame_address(offset)?;
        }
        Ok(())
    }
}

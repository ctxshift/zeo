//! Scalar interior mutability on the single-threaded freestanding target.
use super::{E, Expression, I, Lowerer, Type, ValType, layout, memory};
use crate::interior::{Kind, Operation as Op};
use wasm_encoder::BlockType;

impl Lowerer<'_> {
    pub(super) fn interior(&mut self, op: Op, args: &[Expression], ty: Type) -> Result<(), String> {
        let kind = match op {
            Op::Create(k) | Op::Load(k) | Op::Store(k) => k,
            Op::WrappingFetchAdd(k) | Op::CompareExchange { kind: k, .. } => Kind::Atomic(k),
        };
        let scalar = kind.value_type(32);
        let repr = layout(self.types, scalar)?.ok_or("expected scalar interior value")?;
        if matches!(op, Op::Create(_)) {
            let offset = self.reserve(ty)?;
            self.frame_address(offset)?;
            self.expr(&args[0])?;
            self.store_value(scalar)?;
            return self.frame_address(offset);
        }
        let address = self.save(&args[0], ValType::I32)?;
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
        if matches!(op, Op::Store(_)) {
            self.push(I::LocalGet(values[0]));
            return self.store_value(scalar);
        }
        self.load_value(scalar)?;
        if matches!(op, Op::Load(_)) {
            return Ok(());
        }
        let old = self.temp(repr)?;
        self.push(I::LocalSet(old));
        if matches!(op, Op::WrappingFetchAdd(_)) {
            self.push(I::LocalGet(address));
            self.push(I::LocalGet(old));
            self.push(I::LocalGet(values[0]));
            self.push(if repr == ValType::I64 {
                I::I64Add
            } else {
                I::I32Add
            });
            self.store_value(scalar)?;
            self.push(I::LocalGet(old));
            return Ok(());
        }
        self.push(I::LocalGet(old));
        self.push(I::LocalGet(values[0]));
        self.push(if repr == ValType::I64 {
            I::I64Ne
        } else {
            I::I32Ne
        });
        let tag = self.temp(ValType::I32)?;
        self.push(I::LocalTee(tag));
        self.push(I::I32Eqz);
        self.push(I::If(BlockType::Empty));
        self.push(I::LocalGet(address));
        self.push(I::LocalGet(values[1]));
        self.store_value(scalar)?;
        self.push(I::End);
        if super::super::packed_variant(self.types, ty) {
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
            self.frame_address(
                offset
                    .checked_add(memory::variant_payload_offset(self.types, ty)?)
                    .ok_or("direct-wasm compare-exchange result offset overflow")?,
            )?;
            self.push(I::LocalGet(old));
            self.store_value(scalar)?;
            self.frame_address(offset)?;
        }
        Ok(())
    }
}

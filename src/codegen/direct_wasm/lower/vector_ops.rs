//! Operations on live elements in a wasm32 `VectorStorage` descriptor.
use super::memory::vector::{CAPACITY, DATA, LENGTH};
use super::memory::{memarg, slot_payload_offset, storage_layout, variant_payload_offset};
use super::{Expression, I, Lowerer, Type, ValType};
use crate::memory::objects::VectorOperation as Op;
use wasm_encoder::BlockType::Empty;

impl Lowerer<'_> {
    fn vector_field(&mut self, vec: u32, offset: u64) {
        self.push(I::LocalGet(vec));
        self.push(I::I32Load(memarg(offset)));
    }

    fn slot_addr(&mut self, vec: u32, index: u32, element: Type) -> Result<(), String> {
        let stride = storage_layout(self.types, self.types.object_storage(element))?.size;
        self.vector_field(vec, DATA);
        self.push(I::LocalGet(index));
        self.push(I::I32Const(stride.cast_signed()));
        self.push(I::I32Mul);
        self.push(I::I32Add);
        Ok(())
    }

    fn value_addr(&mut self, slot: u32, element: Type) -> Result<(), String> {
        self.push(I::LocalGet(slot));
        self.push(I::I32Const(
            slot_payload_offset(self.types, element)?.cast_signed(),
        ));
        self.push(I::I32Add);
        Ok(())
    }

    fn vacate(&mut self, slot: u32, element: Type) -> Result<(), String> {
        self.push(I::LocalGet(slot));
        self.push(I::I32Const(0));
        self.push(I::I32Store8(memarg(0)));
        self.push(I::LocalGet(slot));
        self.push(I::I32Const(0));
        self.push(I::I32Store8(memarg(u64::from(slot_payload_offset(
            self.types, element,
        )?))));
        Ok(())
    }

    // Push and pop both start with a fieldless tag zero. The other branch
    // installs tag one and stores the rejected item or the popped item.
    fn vector_result(&mut self, ty: Type) -> Result<(u32, u32), String> {
        let result = self.reserve(ty)?;
        self.frame_address(result)?;
        self.push(I::I64Const(0));
        self.push(I::I64Store(memarg(0)));
        let payload = result
            .checked_add(variant_payload_offset(self.types, ty)?)
            .ok_or("direct-wasm vector result exceeds wasm32")?;
        Ok((result, payload))
    }

    pub(super) fn vector_contents(
        &mut self,
        op: Op,
        args: &[Expression],
        ty: Type,
    ) -> Result<(), String> {
        let vec = self.save(&args[0], ValType::I32)?;
        match op {
            Op::Length => self.vector_field(vec, LENGTH),
            Op::Capacity => self.vector_field(vec, CAPACITY),
            Op::Get { element, .. } => {
                let i = self.save(&args[1], ValType::I32)?;
                if self.checks {
                    self.push(I::LocalGet(i));
                    self.vector_field(vec, LENGTH);
                    self.push(I::I32GeU);
                    self.trap_if();
                }
                self.slot_addr(vec, i, element)?;
                self.push(I::I32Const(
                    slot_payload_offset(self.types, element)?.cast_signed(),
                ));
                self.push(I::I32Add);
            }
            Op::Push(element) => {
                let item = self.snapshot(&args[1])?;
                let (result, payload) = self.vector_result(ty)?;
                self.vector_field(vec, LENGTH);
                let len = self.temp(ValType::I32)?;
                self.push(I::LocalTee(len));
                self.vector_field(vec, CAPACITY);
                self.push(I::I32Eq);
                self.push(I::If(Empty));
                self.set_vector_result_tag(result, 1)?;
                self.frame_address(payload)?;
                self.push(I::LocalGet(item));
                self.store_value(element)?;
                self.push(I::Else);
                self.slot_addr(vec, len, element)?;
                let slot = self.temp(ValType::I32)?;
                self.push(I::LocalSet(slot));
                self.value_addr(slot, element)?;
                self.push(I::LocalGet(item));
                self.store_value(element)?;
                self.push(I::LocalGet(slot));
                self.push(I::I32Const(1));
                self.push(I::I32Store8(memarg(0)));
                self.push(I::LocalGet(vec));
                self.push(I::LocalGet(len));
                self.push(I::I32Const(1));
                self.push(I::I32Add);
                self.push(I::I32Store(memarg(LENGTH)));
                self.push(I::End);
                self.frame_address(result)?;
                self.load_value(ty)?;
            }
            Op::Pop(element) => {
                let (result, payload) = self.vector_result(ty)?;
                self.vector_field(vec, LENGTH);
                let len = self.temp(ValType::I32)?;
                self.push(I::LocalTee(len));
                self.push(I::If(Empty));
                self.set_vector_result_tag(result, 1)?;
                self.push(I::LocalGet(vec));
                self.push(I::LocalGet(len));
                self.push(I::I32Const(1));
                self.push(I::I32Sub);
                self.push(I::LocalTee(len));
                self.push(I::I32Store(memarg(LENGTH)));
                self.slot_addr(vec, len, element)?;
                let slot = self.temp(ValType::I32)?;
                self.push(I::LocalSet(slot));
                self.frame_address(payload)?;
                self.value_addr(slot, element)?;
                self.load_value(element)?;
                self.store_value(element)?;
                self.vacate(slot, element)?;
                self.push(I::End);
                self.frame_address(result)?;
                self.load_value(ty)?;
            }
            Op::Clear | Op::CopyToRaw(_) => {
                let (element, dest) = if let Op::CopyToRaw(element) = op {
                    (element, Some(self.save(&args[1], ValType::I32)?))
                } else {
                    let (vector, _) = self
                        .types
                        .reference_parts(args[0].ty)
                        .ok_or("expected vector reference")?;
                    (
                        self.types
                            .object_parts(vector)
                            .ok_or("expected typed vector")?
                            .1,
                        None,
                    )
                };
                let i = self.temp(ValType::I32)?;
                self.push(I::I32Const(0));
                self.push(I::LocalSet(i));
                self.push(I::Block(Empty));
                self.push(I::Loop(Empty));
                self.push(I::LocalGet(i));
                self.vector_field(vec, LENGTH);
                self.push(I::I32GeU);
                self.push(I::BrIf(1));
                self.slot_addr(vec, i, element)?;
                let slot = self.temp(ValType::I32)?;
                self.push(I::LocalSet(slot));
                if let Some(dest) = dest {
                    self.push(I::LocalGet(dest));
                    self.push(I::LocalGet(i));
                    self.push(I::I32Const(
                        storage_layout(self.types, element)?.size.cast_signed(),
                    ));
                    self.push(I::I32Mul);
                    self.push(I::I32Add);
                    self.value_addr(slot, element)?;
                    self.load_value(element)?;
                    self.store_value(element)?;
                } else {
                    self.vacate(slot, element)?;
                }
                self.push(I::LocalGet(i));
                self.push(I::I32Const(1));
                self.push(I::I32Add);
                self.push(I::LocalSet(i));
                self.push(I::Br(0));
                self.push(I::End);
                self.push(I::End);
                if dest.is_none() {
                    self.push(I::LocalGet(vec));
                    self.push(I::I32Const(0));
                    self.push(I::I32Store(memarg(LENGTH)));
                }
            }
            _ => return Err("unexpected direct-wasm vector content operation".into()),
        }
        Ok(())
    }
}

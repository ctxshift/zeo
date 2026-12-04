//! Construct, grow and release Wasm vector slot storage.
use super::super::{HEAP_ALLOC, HEAP_FREE, HEAP_RESIZE_IN_PLACE};
use super::memory::vector::{CAPACITY, DATA, HEAP, LENGTH};
use super::memory::{layout_size, memarg, storage_layout, variant_payload_offset};
use super::{Expression, I, Lowerer, Type};
use wasm_encoder::BlockType::Empty;

impl Lowerer<'_> {
    pub(super) fn vector_fixed(
        &mut self,
        length: usize,
        args: &[Expression],
        ty: Type,
    ) -> Result<(), String> {
        let output = self.zeroed_frame_value(ty)?;
        self.frame_address(output)?;
        self.expr(&args[0])?;
        if length == 0 {
            self.push(I::Drop);
            self.push(self.arch.ptr_const(0u32));
        }
        self.push(self.arch.ptr_store(self.word(DATA)));
        self.frame_address(output)?;
        self.push(self.arch.ptr_const(layout_size(self.arch, length as u64)?));
        self.push(self.arch.ptr_store(self.word(CAPACITY)));
        self.frame_address(output)
    }

    fn heap_slot_stride(&self, element: Type) -> Result<u64, String> {
        let slot = storage_layout(self.arch, self.types, self.types.object_storage(element))?;
        if slot.align > 16 {
            return Err("direct-wasm heap vector slot alignment exceeds 16 bytes".into());
        }
        Ok(slot.size)
    }

    // Inside a failure block, exit before a capacity-to-byte-count product can wrap.
    fn vector_capacity_guard(&mut self, capacity: u32, stride: u64) {
        self.push(I::LocalGet(capacity));
        self.push(
            self.arch
                .ptr_const((u64::MAX >> (64 - self.arch.ptr_bits())) / stride),
        );
        self.push(self.arch.ptr_gt_u());
        self.push(I::BrIf(0));
    }

    fn vector_byte_count(&mut self, capacity: u32, stride: u64) {
        self.push(I::LocalGet(capacity));
        self.push(self.arch.ptr_const(stride));
        self.push(self.arch.ptr_mul());
    }

    pub(super) fn set_vector_result_tag(&mut self, output: u32, tag: i32) -> Result<(), String> {
        self.frame_address(output)?;
        self.push(I::I32Const(tag));
        self.push(I::I32Store(memarg(0)));
        Ok(())
    }

    pub(super) fn vector_heap(
        &mut self,
        element: Type,
        args: &[Expression],
        ty: Type,
    ) -> Result<(), String> {
        let stride = self.heap_slot_stride(element)?;
        self.expr(&args[0])?;
        self.push(I::Drop);
        let capacity = self.save(&args[1], self.arch.ptr_val_type())?;
        let output = self.zeroed_frame_value(ty)?;
        let descriptor =
            super::frame::frame_offset(output, variant_payload_offset(self.arch, self.types, ty)?)?;
        self.set_vector_result_tag(output, 1)?;
        self.push(I::Block(Empty));
        self.vector_capacity_guard(capacity, stride);
        // Like the C backend, reserve one slot even for zero initial capacity.
        self.vector_byte_count(capacity, stride);
        self.push(self.arch.ptr_const(stride));
        self.push(I::LocalGet(capacity));
        self.push(self.arch.ptr_eqz());
        self.push(I::I32Eqz);
        self.push(I::Select);
        let bytes = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalTee(bytes));
        self.push(I::Call(HEAP_ALLOC));
        let data = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalTee(data));
        self.push(self.arch.ptr_eqz());
        self.push(I::BrIf(0));
        self.push(I::LocalGet(data));
        self.push(I::I32Const(0));
        self.push(I::LocalGet(bytes));
        self.push(I::MemoryFill(0));
        self.frame_address(descriptor)?;
        self.push(I::LocalGet(data));
        self.push(self.arch.ptr_store(self.word(DATA)));
        self.frame_address(descriptor)?;
        self.push(I::LocalGet(capacity));
        self.push(self.arch.ptr_store(self.word(CAPACITY)));
        self.frame_address(descriptor)?;
        self.push(I::I32Const(1));
        self.push(I::I32Store8(self.word(HEAP)));
        self.set_vector_result_tag(output, 0)?;
        self.push(I::End);
        self.frame_address(output)
    }

    pub(super) fn vector_grow(&mut self, args: &[Expression], ty: Type) -> Result<(), String> {
        let (vec_ty, _) = self
            .types
            .reference_parts(args[0].ty)
            .ok_or("expected vector reference")?;
        let (_, element) = self.types.object_parts(vec_ty).ok_or("expected vector")?;
        let stride =
            storage_layout(self.arch, self.types, self.types.object_storage(element))?.size;
        let vector = self.save(&args[0], self.arch.ptr_val_type())?;
        let capacity = self.save(&args[1], self.arch.ptr_val_type())?;
        let output = self.zeroed_frame_value(ty)?;
        self.push(I::Block(Empty));
        self.push(I::LocalGet(vector));
        self.push(self.arch.ptr_load(self.word(CAPACITY)));
        let old_capacity = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalTee(old_capacity));
        self.push(I::LocalGet(capacity));
        self.push(self.arch.ptr_ge_u());
        self.push(I::BrIf(0));
        self.set_vector_result_tag(output, 1)?;
        self.push(I::LocalGet(vector));
        self.push(I::I32Load8U(self.word(HEAP)));
        self.push(I::I32Eqz);
        self.push(I::BrIf(0));
        self.vector_capacity_guard(capacity, stride);
        self.vector_byte_count(capacity, stride);
        let bytes = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalSet(bytes));
        self.vector_byte_count(old_capacity, stride);
        let old_bytes = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalSet(old_bytes));
        self.push(I::LocalGet(vector));
        self.push(self.arch.ptr_load(self.word(DATA)));
        let data = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalTee(data));
        self.push(I::LocalGet(bytes));
        self.push(I::Call(HEAP_RESIZE_IN_PLACE));
        self.push(I::I32Eqz);
        self.push(I::If(Empty));
        self.push(I::LocalGet(bytes));
        self.push(I::Call(HEAP_ALLOC));
        let replacement = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalTee(replacement));
        self.push(self.arch.ptr_eqz());
        self.push(I::BrIf(1));
        self.push(I::LocalGet(replacement));
        self.push(I::LocalGet(data));
        self.push(I::LocalGet(old_bytes));
        self.push(I::MemoryCopy {
            src_mem: 0,
            dst_mem: 0,
        });
        self.push(I::LocalGet(data));
        self.push(I::Call(HEAP_FREE));
        self.push(I::LocalGet(vector));
        self.push(I::LocalGet(replacement));
        self.push(I::LocalTee(data));
        self.push(self.arch.ptr_store(self.word(DATA)));
        self.push(I::End);
        self.push(I::LocalGet(data));
        self.push(I::LocalGet(old_bytes));
        self.push(self.arch.ptr_add());
        self.push(I::I32Const(0));
        self.push(I::LocalGet(bytes));
        self.push(I::LocalGet(old_bytes));
        self.push(self.arch.ptr_sub());
        self.push(I::MemoryFill(0));
        self.push(I::LocalGet(vector));
        self.push(I::LocalGet(capacity));
        self.push(self.arch.ptr_store(self.word(CAPACITY)));
        self.set_vector_result_tag(output, 0)?;
        self.push(I::End);
        self.frame_address(output)
    }

    pub(super) fn vector_end(&mut self, value: &Expression) -> Result<(), String> {
        let vector = self.save(value, self.arch.ptr_val_type())?;
        self.push(I::LocalGet(vector));
        self.push(self.arch.ptr_load(self.word(LENGTH)));
        self.push(self.arch.ptr_eqz());
        self.push(I::I32Eqz);
        self.trap_if();
        self.push(I::LocalGet(vector));
        self.push(I::I32Load8U(self.word(HEAP)));
        self.push(I::If(Empty));
        self.push(I::LocalGet(vector));
        self.push(self.arch.ptr_load(self.word(DATA)));
        self.push(I::Call(HEAP_FREE));
        self.push(I::End);
        Ok(())
    }
}

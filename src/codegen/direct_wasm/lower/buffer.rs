//! Buffers share the Wasm C layout: allocator pointer, data pointer and byte length.
use super::super::{HEAP_ALLOC, HEAP_FREE, HEAP_RESIZE_IN_PLACE};
use super::memory::{memarg, variant_payload_offset};
use super::{Expression, I, Lowerer, Type};
use wasm_encoder::BlockType::Empty;

impl Lowerer<'_> {
    pub(super) fn heap_buffer(
        &mut self,
        args: &[Expression],
        ty: Type,
        panic: bool,
    ) -> Result<(), String> {
        self.expr(&args[0])?;
        self.push(I::Drop);
        let length = self.save(&args[1], self.arch.ptr_val_type())?;
        let fill = self.save(&args[2], wasm_encoder::ValType::I32)?;
        let output = self.zeroed_frame_value(ty)?;
        let buffer = if panic {
            output
        } else {
            super::frame::frame_offset(output, variant_payload_offset(self.arch, self.types, ty)?)?
        };
        self.push(I::LocalGet(length));
        self.push(I::Call(HEAP_ALLOC));
        let data = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalTee(data));
        self.push(self.arch.ptr_eqz());
        self.push(I::If(Empty));
        if panic {
            self.push(I::Unreachable);
        } else {
            self.frame_address(output)?;
            self.push(I::I32Const(1));
            self.push(I::I32Store(memarg(0)));
        }
        self.push(I::Else);
        self.frame_address(buffer)?;
        self.push(I::LocalGet(data));
        self.push(self.arch.ptr_store(self.word(1)));
        self.frame_address(buffer)?;
        self.push(I::LocalGet(length));
        self.push(self.arch.ptr_store(self.word(2)));
        self.push(I::LocalGet(data));
        self.push(I::LocalGet(fill));
        self.push(I::LocalGet(length));
        self.push(I::MemoryFill(0));
        self.push(I::End);
        self.frame_address(output)
    }

    pub(super) fn release_buffer(&mut self, value: &Expression) -> Result<(), String> {
        let buffer = self.save(value, self.arch.ptr_val_type())?;
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(0)));
        let fixed = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalTee(fixed));
        self.push(self.arch.ptr_eqz());
        self.push(I::I32Eqz);
        self.push(I::If(Empty));
        self.push(I::LocalGet(fixed));
        self.push(I::I32Const(0));
        self.push(I::I32Store8(self.word(2)));
        self.push(I::Else);
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(1)));
        self.push(I::Call(HEAP_FREE));
        self.push(I::End);
        Ok(())
    }

    pub(super) fn resize_buffer(&mut self, args: &[Expression], ty: Type) -> Result<(), String> {
        let buffer = self.save(&args[0], self.arch.ptr_val_type())?;
        let length = self.save(&args[1], self.arch.ptr_val_type())?;
        let fill = self.save(&args[2], wasm_encoder::ValType::I32)?;
        let output = self.zeroed_frame_value(ty)?;
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(2)));
        let old_len = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalSet(old_len));
        // Start with Err. Early exits leave both the descriptor and its allocation intact.
        self.frame_address(output)?;
        self.push(I::I32Const(1));
        self.push(I::I32Store(memarg(0)));
        self.push(I::Block(Empty));
        let fixed = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(0)));
        self.push(I::LocalTee(fixed));
        self.push(self.arch.ptr_eqz());
        self.push(I::I32Eqz);
        self.push(I::If(Empty));
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(fixed));
        self.push(self.arch.ptr_load(self.word(1)));
        self.push(self.arch.ptr_gt_u());
        self.push(I::BrIf(1));
        self.push(I::Else);
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(1)));
        self.push(I::LocalGet(length));
        self.push(I::Call(HEAP_RESIZE_IN_PLACE));
        self.push(I::I32Eqz);
        self.push(I::If(Empty));
        let next = self.temp(self.arch.ptr_val_type())?;
        self.push(I::LocalGet(length));
        self.push(I::Call(HEAP_ALLOC));
        self.push(I::LocalTee(next));
        self.push(self.arch.ptr_eqz());
        self.push(I::BrIf(2));
        self.push(I::LocalGet(next));
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(1)));
        self.push(I::LocalGet(old_len));
        self.push(I::MemoryCopy {
            src_mem: 0,
            dst_mem: 0,
        });
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(1)));
        self.push(I::Call(HEAP_FREE));
        self.push(I::LocalGet(buffer));
        self.push(I::LocalGet(next));
        self.push(self.arch.ptr_store(self.word(1)));
        self.push(I::End);
        self.push(I::End);
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(old_len));
        self.push(self.arch.ptr_gt_u());
        self.push(I::If(Empty));
        self.push(I::LocalGet(buffer));
        self.push(self.arch.ptr_load(self.word(1)));
        self.push(I::LocalGet(old_len));
        self.push(self.arch.ptr_add());
        self.push(I::LocalGet(fill));
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(old_len));
        self.push(self.arch.ptr_sub());
        self.push(I::MemoryFill(0));
        self.push(I::End);
        self.push(I::LocalGet(buffer));
        self.push(I::LocalGet(length));
        self.push(self.arch.ptr_store(self.word(2)));
        self.frame_address(output)?;
        self.push(I::I32Const(0));
        self.push(I::I32Store(memarg(0)));
        self.push(I::End);
        self.frame_address(output)
    }
}

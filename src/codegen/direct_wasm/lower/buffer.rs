//! Buffers share the wasm32 C layout: allocator pointer, data pointer and byte length.
use super::super::{HEAP_ALLOC, HEAP_FREE, HEAP_RESIZE_IN_PLACE};
use super::memory::{memarg, storage_layout, variant_payload_offset};
use super::{Expression, I, Lowerer, Type, ValType};
use wasm_encoder::BlockType::Empty;

impl Lowerer<'_> {
    // Initialize the tag and payload, including the AllocError discriminant.
    fn buffer_result(&mut self, ty: Type) -> Result<u32, String> {
        let offset = self.reserve(ty)?;
        self.frame_address(offset)?;
        self.push(I::I32Const(0));
        self.push(I::I32Const(
            storage_layout(self.types, ty)?.size.cast_signed(),
        ));
        self.push(I::MemoryFill(0));
        Ok(offset)
    }

    pub(super) fn heap_buffer(
        &mut self,
        args: &[Expression],
        ty: Type,
        panic: bool,
    ) -> Result<(), String> {
        self.expr(&args[0])?;
        self.push(I::Drop);
        let length = self.save(&args[1], ValType::I32)?;
        let fill = self.save(&args[2], ValType::I32)?;
        let output = self.buffer_result(ty)?;
        let buffer = if panic {
            output
        } else {
            output + variant_payload_offset(self.types, ty)?
        };
        self.push(I::LocalGet(length));
        self.push(I::Call(HEAP_ALLOC));
        let data = self.temp(ValType::I32)?;
        self.push(I::LocalTee(data));
        self.push(I::I32Eqz);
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
        self.push(I::I32Store(memarg(4)));
        self.frame_address(buffer)?;
        self.push(I::LocalGet(length));
        self.push(I::I32Store(memarg(8)));
        self.push(I::LocalGet(data));
        self.push(I::LocalGet(fill));
        self.push(I::LocalGet(length));
        self.push(I::MemoryFill(0));
        self.push(I::End);
        self.frame_address(output)
    }

    pub(super) fn release_buffer(&mut self, value: &Expression) -> Result<(), String> {
        let buffer = self.save(value, ValType::I32)?;
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(0)));
        let fixed = self.temp(ValType::I32)?;
        self.push(I::LocalTee(fixed));
        self.push(I::If(Empty));
        self.push(I::LocalGet(fixed));
        self.push(I::I32Const(0));
        self.push(I::I32Store8(memarg(8)));
        self.push(I::Else);
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(4)));
        self.push(I::Call(HEAP_FREE));
        self.push(I::End);
        Ok(())
    }

    pub(super) fn resize_buffer(&mut self, args: &[Expression], ty: Type) -> Result<(), String> {
        let buffer = self.save(&args[0], ValType::I32)?;
        let length = self.save(&args[1], ValType::I32)?;
        let fill = self.save(&args[2], ValType::I32)?;
        let output = self.buffer_result(ty)?;
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(8)));
        let old_len = self.temp(ValType::I32)?;
        self.push(I::LocalSet(old_len));
        // Start with Err. Early exits leave both the descriptor and its allocation intact.
        self.frame_address(output)?;
        self.push(I::I32Const(1));
        self.push(I::I32Store(memarg(0)));
        self.push(I::Block(Empty));
        let fixed = self.temp(ValType::I32)?;
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(0)));
        self.push(I::LocalTee(fixed));
        self.push(I::If(Empty));
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(fixed));
        self.push(I::I32Load(memarg(4)));
        self.push(I::I32GtU);
        self.push(I::BrIf(1));
        self.push(I::Else);
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(4)));
        self.push(I::LocalGet(length));
        self.push(I::Call(HEAP_RESIZE_IN_PLACE));
        self.push(I::I32Eqz);
        self.push(I::If(Empty));
        let next = self.temp(ValType::I32)?;
        self.push(I::LocalGet(length));
        self.push(I::Call(HEAP_ALLOC));
        self.push(I::LocalTee(next));
        self.push(I::I32Eqz);
        self.push(I::BrIf(2));
        self.push(I::LocalGet(next));
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(4)));
        self.push(I::LocalGet(old_len));
        self.push(I::MemoryCopy {
            src_mem: 0,
            dst_mem: 0,
        });
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(4)));
        self.push(I::Call(HEAP_FREE));
        self.push(I::LocalGet(buffer));
        self.push(I::LocalGet(next));
        self.push(I::I32Store(memarg(4)));
        self.push(I::End);
        self.push(I::End);
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(old_len));
        self.push(I::I32GtU);
        self.push(I::If(Empty));
        self.push(I::LocalGet(buffer));
        self.push(I::I32Load(memarg(4)));
        self.push(I::LocalGet(old_len));
        self.push(I::I32Add);
        self.push(I::LocalGet(fill));
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(old_len));
        self.push(I::I32Sub);
        self.push(I::MemoryFill(0));
        self.push(I::End);
        self.push(I::LocalGet(buffer));
        self.push(I::LocalGet(length));
        self.push(I::I32Store(memarg(8)));
        self.frame_address(output)?;
        self.push(I::I32Const(0));
        self.push(I::I32Store(memarg(0)));
        self.push(I::End);
        self.frame_address(output)
    }
}

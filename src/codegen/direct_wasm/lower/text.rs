use super::memory::{layout_size, memarg, variant_payload_offset};
use super::{Arch, Expression, I, Lowerer, Type, ValType};
use wasm_encoder::BlockType::Empty;

impl Lowerer<'_> {
    /// Validate a borrowed byte view. The successful result keeps the original
    /// linear-memory range and the failure payload is `TextError::InvalidUtf8` (0).
    pub(super) fn validate_text(
        &mut self,
        source: &Expression,
        array_len: Option<usize>,
        result_ty: Type,
    ) -> Result<(), String> {
        let text_ty = self
            .types
            .result_parts(result_ty)
            .ok_or("expected text result")?
            .0;
        self.expr(source)?;
        if let Some(length) = array_len {
            self.push(self.arch.ptr_const(layout_size(self.arch, length as u64)?));
            self.make_slice(text_ty)?;
        }
        let slice = self.temp(ValType::I64)?;
        let cursor = self.temp(self.arch.ptr_val_type())?;
        let left = self.temp(self.arch.ptr_val_type())?;
        let lead = self.temp(ValType::I32)?;
        let tails = self.temp(ValType::I32)?;
        let lo = self.temp(ValType::I32)?;
        let hi = self.temp(ValType::I32)?;
        self.push(I::LocalTee(slice));
        self.slice_data();
        self.push(I::LocalSet(cursor));
        self.push(I::LocalGet(slice));
        self.slice_length();
        self.push(I::LocalSet(left));
        let result = self.zeroed_frame_value(result_ty)?;
        self.frame_address(result)?;
        self.push(I::I32Const(1));
        self.push(I::I32Store(memarg(0)));

        self.push(I::Block(Empty)); // invalid
        self.push(I::Block(Empty)); // valid
        self.push(I::Loop(Empty)); // next scalar
        self.push(I::LocalGet(left));
        self.push(self.arch.ptr_eqz());
        self.push(I::BrIf(1));
        self.next_utf8_byte(cursor, left);
        self.push(I::LocalTee(lead));
        self.push(I::I32Const(0x80));
        self.push(I::I32LtU);
        self.push(I::BrIf(0));
        self.push(I::LocalGet(lead));
        self.push(I::I32Const(0xc2));
        self.push(I::I32LtU);
        self.push(I::LocalGet(lead));
        self.push(I::I32Const(0xf4));
        self.push(I::I32GtU);
        self.push(I::I32Or);
        self.push(I::BrIf(2));
        self.push(I::I32Const(1));
        for threshold in [0xe0, 0xf0] {
            self.push(I::LocalGet(lead));
            self.push(I::I32Const(threshold));
            self.push(I::I32GeU);
            self.push(I::I32Add);
        }
        self.push(I::LocalTee(tails));
        if self.arch == Arch::Wasm64 {
            self.push(I::I64ExtendI32U);
        }
        self.push(I::LocalGet(left));
        self.push(self.arch.ptr_gt_u());
        self.push(I::BrIf(2));

        // Tighten the first continuation range for overlong encodings,
        // surrogate code points, and scalars beyond U+10FFFF.
        self.utf8_bound(lead, lo, 0x80, [(0xe0, 0xa0), (0xf0, 0x90)]);
        self.utf8_bound(lead, hi, 0xbf, [(0xed, 0x9f), (0xf4, 0x8f)]);
        self.push(I::Loop(Empty));
        self.next_utf8_byte(cursor, left);
        self.push(I::LocalTee(lead));
        self.push(I::LocalGet(lo));
        self.push(I::I32LtU);
        self.push(I::LocalGet(lead));
        self.push(I::LocalGet(hi));
        self.push(I::I32GtU);
        self.push(I::I32Or);
        self.push(I::BrIf(3));
        self.push(I::I32Const(0x80));
        self.push(I::LocalSet(lo));
        self.push(I::I32Const(0xbf));
        self.push(I::LocalSet(hi));
        self.push(I::LocalGet(tails));
        self.push(I::I32Const(1));
        self.push(I::I32Sub);
        self.push(I::LocalTee(tails));
        self.push(I::BrIf(0));
        self.push(I::End);
        self.push(I::Br(0));
        self.push(I::End);
        self.push(I::End);
        self.frame_address(result)?;
        self.push(I::I32Const(0));
        self.push(I::I32Store(memarg(0)));
        self.frame_address(result)?;
        self.push(
            self.arch
                .ptr_const(variant_payload_offset(self.arch, self.types, result_ty)?),
        );
        self.push(self.arch.ptr_add());
        self.push(I::LocalGet(slice));
        self.store_value(text_ty)?;
        self.push(I::End);
        self.frame_address(result)
    }

    fn next_utf8_byte(&mut self, cursor: u32, left: u32) {
        self.push(I::LocalGet(cursor));
        self.push(I::I32Load8U(memarg(0)));
        self.push(I::LocalGet(cursor));
        self.push(self.arch.ptr_const(1u32));
        self.push(self.arch.ptr_add());
        self.push(I::LocalSet(cursor));
        self.push(I::LocalGet(left));
        self.push(self.arch.ptr_const(1u32));
        self.push(self.arch.ptr_sub());
        self.push(I::LocalSet(left));
    }

    fn utf8_bound(&mut self, lead: u32, bound: u32, default: i32, exceptions: [(i32, i32); 2]) {
        self.push(I::I32Const(default));
        self.push(I::LocalSet(bound));
        for (byte, limit) in exceptions {
            self.push(I::I32Const(limit));
            self.push(I::LocalGet(bound));
            self.push(I::LocalGet(lead));
            self.push(I::I32Const(byte));
            self.push(I::I32Eq);
            self.push(I::Select);
            self.push(I::LocalSet(bound));
        }
    }
}

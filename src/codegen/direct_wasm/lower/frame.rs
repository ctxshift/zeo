use super::{Expression, I, Lowerer, Type, index, memory};
use crate::aggregate::Shape;
use std::collections::BTreeMap;
use wasm_encoder::BlockType;

#[derive(Default)]
pub(super) struct Frame {
    size: u32,
    base: Option<u32>,
    // Wasm locals whose address occurs anywhere in this function.
    spills: BTreeMap<u32, (u32, Type)>,
}

impl Lowerer<'_> {
    pub(super) fn zeroed_frame_value(&mut self, ty: Type) -> Result<u32, String> {
        let offset = self.reserve(ty)?;
        self.frame_address(offset)?;
        self.push(I::I32Const(0));
        self.push(
            self.arch
                .ptr_const(memory::storage_layout(self.arch, self.types, ty)?.size),
        );
        self.push(I::MemoryFill(0));
        Ok(offset)
    }

    pub(super) fn reserve(&mut self, ty: Type) -> Result<u32, String> {
        let storage = memory::storage_layout(self.arch, self.types, ty)?;
        if storage.align > 16 {
            return Err("direct-wasm stack alignment exceeds 16 bytes".into());
        }
        let offset = self
            .frame
            .size
            .checked_next_multiple_of(
                u32::try_from(storage.align).expect("stack alignment is at most 16"),
            )
            .ok_or("direct-wasm frame overflow")?;
        self.frame.size = offset
            .checked_add(u32::try_from(storage.size).map_err(|_| "direct-wasm frame overflow")?)
            .ok_or("direct-wasm frame overflow")?;
        if self.frame.base.is_none() {
            self.frame.base = Some(self.temp(self.arch.ptr_val_type())?);
        }
        Ok(offset)
    }

    pub(super) fn frame_address(&mut self, offset: u32) -> Result<(), String> {
        self.push(I::LocalGet(
            self.frame.base.ok_or("missing direct-wasm frame")?,
        ));
        if offset != 0 {
            self.push(self.arch.ptr_const(offset));
            self.push(self.arch.ptr_add());
        }
        Ok(())
    }

    pub(super) fn frame_address_with_offset(
        &mut self,
        base: u32,
        offset: u64,
    ) -> Result<(), String> {
        self.frame_address(frame_offset(base, offset)?)
    }

    pub(super) fn local_address(&mut self, id: usize) -> Result<(), String> {
        let slot = self.slot(id)?;
        let ty = self.slot_types[&slot];
        if memory::by_address(self.arch, self.types, ty) {
            self.push(I::LocalGet(slot));
        } else {
            let offset = if let Some(&(offset, _)) = self.frame.spills.get(&slot) {
                offset
            } else {
                let offset = self.reserve(ty)?;
                self.frame.spills.insert(slot, (offset, ty));
                offset
            };
            self.frame_address(offset)?;
        }
        Ok(())
    }

    pub(super) fn initialize(
        &mut self,
        id: usize,
        ty: Type,
        value: Option<&Expression>,
    ) -> Result<(), String> {
        let slot = self.bind(id, ty)?;
        if memory::by_address(self.arch, self.types, ty) {
            let offset = self.reserve(ty)?;
            self.frame_address(offset)?;
            self.push(I::LocalSet(slot));
            if let Some(value) = value {
                self.frame_address(offset)?;
                self.expr(value)?;
                self.store_value(ty)?;
            }
        } else if let Some(value) = value {
            self.expr(value)?;
            self.push(I::LocalSet(slot));
        }
        Ok(())
    }

    pub(super) fn call(
        &mut self,
        id: usize,
        args: &[Expression],
        result: Type,
    ) -> Result<(), String> {
        let output = if memory::by_address(self.arch, self.types, result) {
            let offset = self.reserve(result)?;
            self.frame_address(offset)?;
            Some(offset)
        } else {
            None
        };
        for arg in args {
            if memory::by_address(self.arch, self.types, arg.ty) {
                let offset = self.reserve(arg.ty)?;
                self.frame_address(offset)?;
                self.expr(arg)?;
                self.store_value(arg.ty)?;
                self.frame_address(offset)?;
            } else {
                self.expr(arg)?;
            }
        }
        self.push(I::Call(index(id)?));
        if let Some(offset) = output {
            self.frame_address(offset)?;
        }
        Ok(())
    }

    pub(super) fn aggregate(
        &mut self,
        ty: Type,
        fields: &[(usize, Expression)],
    ) -> Result<(), String> {
        let base = self.reserve(ty)?;
        let Type::Aggregate(key) = ty else {
            return Err("invalid direct-wasm aggregate".into());
        };
        if fields.is_empty() {
            self.zero_empty_aggregate(base)?;
        }
        for (field, value) in fields {
            let offset = if let Shape::Array { element, .. } = self.types.get(key) {
                memory::storage_layout(self.arch, self.types, *element)?
                    .size
                    .checked_mul(*field as u64)
                    .ok_or("direct-wasm array offset overflow")?
            } else {
                memory::field_offset(self.arch, self.types, ty, *field)?
            };
            self.frame_address_with_offset(base, offset)?;
            self.expr(value)?;
            self.store_value(value.ty)?;
        }
        self.frame_address(base)
    }

    // C represents zero-length arrays and fieldless records with a single zero byte.
    fn zero_empty_aggregate(&mut self, base: u32) -> Result<(), String> {
        self.frame_address(base)?;
        self.push(I::I32Const(0));
        self.push(I::I32Store8(super::MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        }));
        Ok(())
    }

    pub(super) fn repeat(
        &mut self,
        ty: Type,
        value: &Expression,
        length: usize,
    ) -> Result<(), String> {
        let base = self.reserve(ty)?;
        let repr = super::layout(self.arch, self.types, value.ty)?.ok_or("void array element")?;
        let initial = self.save(value, repr)?;
        if length == 0 {
            self.zero_empty_aggregate(base)?;
        } else {
            let stride = memory::storage_layout(self.arch, self.types, value.ty)?.size;
            let i = self.temp(self.arch.ptr_val_type())?;
            self.push(self.arch.ptr_const(0u32));
            self.push(I::LocalSet(i));
            self.push(I::Loop(BlockType::Empty));
            self.frame_address(base)?;
            self.push(I::LocalGet(i));
            self.push(self.arch.ptr_const(stride));
            self.push(self.arch.ptr_mul());
            self.push(self.arch.ptr_add());
            self.push(I::LocalGet(initial));
            self.store_value(value.ty)?;
            self.push(I::LocalGet(i));
            self.push(self.arch.ptr_const(1u32));
            self.push(self.arch.ptr_add());
            self.push(I::LocalTee(i));
            self.push(self.arch.ptr_const(length as u64));
            self.push(self.arch.ptr_lt_u());
            self.push(I::BrIf(0));
            self.push(I::End);
        }
        self.frame_address(base)
    }

    // Address-taken locals must use their frame slot even before the first borrow
    // or on branches that never evaluate it. Rewrite all accesses after lowering.
    pub(super) fn finish_frame(&mut self) -> Result<(), String> {
        let Some(base) = self.frame.base else {
            return Ok(());
        };
        let size = self
            .frame
            .size
            .checked_next_multiple_of(16)
            .ok_or("direct-wasm frame overflow")?;
        let required = size.checked_add(16).ok_or("direct-wasm frame overflow")?;
        let instructions = std::mem::take(&mut self.body.instructions);
        let relocs = std::mem::take(&mut self.body.relocs);
        self.push(I::GlobalGet(0));
        self.push(self.arch.ptr_const(required));
        self.push(self.arch.ptr_lt_u());
        self.trap_if();
        self.push(I::GlobalGet(0));
        self.push(self.arch.ptr_const(size));
        self.push(self.arch.ptr_sub());
        self.push(I::LocalTee(base));
        self.push(I::GlobalSet(0));
        let spills = std::mem::take(&mut self.frame.spills);
        for (&slot, &(offset, ty)) in &spills {
            if slot < self.parameters {
                self.frame_address(offset)?;
                self.push(I::LocalGet(slot));
                self.store_value(ty)?;
            }
        }
        let final_end = instructions.len() - 1;
        for (position, instruction) in instructions.into_iter().enumerate() {
            if let Some(&reference) = relocs.get(&position) {
                self.body
                    .relocs
                    .insert(self.body.instructions.len(), reference);
            }
            match instruction {
                I::LocalGet(slot) if spills.contains_key(&slot) => {
                    let (offset, ty) = spills[&slot];
                    self.frame_address(offset)?;
                    self.load_value(ty)?;
                }
                I::LocalSet(slot) | I::LocalTee(slot) if spills.contains_key(&slot) => {
                    let (offset, ty) = spills[&slot];
                    self.push(I::LocalSet(slot));
                    self.frame_address(offset)?;
                    self.push(I::LocalGet(slot));
                    self.store_value(ty)?;
                    if matches!(instruction, I::LocalTee(_)) {
                        self.push(I::LocalGet(slot));
                    }
                }
                I::Return | I::End if matches!(instruction, I::Return) || position == final_end => {
                    self.push(I::LocalGet(base));
                    self.push(self.arch.ptr_const(size));
                    self.push(self.arch.ptr_add());
                    self.push(I::GlobalSet(0));
                    self.push(instruction);
                }
                other => self.push(other),
            }
        }
        Ok(())
    }
}

pub(super) fn frame_offset(base: u32, offset: u64) -> Result<u32, String> {
    u32::try_from(offset)
        .ok()
        .and_then(|offset| base.checked_add(offset))
        .ok_or_else(|| "direct-wasm frame offset overflow".into())
}

use super::{E, Expression, I, Lowerer, S, Type, ValType, index, layout, memory};
use crate::aggregate::Shape;
use crate::check::{Arm, ExprBlock};
use wasm_encoder::BlockType;

impl Lowerer<'_> {
    pub(super) fn for_loop(
        &mut self,
        id: usize,
        var: usize,
        start: &Expression,
        end: &Expression,
        inclusive: bool,
        body: &[S],
    ) -> Result<(), String> {
        let Type::Integer(int) = start.ty else {
            return Err("expected integer loop index".into());
        };
        let repr = layout(self.arch, self.types, start.ty)?.ok_or("void loop index")?;
        let wide = repr == ValType::I64;
        let iter = self.save(start, repr)?;
        let limit = if let Some(literal) = self.integer_constant(end) {
            Self::integer_instruction(end.ty, literal)?
        } else {
            I::LocalGet(self.save(end, repr)?)
        };
        let binding = if self.inlining.modified(self.function, var) {
            Some(self.bind(var, start.ty)?)
        } else {
            self.bindings.insert(var, iter);
            self.slot_types.insert(iter, start.ty);
            None
        };
        self.push(I::Block(BlockType::Empty));
        self.push(I::Loop(BlockType::Empty));
        self.push(I::LocalGet(iter));
        self.push(limit.clone());
        self.push(match (wide, int.signed, inclusive) {
            (true, true, true) => I::I64GtS,
            (true, false, true) => I::I64GtU,
            (true, true, false) => I::I64GeS,
            (true, false, false) => I::I64GeU,
            (false, true, true) => I::I32GtS,
            (false, false, true) => I::I32GtU,
            (false, true, false) => I::I32GeS,
            (false, false, false) => I::I32GeU,
        });
        self.push(I::BrIf(1));
        if let Some(binding) = binding {
            self.push(I::LocalGet(iter));
            self.push(I::LocalSet(binding));
        }
        self.push(I::Block(BlockType::Empty));
        self.loops.push((id, self.depth - 2, self.depth));
        self.statements(body)?;
        self.loops.pop();
        self.push(I::End);
        if inclusive {
            self.push(I::LocalGet(iter));
            self.push(limit);
            self.push(if wide { I::I64Eq } else { I::I32Eq });
            self.push(I::BrIf(1));
        }
        self.push(I::LocalGet(iter));
        self.push(if wide { I::I64Const(1) } else { I::I32Const(1) });
        self.push(if wide { I::I64Add } else { I::I32Add });
        self.push(I::LocalSet(iter));
        self.push(I::Br(0));
        self.push(I::End);
        self.push(I::End);
        Ok(())
    }
    fn arm_body(
        &mut self,
        body: &[S],
        tail: Option<&Expression>,
        cleanup: &[S],
        target: Option<u32>,
    ) -> Result<(), String> {
        self.statements(body)?;
        if let Some(tail) = tail {
            if tail.diverges() {
                return self.expr(tail);
            }
            // The tail is a value even if a deferred statement mutates its source.
            if target.is_some()
                && !cleanup.is_empty()
                && super::memory::by_address(self.arch, self.types, tail.ty)
            {
                let snapshot = self.reserve(tail.ty)?;
                self.frame_address(snapshot)?;
                self.expr(tail)?;
                self.store_value(tail.ty)?;
                self.frame_address(snapshot)?;
            } else {
                self.expr(tail)?;
            }
            if let Some(slot) = target {
                self.push(I::LocalSet(slot));
            } else if tail.ty != Type::Void {
                self.push(I::Drop);
            }
        }
        self.statements(cleanup)
    }

    pub(super) fn conditional(
        &mut self,
        test: &Expression,
        yes: &ExprBlock,
        no: &ExprBlock,
        ty: Type,
        diverges: bool,
    ) -> Result<(), String> {
        let target = layout(self.arch, self.types, ty)?
            .map(|repr| self.temp(repr))
            .transpose()?;
        self.expr(test)?;
        self.push(I::If(BlockType::Empty));
        for (i, arm) in [yes, no].into_iter().enumerate() {
            if i == 1 {
                self.push(I::Else);
            }
            self.arm_body(&arm.statements, arm.tail.as_deref(), &arm.cleanup, target)?;
        }
        self.push(I::End);
        if diverges {
            self.push(I::Unreachable);
        } else if let Some(slot) = target {
            self.push(I::LocalGet(slot));
        }
        Ok(())
    }

    pub(super) fn variant(
        &mut self,
        ty: Type,
        tag: usize,
        payload: Option<&Expression>,
    ) -> Result<(), String> {
        if !super::super::packed_variant(self.arch, self.types, ty) {
            let slot = self.reserve(ty)?;
            self.frame_address(slot)?;
            self.push(I::I32Const(index(tag)?.cast_signed()));
            self.push(I::I32Store(memory::memarg(0)));
            let offset = memory::variant_payload_offset(self.arch, self.types, ty)?;
            self.frame_address_with_offset(slot, offset)?;
            if let Some(payload) = payload {
                self.expr(payload)?;
                self.store_value(payload.ty)?;
            } else {
                self.push(I::I32Const(0));
                self.push(I::I32Store8(memory::memarg(0)));
            }
            return self.frame_address(slot);
        }
        if let Some(mut payload) = payload {
            while let E::Reference(value, _) = &payload.kind {
                payload = value;
            }
            let E::Aggregate(fields) = &payload.kind else {
                return Err("unsupported direct-wasm variant payload".into());
            };
            let [(0, value)] = fields.as_slice() else {
                return Err("unsupported direct-wasm variant fields".into());
            };
            self.expr(value)?;
            self.push(I::I64ExtendI32U);
            if tag == 1 {
                self.push(I::I64Const(1 << 32));
                self.push(I::I64Or);
            }
        } else {
            self.push(I::I64Const(if tag == 1 { 1 << 32 } else { 0 }));
        }
        Ok(())
    }

    pub(super) fn variant_tag(&mut self, subject: u32, ty: Type) {
        self.push(I::LocalGet(subject));
        if super::super::packed_variant(self.arch, self.types, ty) {
            self.high_word();
        } else {
            self.push(I::I32Load(memory::memarg(0)));
        }
    }

    // For Result and Option the payload tuple's single field is at offset zero.
    pub(super) fn single_payload(
        &mut self,
        subject: u32,
        ty: Type,
        field_ty: Type,
    ) -> Result<(), String> {
        self.push(I::LocalGet(subject));
        if super::super::packed_variant(self.arch, self.types, ty) {
            self.push(I::I32WrapI64);
        } else {
            self.push(
                self.arch
                    .ptr_const(memory::variant_payload_offset(self.arch, self.types, ty)?),
            );
            self.push(self.arch.ptr_add());
            self.load_value(field_ty)?;
        }
        Ok(())
    }

    pub(super) fn try_value(
        &mut self,
        value: &Expression,
        result: Type,
        ty: Type,
        cleanup: &[S],
    ) -> Result<(), String> {
        let subject = self.snapshot(value)?;
        let error = self.types.result_parts(result).map(|(_, error)| error);
        let tag = i32::from(error.is_some());
        self.variant_tag(subject, value.ty);
        if tag == 0 {
            self.push(I::I32Eqz);
        }
        self.push(I::If(BlockType::Empty));
        let payload = error.filter(|t| *t != Type::Void);
        if let Some(sret) = self.sret {
            self.push(I::LocalGet(sret));
            self.push(I::I32Const(tag));
            self.push(I::I32Store(memory::memarg(0)));
            self.push(I::LocalGet(sret));
            self.push(self.arch.ptr_const(memory::variant_payload_offset(
                self.arch, self.types, result,
            )?));
            self.push(self.arch.ptr_add());
            if let Some(t) = payload {
                self.single_payload(subject, value.ty, t)?;
                self.store_value(t)?;
            } else {
                self.push(I::I32Const(0));
                self.push(I::I32Store8(memory::memarg(0)));
            }
        } else {
            self.push(I::I64Const(i64::from(tag) << 32));
            if let Some(t) = payload {
                self.single_payload(subject, value.ty, t)?;
                self.push(I::I64ExtendI32U);
                self.push(I::I64Or);
            }
        }
        self.statements(cleanup)?;
        self.return_to_caller();
        self.push(I::End);
        if ty != Type::Void {
            self.single_payload(subject, value.ty, ty)?;
        }
        Ok(())
    }

    /// Branch directly to the selected opcode body. Other subject types and
    /// sparse keys keep the general match lowering and its payload bindings.
    pub(super) fn dispatch_match(
        &mut self,
        value: &Expression,
        arms: &[Arm],
        diverges: bool,
    ) -> Result<(), String> {
        if !self.table_match(value, arms, Type::Void, diverges, true)? {
            self.match_value(value, arms, Type::Void, diverges)?;
        }
        Ok(())
    }

    fn table_match(
        &mut self,
        value: &Expression,
        arms: &[Arm],
        ty: Type,
        diverges: bool,
        dispatch: bool,
    ) -> Result<bool, String> {
        let integer = matches!(value.ty, Type::Integer(int) if int.bits <= 32);
        let enumeration = matches!(value.ty, Type::Aggregate(key) if matches!(self.types.get(key), Shape::Enumeration { .. }));
        if !(integer || enumeration)
            || !dispatch && arms.len() < 4
            || arms.iter().any(|arm| arm.guard.is_some())
        {
            return Ok(false);
        }
        let Some((keys, min, _, len)) = crate::codegen::dispatch::jump_table_plan(arms) else {
            return Ok(false);
        };
        if !dispatch && len > arms.len().saturating_mul(2) {
            return Ok(false);
        }
        let target = layout(self.arch, self.types, ty)?
            .map(|repr| self.temp(repr))
            .transpose()?;
        let end = index(arms.len())?;
        let mut trap_default = false;
        let default = keys
            .iter()
            .position(Option::is_none)
            .map(index)
            .transpose()?
            .unwrap_or_else(|| {
                trap_default = target.is_some();
                end
            });
        let mut labels = vec![default; len];
        // The first matching arm wins, including an earlier wildcard.
        for (i, key) in keys.into_iter().enumerate().rev() {
            if let Some(key) = key
                && index(i)? < default
            {
                labels[usize::try_from(key - min).expect("bounded jump table")] = index(i)?;
            }
        }
        self.push(I::Block(BlockType::Empty));
        if trap_default {
            self.push(I::Block(BlockType::Empty));
        }
        for _ in arms {
            self.push(I::Block(BlockType::Empty));
        }
        let subject = if enumeration {
            let subject = self.snapshot(value)?;
            self.variant_tag(subject, value.ty);
            Some(subject)
        } else {
            self.expr(value)?;
            None
        };
        if min != 0 {
            let bits = if min < 0 {
                i32::try_from(min).map_err(|_| "dispatch key outside i32")?
            } else {
                u32::try_from(min)
                    .map_err(|_| "dispatch key outside u32")?
                    .cast_signed()
            };
            self.push(I::I32Const(bits));
            self.push(I::I32Sub);
        }
        self.push(I::BrTable(labels.into(), default));
        for (i, arm) in arms.iter().enumerate() {
            self.push(I::End);
            if let Some(subject) = subject {
                self.arm_bindings(arm, subject, value.ty)?;
            }
            self.arm_body(&arm.body, arm.tail.as_deref(), &arm.cleanup, target)?;
            self.push(I::Br(end - index(i + 1)? + u32::from(trap_default)));
        }
        if trap_default {
            self.push(I::End);
            self.push(I::Unreachable);
        }
        self.push(I::End);
        if diverges {
            self.push(I::Unreachable);
        } else if let Some(slot) = target {
            self.push(I::LocalGet(slot));
        }
        Ok(true)
    }

    pub(super) fn match_value(
        &mut self,
        value: &Expression,
        arms: &[Arm],
        ty: Type,
        diverges: bool,
    ) -> Result<(), String> {
        if value.diverges() {
            return self.expr(value);
        }
        if self.table_match(value, arms, ty, diverges, false)? {
            return Ok(());
        }
        let repr = layout(self.arch, self.types, value.ty)?.ok_or("void direct-wasm match")?;
        let subject = self.snapshot(value)?;
        let target = layout(self.arch, self.types, ty)?
            .map(|repr| self.temp(repr))
            .transpose()?;
        self.push(I::Block(BlockType::Empty));
        for arm in arms {
            if let Some(tag) = arm.tag {
                self.variant_tag(subject, value.ty);
                self.push(I::I32Const(
                    i32::try_from(tag).map_err(|_| "enum tag exceeds i32")?,
                ));
                self.push(I::I32Eq);
            } else if let Some(literal) = &arm.literal {
                self.push(I::LocalGet(subject));
                self.expr(&Expression {
                    source_offset: None,
                    ty: value.ty,
                    kind: E::Integer(literal.clone()),
                })?;
                self.push(if repr == ValType::I64 {
                    I::I64Eq
                } else {
                    I::I32Eq
                });
            } else {
                self.push(I::I32Const(1));
            }
            self.push(I::If(BlockType::Empty));
            self.arm_bindings(arm, subject, value.ty)?;
            if let Some(guard) = &arm.guard {
                self.expr(guard)?;
                self.push(I::If(BlockType::Empty));
            }
            self.arm_body(&arm.body, arm.tail.as_deref(), &arm.cleanup, target)?;
            self.push(I::Br(if arm.guard.is_some() { 2 } else { 1 }));
            if arm.guard.is_some() {
                self.push(I::End);
            }
            self.push(I::End);
        }
        if target.is_some() {
            self.push(I::Unreachable);
        }
        self.push(I::End);
        if diverges {
            self.push(I::Unreachable);
        } else if let Some(slot) = target {
            self.push(I::LocalGet(slot));
        }
        Ok(())
    }

    fn arm_bindings(&mut self, arm: &Arm, subject: u32, enum_ty: Type) -> Result<(), String> {
        for (id, field, ty) in &arm.bindings {
            let slot = self.bind(*id, *ty)?;
            if super::super::packed_variant(self.arch, self.types, enum_ty) {
                self.push(I::LocalGet(subject));
                self.push(I::I32WrapI64);
            } else {
                let Type::Aggregate(key) = enum_ty else {
                    return Err("expected enum binding".into());
                };
                let Shape::Enumeration { variants, .. } = self.types.get(key) else {
                    return Err("expected enum binding".into());
                };
                let payload = arm
                    .tag
                    .and_then(|tag| variants.get(tag))
                    .and_then(|v| v.payload)
                    .ok_or("expected enum payload")?;
                let offset = memory::variant_payload_offset(self.arch, self.types, enum_ty)?
                    .checked_add(memory::field_offset(
                        self.arch, self.types, payload, *field,
                    )?)
                    .ok_or("enum binding offset overflow")?;
                if memory::by_address(self.arch, self.types, *ty) {
                    let copy = self.reserve(*ty)?;
                    self.frame_address(copy)?;
                    self.push(I::LocalGet(subject));
                    self.push(self.arch.ptr_const(offset));
                    self.push(self.arch.ptr_add());
                    self.store_value(*ty)?;
                    self.frame_address(copy)?;
                } else {
                    self.push(I::LocalGet(subject));
                    let align = memory::storage_layout(self.arch, self.types, *ty)?
                        .align
                        .min(memory::storage_layout(self.arch, self.types, payload)?.align)
                        .min(memory::storage_layout(self.arch, self.types, enum_ty)?.align);
                    self.load_at(*ty, memory::aligned_memarg(offset, align))?;
                }
            }
            self.push(I::LocalSet(slot));
        }
        Ok(())
    }
}

use super::{E, Expression, I, Lowerer, S, Type, ValType, layout};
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
        let repr = layout(self.types, start.ty)?.ok_or("void loop index")?;
        let wide = repr == ValType::I64;
        let iter = self.save(start, repr)?;
        let limit = self.save(end, repr)?;
        let binding = self.bind(var, start.ty)?;
        self.push(I::Block(BlockType::Empty));
        self.push(I::Loop(BlockType::Empty));
        self.push(I::LocalGet(iter));
        self.push(I::LocalGet(limit));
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
        self.push(I::LocalGet(iter));
        self.push(I::LocalSet(binding));
        self.push(I::Block(BlockType::Empty));
        self.loops.push((id, self.depth - 2, self.depth));
        self.statements(body)?;
        self.loops.pop();
        self.push(I::End);
        if inclusive {
            self.push(I::LocalGet(iter));
            self.push(I::LocalGet(limit));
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
            // The tail is a value even if a deferred statement mutates its source.
            if target.is_some()
                && !cleanup.is_empty()
                && super::memory::by_address(self.types, tail.ty)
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
        let target = layout(self.types, ty)?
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
        tag: usize,
        payload: Option<&Expression>,
    ) -> Result<(), String> {
        if let Some(payload) = payload {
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

    pub(super) fn match_value(
        &mut self,
        value: &Expression,
        arms: &[Arm],
        ty: Type,
        diverges: bool,
    ) -> Result<(), String> {
        let repr = layout(self.types, value.ty)?.ok_or("void direct-wasm match")?;
        let packed = super::super::packed_variant(self.types, value.ty);
        if !packed && !matches!(value.ty, Type::Integer(_)) {
            return Err("unsupported direct-wasm match subject".into());
        }
        let subject = self.save(value, repr)?;
        let target = layout(self.types, ty)?
            .map(|repr| self.temp(repr))
            .transpose()?;
        self.push(I::Block(BlockType::Empty));
        for arm in arms {
            if let Some(tag) = arm.tag {
                self.push(I::LocalGet(subject));
                self.high_word();
                self.push(I::I32Const(
                    i32::try_from(tag).map_err(|_| "enum tag exceeds i32")?,
                ));
                self.push(I::I32Eq);
            } else if let Some(literal) = &arm.literal {
                self.push(I::LocalGet(subject));
                self.expr(&Expression {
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
            for (id, field, ty) in &arm.bindings {
                if !packed || *field != 0 {
                    return Err("unsupported direct-wasm match binding".into());
                }
                let slot = self.bind(*id, *ty)?;
                self.push(I::LocalGet(subject));
                self.push(I::I32WrapI64);
                self.push(I::LocalSet(slot));
            }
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
}

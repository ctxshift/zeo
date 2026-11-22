use super::{Expression, I, Lowerer, Mode, Type, ValType, integer};
use crate::arithmetic::convert::Rounding;
use crate::codegen::direct_wasm::{layout, lower::memory};
use wasm_encoder::BlockType;

impl Lowerer<'_> {
    pub(in super::super) fn float_literal(&mut self, ty: Type, bits: u64) -> Result<(), String> {
        let Type::Float(f) = ty else {
            return Err("expected floating literal".into());
        };
        self.push(if f.bits() == 32 {
            I::F32Const(
                f32::from_bits(u32::try_from(bits).map_err(|_| "invalid f32 literal bits")?).into(),
            )
        } else {
            I::F64Const(f64::from_bits(bits).into())
        });
        Ok(())
    }

    pub(super) fn float_binary(&mut self, op: &str, bits: u8) -> Result<(), String> {
        self.push(match (bits == 32, op) {
            (true, "+") => I::F32Add,
            (false, "+") => I::F64Add,
            (true, "-") => I::F32Sub,
            (false, "-") => I::F64Sub,
            (true, "*") => I::F32Mul,
            (false, "*") => I::F64Mul,
            (true, "/") => I::F32Div,
            (false, "/") => I::F64Div,
            (true, "==") => I::F32Eq,
            (false, "==") => I::F64Eq,
            (true, "!=") => I::F32Ne,
            (false, "!=") => I::F64Ne,
            (true, "<") => I::F32Lt,
            (false, "<") => I::F64Lt,
            (true, "<=") => I::F32Le,
            (false, "<=") => I::F64Le,
            (true, ">") => I::F32Gt,
            (false, ">") => I::F64Gt,
            (true, ">=") => I::F32Ge,
            (false, ">=") => I::F64Ge,
            _ => return Err(format!("unsupported direct-wasm float operator {op}")),
        });
        Ok(())
    }

    // Checked intrinsics accumulate a failure bit. Ordinary checked arithmetic traps.
    pub(super) fn overflow_if(&mut self, failure: Option<u32>) {
        if let Some(slot) = failure {
            self.push(I::LocalGet(slot));
            self.push(I::I32Or);
            self.push(I::LocalSet(slot));
        } else {
            self.trap_if();
        }
    }

    fn fresh_failure(&mut self) -> Result<u32, String> {
        let slot = self.temp(ValType::I32)?;
        self.push(I::I32Const(0));
        self.push(I::LocalSet(slot));
        Ok(slot)
    }

    pub(in super::super) fn numeric_option(
        &mut self,
        ty: Type,
        value: u32,
        failure: Option<u32>,
        always_none: bool,
    ) -> Result<(), String> {
        let payload_ty = self
            .types
            .option_parts(ty)
            .ok_or("expected numeric Option")?;
        let frame = self.zeroed_frame_value(ty)?;
        if !always_none {
            if let Some(slot) = failure {
                self.push(I::LocalGet(slot));
                self.push(I::I32Eqz);
                self.push(I::If(BlockType::Empty));
            }
            self.frame_address(frame)?;
            self.push(I::I32Const(1));
            self.push(I::I32Store(memory::memarg(0)));
            let offset = memory::variant_payload_offset(self.types, ty)?;
            self.frame_address(
                frame
                    .checked_add(offset)
                    .ok_or("numeric Option offset overflow")?,
            )?;
            self.push(I::LocalGet(value));
            self.store_value(payload_ty)?;
            if failure.is_some() {
                self.push(I::End);
            }
        }
        self.frame_address(frame)?;
        self.load_value(ty)
    }

    pub(in super::super) fn convert_scalar(
        &mut self,
        mode: Mode,
        target: Type,
        result: Type,
        value: &Expression,
    ) -> Result<(), String> {
        let src = integer(value.ty)?;
        self.expr(value)?;
        self.widen(src);
        let fail = if let Type::Float(f) = target {
            if mode != Mode::Round(Rounding::NearestEven) {
                return Err("unsupported direct-wasm integer-to-float conversion mode".into());
            }
            self.push(match (f.bits(), src.signed) {
                (32, true) => I::F32ConvertI64S,
                (32, false) => I::F32ConvertI64U,
                (_, true) => I::F64ConvertI64S,
                (_, false) => I::F64ConvertI64U,
            });
            None
        } else {
            let dst = integer(target)?;
            let fail = if mode.checked() {
                Some(self.fresh_failure()?)
            } else {
                None
            };
            if mode != Mode::Truncate && src != dst {
                let n = self.temp(ValType::I64)?;
                self.push(I::LocalTee(n));
                self.check_range(n, src, dst, fail);
            }
            self.narrow(dst);
            fail
        };
        if mode.checked() {
            let slot = self.temp(layout(self.types, target)?.ok_or("void numeric conversion")?)?;
            self.push(I::LocalSet(slot));
            self.numeric_option(result, slot, fail, false)?;
        }
        Ok(())
    }

    pub(super) fn numeric_intrinsic(
        &mut self,
        name: &str,
        args: &[Expression],
        ty: Type,
    ) -> Result<(), String> {
        match (name, args) {
            ("to_bits" | "from_bits", [value]) => {
                self.expr(value)?;
                self.push(match (name, layout(self.types, value.ty)?) {
                    ("to_bits", Some(ValType::F64)) => I::I64ReinterpretF64,
                    ("to_bits", Some(ValType::F32)) => I::I32ReinterpretF32,
                    ("from_bits", Some(ValType::I64)) => I::F64ReinterpretI64,
                    ("from_bits", Some(ValType::I32)) => I::F32ReinterpretI32,
                    _ => return Err("invalid floating-point bit conversion".into()),
                });
            }
            ("is_ok" | "value_or", [subject, ..]) => {
                let slot = self.snapshot(subject)?;
                let fallback = if let Some(value) = args.get(1) {
                    Some(self.snapshot(value)?)
                } else {
                    None
                };
                self.variant_tag(slot, subject.ty);
                if let Some(fallback) = fallback {
                    self.push(I::If(BlockType::Result(
                        layout(self.types, ty)?.ok_or("void numeric payload")?,
                    )));
                    self.single_payload(slot, subject.ty, ty)?;
                    self.push(I::Else);
                    self.push(I::LocalGet(fallback));
                    self.push(I::End);
                }
            }
            ("checked_add" | "checked_mul" | "checked_sub", [left, right]) => {
                let int = integer(left.ty)?;
                let failure = self.fresh_failure()?;
                self.expr(left)?;
                self.widen(int);
                self.expr(right)?;
                self.widen(int);
                let op = match name {
                    "checked_add" => "+",
                    "checked_mul" => "*",
                    _ => "-",
                };
                self.arithmetic(op, int, true, Some(failure))?;
                self.narrow(int);
                let slot = self.temp(layout(self.types, left.ty)?.ok_or("void integer")?)?;
                self.push(I::LocalSet(slot));
                self.numeric_option(ty, slot, Some(failure), false)?;
            }
            _ => return Err(format!("unsupported direct-wasm intrinsic {name}")),
        }
        Ok(())
    }
}

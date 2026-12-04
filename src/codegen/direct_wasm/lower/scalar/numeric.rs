use super::{Expression, I, Lowerer, Mode, Type, ValType, integer};
use crate::arithmetic::bitops::Operation as BitOp;
use crate::arithmetic::convert::Rounding;
use crate::arithmetic::float::Format;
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
            let offset = memory::variant_payload_offset(self.arch, self.types, ty)?;
            self.frame_address_with_offset(frame, offset)?;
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
        let fail = if mode.checked() {
            Some(self.fresh_failure()?)
        } else {
            None
        };
        match (value.ty, target) {
            (Type::Float(src), Type::Float(dst)) => {
                self.float_to_float(value, src, dst, mode, fail)?;
            }
            (Type::Float(src), _) => self.float_to_int(value, src, integer(target)?, mode, fail)?,
            (_, Type::Float(dst)) => {
                self.int_to_float(value, integer(value.ty)?, dst, mode, fail)?;
            }
            _ => {
                let src = integer(value.ty)?;
                let dst = integer(target)?;
                self.expr(value)?;
                self.widen(src);
                if mode != Mode::Truncate && super::needs_range_check(src, dst) {
                    let n = self.temp(ValType::I64)?;
                    self.push(I::LocalTee(n));
                    self.check_range(n, src, dst, fail);
                }
                self.narrow(dst);
            }
        }
        if mode.checked() {
            let slot = self
                .temp(layout(self.arch, self.types, target)?.ok_or("void numeric conversion")?)?;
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
        if let Some(op) = BitOp::parse(name) {
            return self.bit_operation(op, args);
        }
        match (name, args) {
            ("fma", [a, b, c]) => {
                self.expr(a)?;
                self.expr(b)?;
                self.expr(c)?;
                self.push(I::Call(if ty == Type::Float(Format::F32) {
                    crate::codegen::direct_wasm::FMA_F32
                } else {
                    crate::codegen::direct_wasm::FMA_F64
                }));
            }
            ("is_nan" | "is_inf" | "signbit", [value]) => {
                let Type::Float(format) = value.ty else {
                    return Err("expected float".into());
                };
                self.expr(value)?;
                self.float_bits(format);
                if name == "signbit" {
                    self.push(I::I64Const(i64::from(format.bits() - 1)));
                    self.push(I::I64ShrU);
                    self.push(I::I32WrapI64);
                } else {
                    self.push(I::I64Const((sign_mask(format) - 1).cast_signed()));
                    self.push(I::I64And);
                    self.push(I::I64Const(infinity(format).cast_signed()));
                    self.push(if name == "is_nan" {
                        I::I64GtU
                    } else {
                        I::I64Eq
                    });
                }
            }
            ("to_bits" | "from_bits", [value]) => {
                self.expr(value)?;
                self.push(match (name, layout(self.arch, self.types, value.ty)?) {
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
                        layout(self.arch, self.types, ty)?.ok_or("void numeric payload")?,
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
                let slot =
                    self.temp(layout(self.arch, self.types, left.ty)?.ok_or("void integer")?)?;
                self.push(I::LocalSet(slot));
                self.numeric_option(ty, slot, Some(failure), false)?;
            }
            _ => return Err(format!("unsupported direct-wasm intrinsic {name}")),
        }
        Ok(())
    }
    fn bit_operation(&mut self, op: BitOp, args: &[Expression]) -> Result<(), String> {
        let ty = integer(args[0].ty)?;
        let bits = i64::from(ty.bits);
        self.expr(&args[0])?;
        self.widen(ty);
        match op {
            BitOp::Leading => {
                self.push(I::I64Clz);
                self.push(I::I64Const(64 - bits));
                self.push(I::I64Sub);
            }
            BitOp::Trailing => {
                let value = self.temp(ValType::I64)?;
                self.push(I::LocalTee(value));
                self.push(I::I64Ctz);
                self.push(I::I64Const(bits));
                self.push(I::LocalGet(value));
                self.push(I::I64Eqz);
                self.push(I::I32Eqz);
                self.push(I::Select);
            }
            BitOp::Ones => self.push(I::I64Popcnt),
            BitOp::Swap => {
                let value = self.temp(ValType::I64)?;
                self.push(I::LocalSet(value));
                self.push(I::I64Const(0));
                for source in (0..bits).step_by(8) {
                    self.push(I::LocalGet(value));
                    self.push(I::I64Const(source));
                    self.push(I::I64ShrU);
                    self.push(I::I64Const(255));
                    self.push(I::I64And);
                    self.push(I::I64Const(bits - 8 - source));
                    self.push(I::I64Shl);
                    self.push(I::I64Or);
                }
            }
            BitOp::Left | BitOp::Right => {
                self.expr(&args[1])?;
                self.widen(integer(args[1].ty)?);
                if bits == 64 {
                    self.push(if matches!(op, BitOp::Left) {
                        I::I64Rotl
                    } else {
                        I::I64Rotr
                    });
                } else {
                    self.push(I::I64Const(bits - 1));
                    self.push(I::I64And);
                    let shift = self.temp(ValType::I64)?;
                    let value = self.temp(ValType::I64)?;
                    self.push(I::LocalSet(shift));
                    self.push(I::LocalTee(value));
                    self.push(I::LocalGet(shift));
                    let left = matches!(op, BitOp::Left);
                    self.push(if left { I::I64Shl } else { I::I64ShrU });
                    self.push(I::LocalGet(value));
                    self.push(I::I64Const(bits));
                    self.push(I::LocalGet(shift));
                    self.push(I::I64Sub);
                    self.push(if left { I::I64ShrU } else { I::I64Shl });
                    self.push(I::I64Or);
                }
            }
        }
        if op.counts() {
            self.push(I::I32WrapI64);
        } else {
            self.narrow(ty);
        }
        Ok(())
    }

    fn float_to_int(
        &mut self,
        value: &Expression,
        src: Format,
        dst: crate::arithmetic::integer::Integer,
        mode: Mode,
        failure: Option<u32>,
    ) -> Result<(), String> {
        self.expr(value)?;
        if src == Format::F32 {
            self.push(I::F64PromoteF32);
        }
        let original = self.temp(ValType::F64)?;
        self.push(I::LocalTee(original));
        self.push(match mode {
            Mode::Exact | Mode::Assert | Mode::Round(Rounding::TowardZero) => I::F64Trunc,
            Mode::Round(Rounding::NearestEven) => I::F64Nearest,
            Mode::Truncate => return Err("truncate requires integer source and destination".into()),
            Mode::Round(Rounding::TowardPositive) => I::F64Ceil,
            Mode::Round(Rounding::TowardNegative) => I::F64Floor,
        });
        let rounded = self.temp(ValType::F64)?;
        self.push(I::LocalTee(rounded));
        let limit = 2.0_f64.powi(i32::from(dst.bits - u8::from(dst.signed)));
        self.push(I::F64Const((if dst.signed { -limit } else { 0.0 }).into()));
        self.push(I::F64Ge);
        self.push(I::LocalGet(rounded));
        self.push(I::F64Const(limit.into()));
        self.push(I::F64Lt);
        self.push(I::I32And);
        if matches!(mode, Mode::Exact | Mode::Assert) {
            self.push(I::LocalGet(original));
            self.push(I::LocalGet(rounded));
            self.push(I::F64Eq);
            self.push(I::I32And);
        }
        self.push(I::If(BlockType::Result(ValType::I64)));
        self.push(I::LocalGet(rounded));
        self.push(if dst.signed {
            I::I64TruncF64S
        } else {
            I::I64TruncF64U
        });
        self.push(I::Else);
        self.push(I::I32Const(1));
        self.overflow_if(failure);
        self.push(I::I64Const(0));
        self.push(I::End);
        self.narrow(dst);
        Ok(())
    }

    fn int_to_float(
        &mut self,
        value: &Expression,
        src: crate::arithmetic::integer::Integer,
        dst: Format,
        mode: Mode,
        failure: Option<u32>,
    ) -> Result<(), String> {
        self.expr(value)?;
        self.widen(src);
        let nearest = match (dst, src.signed) {
            (Format::F32, true) => I::F32ConvertI64S,
            (Format::F32, false) => I::F32ConvertI64U,
            (Format::F64, true) => I::F64ConvertI64S,
            (Format::F64, false) => I::F64ConvertI64U,
        };
        let precision = i64::from(dst.fraction_bits() + 1);
        if mode == Mode::Round(Rounding::NearestEven) || i64::from(src.bits) <= precision {
            self.push(nearest);
            return Ok(());
        }
        let original = self.temp(ValType::I64)?;
        let negative = self.temp(ValType::I32)?;
        self.push(I::LocalSet(original));
        if src.signed {
            self.push(I::LocalGet(original));
            self.push(I::I64Const(0));
            self.push(I::I64LtS);
            self.push(I::LocalSet(negative));
        }
        self.push(I::I64Const(0));
        self.push(I::LocalGet(original));
        self.push(I::I64Sub);
        self.push(I::LocalGet(original));
        self.push(I::LocalGet(negative));
        self.push(I::Select);
        let magnitude = self.temp(ValType::I64)?;
        self.push(I::LocalTee(magnitude));
        self.push(I::I64Clz);
        let leading = self.temp(ValType::I64)?;
        self.push(I::LocalTee(leading));
        self.push(I::I64Const(64 - precision));
        self.push(I::I64LtU);
        self.push(I::If(BlockType::Result(ValType::I64)));
        self.push(I::I64Const(64 - precision));
        self.push(I::LocalGet(leading));
        self.push(I::I64Sub);
        self.push(I::Else);
        self.push(I::I64Const(0));
        self.push(I::End);
        let shift = self.temp(ValType::I64)?;
        self.push(I::LocalSet(shift));
        self.push(I::LocalGet(magnitude));
        self.push(I::LocalGet(shift));
        self.push(I::I64ShrU);
        self.push(I::LocalGet(shift));
        self.push(I::I64Shl);
        let truncated = self.temp(ValType::I64)?;
        self.push(I::LocalTee(truncated));
        self.push(I::LocalGet(magnitude));
        self.push(I::I64Ne);
        let inexact = self.temp(ValType::I32)?;
        self.push(I::LocalSet(inexact));
        if matches!(mode, Mode::Exact | Mode::Assert) {
            self.push(I::LocalGet(inexact));
            self.overflow_if(failure);
            self.push(I::LocalGet(original));
            self.push(nearest);
            return Ok(());
        }
        self.push(I::LocalGet(truncated));
        self.push(if dst == Format::F32 {
            I::F32ConvertI64U
        } else {
            I::F64ConvertI64U
        });
        self.float_bits(dst);
        if matches!(
            mode,
            Mode::Round(Rounding::TowardNegative | Rounding::TowardPositive)
        ) {
            self.push(I::LocalGet(negative));
            if mode == Mode::Round(Rounding::TowardPositive) {
                self.push(I::I32Eqz);
            }
            self.push(I::LocalGet(inexact));
            self.push(I::I32And);
            self.push(I::I64ExtendI32U);
            self.push(I::I64Add);
        }
        self.apply_float_sign(dst, negative);
        Ok(())
    }

    fn float_to_float(
        &mut self,
        value: &Expression,
        src: Format,
        dst: Format,
        mode: Mode,
        failure: Option<u32>,
    ) -> Result<(), String> {
        self.expr(value)?;
        self.float_bits(src);
        let bits = self.temp(ValType::I64)?;
        self.push(I::LocalTee(bits));
        self.push(I::I64Const(i64::from(src.bits() - 1)));
        self.push(I::I64ShrU);
        self.push(I::I32WrapI64);
        let negative = self.temp(ValType::I32)?;
        self.push(I::LocalSet(negative));
        self.push(I::LocalGet(bits));
        self.push(I::I64Const((sign_mask(src) - 1).cast_signed()));
        self.push(I::I64And);
        let magnitude = self.temp(ValType::I64)?;
        self.push(I::LocalTee(magnitude));
        self.push(I::I64Const(infinity(src).cast_signed()));
        self.push(I::I64GtU);
        self.push(I::If(BlockType::Result(ValType::I64)));
        if matches!(mode, Mode::Exact | Mode::Assert) {
            self.push(I::I32Const(1));
            self.overflow_if(failure);
        }
        self.push(I::I64Const(
            (infinity(dst) | (1 << (dst.fraction_bits() - 1))).cast_signed(),
        ));
        self.push(I::Else);
        self.push(I::LocalGet(magnitude));
        if src != dst {
            self.float_from_bits(src);
            if dst == Format::F64 {
                self.push(I::F64PromoteF32);
                self.float_bits(dst);
            } else {
                let original = self.temp(ValType::F64)?;
                self.push(I::LocalTee(original));
                self.push(I::F32DemoteF64);
                let result = self.temp(ValType::F32)?;
                self.push(I::LocalTee(result));
                self.float_bits(dst);
                if matches!(mode, Mode::Exact | Mode::Assert) {
                    self.push(I::LocalGet(result));
                    self.push(I::F64PromoteF32);
                    self.push(I::LocalGet(original));
                    self.push(I::F64Ne);
                    self.overflow_if(failure);
                } else if let Mode::Round(rounding) = mode
                    && rounding != Rounding::NearestEven
                {
                    match rounding {
                        Rounding::TowardPositive => {
                            self.push(I::LocalGet(negative));
                            self.push(I::I32Eqz);
                        }
                        Rounding::TowardNegative => self.push(I::LocalGet(negative)),
                        _ => self.push(I::I32Const(0)),
                    }
                    self.push(I::If(BlockType::Result(ValType::I64)));
                    self.push(I::LocalGet(result));
                    self.push(I::F64PromoteF32);
                    self.push(I::LocalGet(original));
                    self.push(I::F64Lt);
                    self.push(I::I64ExtendI32U);
                    self.push(I::Else);
                    self.push(I::LocalGet(result));
                    self.push(I::F64PromoteF32);
                    self.push(I::LocalGet(original));
                    self.push(I::F64Gt);
                    self.push(I::I64ExtendI32U);
                    self.push(I::I64Const(-1));
                    self.push(I::I64Mul);
                    self.push(I::End);
                    self.push(I::I64Add);
                }
            }
        }
        self.push(I::End);
        self.apply_float_sign(dst, negative);
        Ok(())
    }

    fn float_bits(&mut self, format: Format) {
        if format == Format::F32 {
            self.push(I::I32ReinterpretF32);
            self.push(I::I64ExtendI32U);
        } else {
            self.push(I::I64ReinterpretF64);
        }
    }

    fn float_from_bits(&mut self, format: Format) {
        if format == Format::F32 {
            self.push(I::I32WrapI64);
            self.push(I::F32ReinterpretI32);
        } else {
            self.push(I::F64ReinterpretI64);
        }
    }

    fn apply_float_sign(&mut self, format: Format, sign: u32) {
        self.push(I::LocalGet(sign));
        self.push(I::I64ExtendI32U);
        self.push(I::I64Const(i64::from(format.bits() - 1)));
        self.push(I::I64Shl);
        self.push(I::I64Or);
        self.float_from_bits(format);
    }
}

fn sign_mask(format: Format) -> u64 {
    1 << (format.bits() - 1)
}

fn infinity(format: Format) -> u64 {
    sign_mask(format) - (1 << format.fraction_bits())
}

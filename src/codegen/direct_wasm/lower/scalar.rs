mod numeric;
use super::{E, Expression, I, Lowerer, Type, ValType};
use crate::arithmetic::convert::Mode;
use crate::arithmetic::integer::Integer;
use wasm_encoder::BlockType;

fn integer(ty: Type) -> Result<Integer, String> {
    match ty {
        Type::Integer(i) if matches!(i.bits, 8 | 16 | 32 | 64) => Ok(i),
        _ => Err(format!(
            "direct-wasm requires a standard integer, got {}",
            ty.name()
        )),
    }
}

#[derive(Clone, Copy)]
enum Operand<'a> {
    Expression(&'a Expression),
    Saved(&'a Expression, u32),
}

impl<'a> Operand<'a> {
    fn expression(self) -> &'a Expression {
        match self {
            Self::Expression(value) | Self::Saved(value, _) => value,
        }
    }

    fn ty(self) -> Type {
        self.expression().ty
    }

    fn emit(self, lower: &mut Lowerer<'_>) -> Result<(), String> {
        match self {
            Self::Expression(value) => lower.expr(value),
            Self::Saved(_, slot) => {
                lower.push(I::LocalGet(slot));
                Ok(())
            }
        }
    }

    fn count_in_range(self, bits: u8) -> bool {
        matches!(self, Self::Expression(Expression { kind: super::E::Integer(n), .. })
            if n.parse::<u64>().is_ok_and(|count| count < u64::from(bits)))
    }
}

fn needs_range_check(source: Integer, target: Integer) -> bool {
    source.signed && (!target.signed || source.bits > target.bits) || source.max() > target.max()
}

impl Lowerer<'_> {
    pub(super) fn integer_literal(&mut self, ty: Type, literal: &str) -> Result<(), String> {
        self.push(Self::integer_instruction(ty, literal)?);
        Ok(())
    }

    pub(super) fn integer_instruction(ty: Type, literal: &str) -> Result<I<'static>, String> {
        if integer(ty)?.bits == 64 {
            let n = literal
                .parse::<i64>()
                .or_else(|_| literal.parse::<u64>().map(u64::cast_signed));
            Ok(I::I64Const(
                n.map_err(|_| "invalid wasm64 integer literal")?,
            ))
        } else {
            let n = literal
                .parse::<i32>()
                .or_else(|_| literal.parse::<u32>().map(u32::cast_signed));
            Ok(I::I32Const(
                n.map_err(|_| "invalid wasm32 integer literal")?,
            ))
        }
    }

    pub(super) fn normalize(&mut self, ty: Integer) {
        match (ty.bits, ty.signed) {
            (8, true) => self.push(I::I32Extend8S),
            (16, true) => self.push(I::I32Extend16S),
            (8 | 16, false) => {
                self.push(I::I32Const((1 << ty.bits) - 1));
                self.push(I::I32And);
            }
            _ => {}
        }
    }

    fn widen(&mut self, ty: Integer) {
        if ty.bits != 64 {
            self.push(if ty.signed {
                I::I64ExtendI32S
            } else {
                I::I64ExtendI32U
            });
        }
    }

    fn narrow(&mut self, ty: Integer) {
        if ty.bits != 64 {
            self.push(I::I32WrapI64);
            self.normalize(ty);
        }
    }

    // The local contains a sign- or zero-extended source. This also checks the
    // i64/u64 sign boundary without losing the high bit to an intermediate cast.
    fn check_range(&mut self, local: u32, source: Integer, target: Integer, failure: Option<u32>) {
        if source.signed && (!target.signed || source.bits > target.bits) {
            self.push(I::LocalGet(local));
            self.push(I::I64Const(if target.signed {
                -(1_i64 << (target.bits - 1))
            } else {
                0
            }));
            self.push(I::I64LtS);
            self.overflow_if(failure);
        }
        if source.max() > target.max() {
            self.push(I::LocalGet(local));
            let upper = u64::try_from(target.max()).expect("supported integer fits in u64");
            self.push(I::I64Const(upper.cast_signed()));
            self.push(if source.signed { I::I64GtS } else { I::I64GtU });
            self.overflow_if(failure);
        }
    }

    pub(super) fn unary_scalar(&mut self, op: &str, value: &Expression) -> Result<(), String> {
        if let Type::Float(f) = value.ty {
            if op != "-" {
                return Err(format!("unsupported floating unary operator {op}"));
            }
            self.expr(value)?;
            self.push(if f.bits() == 32 { I::F32Neg } else { I::F64Neg });
            return Ok(());
        }
        let ty = integer(value.ty)?;
        match op {
            "~" => {
                self.expr(value)?;
                if ty.bits <= 32 {
                    self.push(I::I32Const(-1));
                    self.push(I::I32Xor);
                    self.normalize(ty);
                } else {
                    self.push(I::I64Const(-1));
                    self.push(I::I64Xor);
                }
            }
            "-" => {
                self.push(I::I64Const(0));
                self.expr(value)?;
                self.widen(ty);
                self.arithmetic("-", ty, self.checks, None)?;
                self.narrow(ty);
            }
            _ => return Err(format!("direct-wasm does not support unary operator {op}")),
        }
        Ok(())
    }

    pub(super) fn scalar_binary_value(
        &mut self,
        op: &str,
        ty: Type,
        right: &Expression,
    ) -> Result<(), String> {
        if let Type::Float(f) = ty {
            self.expr(right)?;
            return self.float_binary(op, f.bits());
        }
        if super::pointer(self.types, ty) {
            self.expr(right)?;
            self.push(match op {
                "==" => self.arch.ptr_eq(),
                "!=" => self.arch.ptr_ne(),
                _ => return Err(format!("unsupported direct-wasm pointer operator {op}")),
            });
            return Ok(());
        }
        if ty == Type::Bool {
            match op {
                "&&" | "||" => {
                    self.push(I::If(BlockType::Result(ValType::I32)));
                    if op == "&&" {
                        self.expr(right)?;
                    } else {
                        self.push(I::I32Const(1));
                    }
                    self.push(I::Else);
                    if op == "||" {
                        self.expr(right)?;
                    } else {
                        self.push(I::I32Const(0));
                    }
                    self.push(I::End);
                }
                "==" | "!=" => {
                    self.expr(right)?;
                    self.push(if op == "==" { I::I32Eq } else { I::I32Ne });
                }
                _ => return Err(format!("unsupported direct-wasm boolean operator {op}")),
            }
            return Ok(());
        }
        self.binary_integer(
            op,
            integer(ty)?,
            Operand::Expression(right),
            self.checks,
            self.checks,
        )
    }

    pub(super) fn numeric_scalar(
        &mut self,
        name: &str,
        args: &[Expression],
        ty: Type,
    ) -> Result<(), String> {
        if !name.starts_with("wrapping_") {
            return self.numeric_intrinsic(name, args, ty);
        }
        if let ("wrapping_neg", [value]) = (name, args) {
            let ty = integer(value.ty)?;
            self.push(I::I64Const(0));
            self.expr(value)?;
            self.widen(ty);
            self.push(I::I64Sub);
            self.narrow(ty);
            return Ok(());
        }
        let [left, right] = args else {
            return Err(format!("unsupported direct-wasm intrinsic {name}"));
        };
        let op = match name {
            "wrapping_add" => "+",
            "wrapping_sub" => "-",
            "wrapping_mul" => "*",
            "wrapping_div" => "/",
            "wrapping_rem" => "%",
            "wrapping_shl" => "<<",
            "wrapping_shr" => ">>",
            _ => return Err(format!("unsupported direct-wasm intrinsic {name}")),
        };
        self.expr(left)?;
        self.binary_integer(
            op,
            integer(left.ty)?,
            Operand::Expression(right),
            false,
            true,
        )
    }

    pub(super) fn compound_scalar_value(
        &mut self,
        op: &str,
        ty: Type,
        rhs: &Expression,
        rhs_slot: u32,
    ) -> Result<(), String> {
        if let Type::Float(f) = ty {
            self.push(I::LocalGet(rhs_slot));
            return self.float_binary(op, f.bits());
        }
        self.binary_integer(
            op,
            integer(ty)?,
            Operand::Saved(rhs, rhs_slot),
            self.checks,
            self.checks,
        )
    }

    fn binary_integer(
        &mut self,
        op: &str,
        ty: Integer,
        right: Operand<'_>,
        overflow: bool,
        check_count: bool,
    ) -> Result<(), String> {
        let rhs = integer(right.ty())?;
        if matches!(op, "<<" | ">>") {
            return self.shift(op, ty, right, rhs, overflow, check_count);
        }
        // Keep common 32-bit wrapping operations and comparisons native-width.
        if ty.bits <= 32 && rhs.bits <= 32 {
            let instruction = match (op, ty.signed) {
                ("==", _) => Some(I::I32Eq),
                ("!=", _) => Some(I::I32Ne),
                ("<", true) => Some(I::I32LtS),
                ("<", false) => Some(I::I32LtU),
                (">", true) => Some(I::I32GtS),
                (">", false) => Some(I::I32GtU),
                ("<=", true) => Some(I::I32LeS),
                ("<=", false) => Some(I::I32LeU),
                (">=", true) => Some(I::I32GeS),
                (">=", false) => Some(I::I32GeU),
                ("+", _) if !overflow => Some(I::I32Add),
                ("-", _) if !overflow => Some(I::I32Sub),
                ("*", _) if !overflow => Some(I::I32Mul),
                ("&", _) => Some(I::I32And),
                ("|", _) => Some(I::I32Or),
                ("^", _) => Some(I::I32Xor),
                _ => None,
            };
            if let Some(i) = instruction {
                right.emit(self)?;
                self.push(i);
                if matches!(op, "+" | "-" | "*") {
                    self.normalize(ty);
                }
                return Ok(());
            }
        }
        self.widen(ty);
        if matches!(op, "+" | "-" | "*" | "/" | "%") {
            self.arithmetic_rhs(op, ty, right, overflow, None)?;
            self.narrow(ty);
            return Ok(());
        }
        right.emit(self)?;
        self.widen(rhs);
        let comparison = match (op, ty.signed) {
            ("==", _) => Some(I::I64Eq),
            ("!=", _) => Some(I::I64Ne),
            ("<", true) => Some(I::I64LtS),
            ("<", false) => Some(I::I64LtU),
            (">", true) => Some(I::I64GtS),
            (">", false) => Some(I::I64GtU),
            ("<=", true) => Some(I::I64LeS),
            ("<=", false) => Some(I::I64LeU),
            (">=", true) => Some(I::I64GeS),
            (">=", false) => Some(I::I64GeU),
            _ => None,
        };
        if let Some(i) = comparison {
            self.push(i);
            return Ok(());
        }
        match op {
            "&" => self.push(I::I64And),
            "|" => self.push(I::I64Or),
            "^" => self.push(I::I64Xor),
            _ => return Err(format!("unsupported direct-wasm binary operator {op}")),
        }
        self.narrow(ty);
        Ok(())
    }

    fn shift(
        &mut self,
        op: &str,
        ty: Integer,
        right: Operand<'_>,
        rhs: Integer,
        overflow: bool,
        check_count: bool,
    ) -> Result<(), String> {
        use super::Arch::{Wasm32, Wasm64};
        let width = if ty.bits == 64 { Wasm64 } else { Wasm32 };
        let count_width = if rhs.bits == 64 { Wasm64 } else { Wasm32 };
        let left = if op == "<<" && overflow {
            let left = self.temp(width.ptr_val_type())?;
            self.push(I::LocalTee(left));
            Some(left)
        } else {
            None
        };
        right.emit(self)?;
        let in_range = right.count_in_range(ty.bits);
        if check_count && !in_range {
            let count = self.temp(count_width.ptr_val_type())?;
            self.push(I::LocalTee(count));
            self.push(count_width.ptr_const(u32::from(ty.bits)));
            self.push(count_width.ptr_ge_u());
            self.trap_if();
            self.push(I::LocalGet(count));
        }
        match (width, count_width) {
            (Wasm32, Wasm64) => self.push(I::I32WrapI64),
            (Wasm64, Wasm32) => self.widen(rhs),
            _ => {}
        }
        let right_shift = match (width, ty.signed) {
            (Wasm32, true) => I::I32ShrS,
            (Wasm32, false) => I::I32ShrU,
            (Wasm64, true) => I::I64ShrS,
            (Wasm64, false) => I::I64ShrU,
        };
        // With checks off the original count wraps modulo 64. For i32
        // results its upper half produces zero or the sign bits.
        let unchecked = if width == Wasm32 && !check_count && !in_range {
            let count = self.temp(ValType::I32)?;
            self.push(I::LocalTee(count));
            if op == ">>" && ty.signed {
                self.push(I::I32Const(31));
                self.low_shift_half(count);
                self.push(I::Select);
                None
            } else {
                Some(count)
            }
        } else {
            None
        };
        let checked_count = if left.is_some() {
            let count = self.temp(width.ptr_val_type())?;
            self.push(I::LocalTee(count));
            Some(count)
        } else {
            None
        };
        self.push(if op == "<<" {
            width.ptr_shl()
        } else {
            right_shift.clone()
        });
        if let Some(count) = unchecked {
            self.push(I::I32Const(0));
            self.low_shift_half(count);
            self.push(I::Select);
        }
        self.normalize(ty);
        if let Some((left, count)) = left.zip(checked_count) {
            let result = self.temp(width.ptr_val_type())?;
            self.push(I::LocalTee(result));
            self.push(I::LocalGet(count));
            self.push(right_shift);
            self.push(I::LocalGet(left));
            self.push(width.ptr_ne());
            self.trap_if();
            self.push(I::LocalGet(result));
        }
        Ok(())
    }

    fn low_shift_half(&mut self, count: u32) {
        self.push(I::LocalGet(count));
        self.push(I::I32Const(32));
        self.push(I::I32And);
        self.push(I::I32Eqz);
    }

    fn arithmetic_rhs(
        &mut self,
        op: &str,
        ty: Integer,
        right: Operand<'_>,
        checked: bool,
        failure: Option<u32>,
    ) -> Result<(), String> {
        if op == "*"
            && checked
            && ty.bits == 64
            && let Some(value) = self.integer_value(right.expression())
        {
            return self.multiply_constant(ty, value, failure);
        }
        right.emit(self)?;
        self.widen(integer(right.ty())?);
        self.arithmetic(op, ty, checked, failure)
    }

    pub(super) fn evaluated_integer(&self, expr: &Expression) -> Option<Expression> {
        let ty = integer(expr.ty).ok()?;
        let value = self.integer_value(expr)?;
        let literal = if ty.signed {
            value.to_string()
        } else {
            value.cast_unsigned().to_string()
        };
        Some(Expression {
            source_offset: None,
            ty: expr.ty,
            kind: E::Integer(literal),
        })
    }

    // Use checked evaluation in every profile so skipping the expression
    // preserves both its value and any runtime traps from its evaluation.
    fn integer_value(&self, expr: &Expression) -> Option<i64> {
        let ty = integer(expr.ty).ok()?;
        if let Some(literal) = self.integer_constant(expr) {
            return match Self::integer_instruction(expr.ty, literal).ok()? {
                I::I64Const(value) => Some(value),
                I::I32Const(value) if ty.signed => Some(i64::from(value)),
                I::I32Const(value) => Some(i64::from(value.cast_unsigned())),
                _ => None,
            };
        }
        let value = match &expr.kind {
            E::Unary(op, inner) if op == "-" && ty.signed => {
                self.integer_value(inner)?.checked_neg()?
            }
            E::Unary(op, inner) if op == "-" && self.integer_value(inner)? == 0 => 0,
            E::Unary(op, inner) if op == "~" => {
                let bits = !self.integer_value(inner)?;
                if ty.signed {
                    bits
                } else {
                    (bits.cast_unsigned() & (u64::MAX >> (64 - ty.bits))).cast_signed()
                }
            }
            E::Binary(op, left, right) => {
                let a = self.integer_value(left)?;
                let b = self.integer_value(right)?;
                let shift = || u32::try_from(b).ok().filter(|&n| n < u32::from(ty.bits));
                match op.as_str() {
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    "<<" if ty.signed => {
                        let n = shift()?;
                        a.checked_shl(n).filter(|&value| value >> n == a)?
                    }
                    "<<" => {
                        let n = shift()?;
                        let a = a.cast_unsigned();
                        a.checked_shl(n)
                            .filter(|&value| value >> n == a)?
                            .cast_signed()
                    }
                    ">>" if ty.signed => a.checked_shr(shift()?)?,
                    ">>" => a.cast_unsigned().checked_shr(shift()?)?.cast_signed(),
                    op if ty.signed => match op {
                        "+" => a.checked_add(b)?,
                        "-" => a.checked_sub(b)?,
                        "*" => a.checked_mul(b)?,
                        "/" => a.checked_div(b)?,
                        "%" => a.checked_rem(b)?,
                        _ => return None,
                    },
                    op => {
                        let (a, b) = (a.cast_unsigned(), b.cast_unsigned());
                        match op {
                            "+" => a.checked_add(b)?,
                            "-" => a.checked_sub(b)?,
                            "*" => a.checked_mul(b)?,
                            "/" => a.checked_div(b)?,
                            "%" => a.checked_rem(b)?,
                            _ => return None,
                        }
                        .cast_signed()
                    }
                }
            }
            _ => return None,
        };
        let unused = 64 - ty.bits;
        let fits = if ty.signed {
            value.wrapping_shl(u32::from(unused)) >> unused == value
        } else {
            value.cast_unsigned() <= u64::MAX >> unused
        };
        fits.then_some(value)
    }

    fn multiply_constant(
        &mut self,
        ty: Integer,
        value: i64,
        failure: Option<u32>,
    ) -> Result<(), String> {
        if matches!(value, 0 | 1) {
            self.push(I::I64Const(value));
            self.push(I::I64Mul);
            return Ok(());
        }
        let left = self.temp(ValType::I64)?;
        self.push(I::LocalTee(left));
        self.push(I::I64Const(value));
        self.push(I::I64Mul);
        self.push(I::LocalGet(left));
        if !ty.signed {
            self.push(I::I64Const(
                (u64::MAX / value.cast_unsigned()).cast_signed(),
            ));
            self.push(I::I64GtU);
        } else if value == -1 {
            self.push(I::I64Const(i64::MIN));
            self.push(I::I64Eq);
        } else {
            let (lo, hi) = if value > 0 {
                (i64::MIN / value, i64::MAX / value)
            } else {
                (i64::MAX / value, i64::MIN / value)
            };
            self.push(I::I64Const(hi));
            self.push(I::I64GtS);
            self.push(I::LocalGet(left));
            self.push(I::I64Const(lo));
            self.push(I::I64LtS);
            self.push(I::I32Or);
        }
        self.overflow_if(failure);
        Ok(())
    }

    fn arithmetic(
        &mut self,
        op: &str,
        ty: Integer,
        checked: bool,
        failure: Option<u32>,
    ) -> Result<(), String> {
        let instruction = match (op, ty.signed) {
            ("+", _) => I::I64Add,
            ("-", _) => I::I64Sub,
            ("*", _) => I::I64Mul,
            ("/", true) => I::I64DivS,
            ("/", false) => I::I64DivU,
            ("%", true) => I::I64RemS,
            ("%", false) => I::I64RemU,
            _ => return Err(format!("unsupported direct-wasm arithmetic {op}")),
        };
        if !checked || op == "%" || (op == "/" && ty.bits == 64) {
            if !checked && ty.signed && ty.bits == 64 && op == "/" {
                // The unchecked quotient MIN/-1 wraps; Wasm div_s would trap.
                let rhs = self.temp(ValType::I64)?;
                self.push(I::LocalSet(rhs));
                let lhs = self.temp(ValType::I64)?;
                self.push(I::LocalSet(lhs));
                self.push(I::LocalGet(rhs));
                self.push(I::I64Const(-1));
                self.push(I::I64Eq);
                self.push(I::If(BlockType::Result(ValType::I64)));
                self.push(I::I64Const(0));
                self.push(I::LocalGet(lhs));
                self.push(I::I64Sub);
                self.push(I::Else);
                self.push(I::LocalGet(lhs));
                self.push(I::LocalGet(rhs));
                self.push(instruction);
                self.push(I::End);
            } else {
                self.push(instruction);
            }
            return Ok(());
        }
        if ty.bits < 64 {
            self.push(instruction);
            let result = self.temp(ValType::I64)?;
            self.push(I::LocalTee(result));
            let wide = Integer { bits: 64, ..ty };
            self.check_range(result, wide, ty, failure);
            return Ok(());
        }
        let right = self.temp(ValType::I64)?;
        let left = self.temp(ValType::I64)?;
        let result = self.temp(ValType::I64)?;
        self.push(I::LocalSet(right));
        self.push(I::LocalTee(left));
        self.push(I::LocalGet(right));
        self.push(instruction);
        self.push(I::LocalTee(result));
        if op == "*" {
            self.push(I::LocalGet(right));
            self.push(I::I64Const(0));
            self.push(I::I64Ne);
            self.push(I::If(BlockType::Empty));
            if ty.signed {
                self.push(I::LocalGet(right));
                self.push(I::I64Const(-1));
                self.push(I::I64Eq);
                self.push(I::If(BlockType::Result(ValType::I32)));
                self.push(I::LocalGet(left));
                self.push(I::I64Const(i64::MIN));
                self.push(I::I64Eq);
                self.push(I::Else);
            }
            self.push(I::LocalGet(result));
            self.push(I::LocalGet(right));
            self.push(if ty.signed { I::I64DivS } else { I::I64DivU });
            self.push(I::LocalGet(left));
            self.push(I::I64Ne);
            if ty.signed {
                self.push(I::End);
            }
            self.overflow_if(failure);
            self.push(I::End);
        } else if ty.signed {
            // Overflow of a+b: (a^r)&(b^r); of a-b: (a^b)&(a^r).
            self.push(I::LocalGet(left));
            self.push(I::LocalGet(result));
            self.push(I::I64Xor);
            self.push(I::LocalGet(right));
            self.push(I::LocalGet(if op == "+" { result } else { left }));
            self.push(I::I64Xor);
            self.push(I::I64And);
            self.push(I::I64Const(0));
            self.push(I::I64LtS);
            self.overflow_if(failure);
        } else {
            self.push(I::LocalGet(left));
            self.push(I::LocalGet(if op == "+" { result } else { right }));
            self.push(if op == "+" { I::I64GtU } else { I::I64LtU });
            self.overflow_if(failure);
        }
        Ok(())
    }
}

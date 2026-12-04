mod numeric;
use super::{Expression, I, Lowerer, Type, ValType};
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
    Saved(Type, u32),
}

impl Operand<'_> {
    fn ty(self) -> Type {
        match self {
            Self::Expression(value) => value.ty,
            Self::Saved(ty, _) => ty,
        }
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
}

impl Lowerer<'_> {
    pub(super) fn integer_literal(&mut self, ty: Type, literal: &str) -> Result<(), String> {
        if integer(ty)?.bits == 64 {
            let n = literal
                .parse::<i64>()
                .or_else(|_| literal.parse::<u64>().map(u64::cast_signed));
            self.push(I::I64Const(
                n.map_err(|_| "invalid wasm64 integer literal")?,
            ));
        } else {
            let n = literal
                .parse::<i32>()
                .or_else(|_| literal.parse::<u32>().map(u32::cast_signed));
            self.push(I::I32Const(
                n.map_err(|_| "invalid wasm32 integer literal")?,
            ));
        }
        Ok(())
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
                self.widen(ty);
                self.push(I::I64Const(-1));
                self.push(I::I64Xor);
                self.narrow(ty);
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
        rhs_ty: Type,
        rhs_slot: u32,
    ) -> Result<(), String> {
        if let Type::Float(f) = ty {
            self.push(I::LocalGet(rhs_slot));
            return self.float_binary(op, f.bits());
        }
        self.binary_integer(
            op,
            integer(ty)?,
            Operand::Saved(rhs_ty, rhs_slot),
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
            "<<" | ">>" => self.shift(op, ty, overflow, check_count)?,
            "+" | "-" | "*" | "/" | "%" => self.arithmetic(op, ty, overflow, None)?,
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
        overflow: bool,
        check_count: bool,
    ) -> Result<(), String> {
        let count = self.temp(ValType::I64)?;
        self.push(I::LocalSet(count));
        if check_count {
            self.push(I::LocalGet(count));
            self.push(I::I64Const(i64::from(ty.bits)));
            self.push(I::I64GeU);
            self.trap_if();
        }
        let right_shift = if ty.signed { I::I64ShrS } else { I::I64ShrU };
        if op == "<<" && overflow {
            let left = self.temp(ValType::I64)?;
            self.push(I::LocalTee(left));
            self.push(I::LocalGet(count));
            self.push(I::I64Shl);
            self.narrow(ty);
            self.widen(ty);
            let result = self.temp(ValType::I64)?;
            self.push(I::LocalTee(result));
            self.push(I::LocalGet(count));
            self.push(right_shift);
            self.push(I::LocalGet(left));
            self.push(I::I64Ne);
            self.trap_if();
            self.push(I::LocalGet(result));
        } else {
            self.push(I::LocalGet(count));
            self.push(if op == "<<" { I::I64Shl } else { right_shift });
        }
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

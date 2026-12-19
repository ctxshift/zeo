use super::{
    Eval, Fault, Op, Trap,
    syntax::{Expr, Function, Statement},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Int {
    bits: u8,
    signed: bool,
}

impl Int {
    pub(super) const BOOL: Self = Self::new(1, false);
    pub(super) const INT: Self = Self::new(32, true);

    pub(super) const fn new(bits: u8, signed: bool) -> Self {
        Self { bits, signed }
    }

    pub(super) fn parse(name: &str) -> Option<Self> {
        if name == "bool" {
            return Some(Self::BOOL);
        }
        if name == "int" {
            return Some(Self::INT);
        }
        let (signed, digits) = if let Some(digits) = name.strip_prefix("uint") {
            (false, digits)
        } else {
            (true, name.strip_prefix("int")?)
        };
        let bits = match digits {
            "8_t" => 8,
            "16_t" => 16,
            "32_t" => 32,
            "64_t" => 64,
            _ => return None,
        };
        Some(Self::new(bits, signed))
    }

    pub(super) fn contains(self, number: i128) -> bool {
        let limit = 1 << (self.bits - u8::from(self.signed));
        let min = if self.signed { -limit } else { 0 };
        (min..limit).contains(&number)
    }

    fn convert(self, number: i128) -> Eval<Value> {
        let number = if self == Self::BOOL {
            i128::from(number != 0)
        } else if !self.signed {
            number & ((1 << self.bits) - 1)
        } else if self.contains(number) {
            number
        } else {
            return Err(Fault::OutsideModel(
                "out-of-range conversion to signed C integer",
            ));
        };
        Ok(Value(self, number))
    }

    fn promote(self) -> Self {
        if self.bits < 32 { Self::INT } else { self }
    }

    fn common(self, other: Self) -> Self {
        let a = self.promote();
        let b = other.promote();
        match a.bits.cmp(&b.bits) {
            std::cmp::Ordering::Greater => a,
            std::cmp::Ordering::Less => b,
            std::cmp::Ordering::Equal => Self::new(a.bits, a.signed && b.signed),
        }
    }

    fn arithmetic(self, number: i128) -> Eval<Value> {
        if self.signed && !self.contains(number) {
            return Err(Fault::Undefined("signed C arithmetic overflow"));
        }
        self.convert(number)
    }
}

#[derive(Clone, Copy)]
struct Value(Int, i128);

pub(super) fn run(function: &Function, inputs: &[i128]) -> Eval<i128> {
    let mut slots = vec![None; function.slots];
    for ((slot, ty), &input) in slots.iter_mut().zip(&function.parameters).zip(inputs) {
        *slot = Some(ty.convert(input)?);
    }
    let value = block(&function.body, &mut slots)?
        .ok_or(Fault::Undefined("non-void C function fell through"))?;
    Ok(function.result.convert(value.1)?.1)
}

fn block(statements: &[Statement], slots: &mut [Option<Value>]) -> Eval<Option<Value>> {
    for statement in statements {
        let result = match statement {
            Statement::Store(slot, ty, value) => {
                slots[*slot] = value
                    .as_ref()
                    .map(|e| ty.convert(expr(e, slots)?.1))
                    .transpose()?;
                None
            }
            Statement::If(test, yes, no) => {
                let branch = if expr(test, slots)?.1 != 0 { yes } else { no };
                block(branch, slots)?
            }
            Statement::Block(body) => block(body, slots)?,
            Statement::Return(value) => return expr(value, slots).map(Some),
            Statement::Discard(value) => {
                expr(value, slots)?;
                None
            }
        };
        if result.is_some() {
            return Ok(result);
        }
    }
    Ok(None)
}

fn expr(value: &Expr, slots: &[Option<Value>]) -> Eval<Value> {
    match value {
        Expr::Constant(ty, number) => ty.convert(*number),
        Expr::Local(slot) => slots[*slot].ok_or(Fault::Undefined("read of uninitialized C local")),
        Expr::Cast(ty, inner) => ty.convert(expr(inner, slots)?.1),
        Expr::Not(inner) => Int::INT.convert(i128::from(expr(inner, slots)?.1 == 0)),
        Expr::Negate(inner) => {
            let Value(ty, number) = expr(inner, slots)?;
            ty.promote().arithmetic(-number)
        }
        Expr::Binary(op, left, right) => {
            let a = expr(left, slots)?;
            if op.skips_rhs(a.1) {
                return Int::INT.convert(i128::from(a.1 != 0));
            }
            binary(*op, a, expr(right, slots)?)
        }
        Expr::Checked(arguments) => checked(arguments, slots),
        Expr::Decode(bits, width) => {
            let bits = Int::new(64, false).convert(expr(bits, slots)?.1)?.1;
            let width = Int::new(32, false).convert(expr(width, slots)?.1)?.1;
            let mask = helper_mask(width)?;
            if bits > mask {
                return Err(Fault::OutsideModel("signed decode requires masked bits"));
            }
            Ok(Value(Int::new(64, true), signed_bits(bits, mask)))
        }
    }
}

fn binary(op: Op, a: Value, b: Value) -> Eval<Value> {
    if matches!(op, Op::And | Op::Or) {
        return Int::INT.convert(i128::from(b.1 != 0));
    }
    let ty = a.0.common(b.0);
    let a = ty.convert(a.1)?.1;
    let b = ty.convert(b.1)?.1;
    if let Some(flag) = op.compare(a, b) {
        return Int::INT.convert(flag);
    }
    let number = match op {
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a.wrapping_mul(b), // unsigned C multiplication keeps the low bits
        Op::Div | Op::Rem => {
            if b == 0 {
                return Err(Fault::Undefined("zero divisor in raw C arithmetic"));
            }
            let quotient = a / b;
            // C11 makes both / and % undefined when the quotient is unrepresentable.
            if !ty.contains(quotient) {
                return Err(Fault::Undefined("unrepresentable C quotient"));
            }
            if op == Op::Div { quotient } else { a % b }
        }
        _ => unreachable!("logical and comparison operators handled"),
    };
    ty.arithmetic(number)
}

fn helper_mask(width: i128) -> Eval<i128> {
    if !(1..=32).contains(&width) {
        return Err(Fault::OutsideModel(
            "helper width outside the reviewed contract",
        ));
    }
    Ok((1 << width) - 1)
}

fn signed_bits(bits: i128, mask: i128) -> i128 {
    if bits > (mask >> 1) {
        bits - (mask + 1)
    } else {
        bits
    }
}

// Contract for the pinned zeo_calculate and zeo_require_number definitions.
// Decode operands at the helper's C argument widths, compute on magnitudes,
// and return uint64_t bits only after the status check has succeeded.
fn checked(arguments: &[Box<Expr>; 5], slots: &[Option<Value>]) -> Eval<Value> {
    let [op, a, b, width, signed] = arguments;
    let uint = Int::new(32, false);
    let uint64 = Int::new(64, false);
    let op = uint.convert(expr(op, slots)?.1)?.1;
    let a = uint64.convert(expr(a, slots)?.1)?.1;
    let b = uint64.convert(expr(b, slots)?.1)?.1;
    let width = uint.convert(expr(width, slots)?.1)?.1;
    let signed = Int::BOOL.convert(expr(signed, slots)?.1)?.1 != 0;
    let mask = helper_mask(width)?;
    let a = a & mask;
    let b = b & mask;
    let a = if signed { signed_bits(a, mask) } else { a };
    let b = if signed { signed_bits(b, mask) } else { b };
    let number = match op {
        0 => a + b,
        1 => a - b,
        2 => a.abs() * b.abs() * if (a < 0) == (b < 0) { 1 } else { -1 },
        3 | 4 if b == 0 => return Err(Fault::Trap(Trap::DivisionByZero)),
        3 => a / b,
        4 => a % b,
        _ => {
            return Err(Fault::OutsideModel(
                "helper opcode outside the reviewed contract",
            ));
        }
    };
    let limit = if signed { (mask + 1) / 2 } else { mask + 1 };
    let minimum = if signed { -limit } else { 0 };
    if !(minimum..limit).contains(&number) {
        return Err(Fault::Trap(Trap::Overflow));
    }
    uint64.convert(number & mask)
}

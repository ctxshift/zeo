use super::{Evaluator, Value};
use crate::arithmetic::{
    convert::{Mode, Number, Rounding},
    float::Format,
    integer::Integer,
};
use crate::check::{Expression, Type};
use num_bigint::{BigInt, BigUint, Sign};
use std::collections::BTreeMap;

impl Evaluator<'_> {
    pub(super) fn binary(
        op: &str,
        left: Value,
        right: Value,
        operand_type: Type,
    ) -> Result<Value, String> {
        match (left, right) {
            (Value::Bool(a), Value::Bool(b)) => Ok(Value::Bool(match op {
                "&&" => a && b,
                "||" => a || b,
                "==" => a == b,
                "!=" => a != b,
                _ => return Err("unsupported comptime boolean operation".into()),
            })),
            (Value::Integer(a), Value::Integer(b)) => {
                let comparison = match op {
                    "==" => Some(a == b),
                    "!=" => Some(a != b),
                    "<" => Some(a < b),
                    "<=" => Some(a <= b),
                    ">" => Some(a > b),
                    ">=" => Some(a >= b),
                    _ => None,
                };
                if let Some(value) = comparison {
                    return Ok(Value::Bool(value));
                }
                Ok(Value::Integer(match op {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    "/" | "%" if b == BigInt::from(0) => {
                        return Err("comptime division by zero".into());
                    }
                    "/" => a / b,
                    "%" => a % b,
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    "<<" | ">>" => {
                        let Type::Integer(integer) = operand_type else {
                            return Err("shift needs integer type".into());
                        };
                        let count = usize::try_from(&b)
                            .ok()
                            .filter(|n| *n < usize::from(integer.bits))
                            .ok_or("invalid comptime shift count")?;
                        if op == "<<" { a << count } else { a >> count }
                    }
                    _ => return Err("unsupported comptime integer operation".into()),
                }))
            }
            (Value::Float(Format::F32, a), Value::Float(Format::F32, b)) => {
                let a = f32::from_bits(u32::try_from(a).expect("f32 bits fit in u32"));
                let b = f32::from_bits(u32::try_from(b).expect("f32 bits fit in u32"));
                #[expect(
                    clippy::float_cmp,
                    reason = "comptime evaluates exact IEEE 754 float equality"
                )]
                Ok(match op {
                    "==" => Value::Bool(a == b),
                    "!=" => Value::Bool(a != b),
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Float(Format::F32, u64::from((a + b).to_bits())),
                    "-" => Value::Float(Format::F32, u64::from((a - b).to_bits())),
                    "*" => Value::Float(Format::F32, u64::from((a * b).to_bits())),
                    "/" => Value::Float(Format::F32, u64::from((a / b).to_bits())),
                    _ => return Err("unsupported comptime float operation".into()),
                })
            }
            (Value::Float(Format::F64, a), Value::Float(Format::F64, b)) => {
                let a = f64::from_bits(a);
                let b = f64::from_bits(b);
                #[expect(
                    clippy::float_cmp,
                    reason = "comptime evaluates exact IEEE 754 float equality"
                )]
                Ok(match op {
                    "==" => Value::Bool(a == b),
                    "!=" => Value::Bool(a != b),
                    "<" => Value::Bool(a < b),
                    "<=" => Value::Bool(a <= b),
                    ">" => Value::Bool(a > b),
                    ">=" => Value::Bool(a >= b),
                    "+" => Value::Float(Format::F64, (a + b).to_bits()),
                    "-" => Value::Float(Format::F64, (a - b).to_bits()),
                    "*" => Value::Float(Format::F64, (a * b).to_bits()),
                    "/" => Value::Float(Format::F64, (a / b).to_bits()),
                    _ => return Err("unsupported comptime float operation".into()),
                })
            }
            _ => Err("comptime operand types do not match".into()),
        }
    }

    pub(super) fn numeric(
        &mut self,
        name: &str,
        args: &[Expression],
        result_ty: Type,
        locals: &mut BTreeMap<usize, Value>,
    ) -> Result<Value, String> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.expression(arg, locals)?);
        }
        if let Some(op) = crate::arithmetic::bitops::Operation::parse(name) {
            let (Type::Integer(integer), Value::Integer(value)) = (args[0].ty, &values[0]) else {
                return Err("expected unsigned integer".into());
            };
            let shift = match values.get(1) {
                Some(Value::Integer(n)) => u32::try_from(n).map_err(|_| "invalid rotate count")?,
                _ => 0,
            };
            let result = op.evaluate(
                u64::try_from(value).map_err(|_| "invalid unsigned operand")?,
                u32::from(integer.bits),
                shift,
            );
            return Ok(Value::Integer(BigInt::from(result)));
        }
        match name {
            "to_bits" => match values.as_slice() {
                [Value::Float(_, bits)] => Ok(Value::Integer(BigInt::from(*bits))),
                _ => Err("to_bits requires a float operand".into()),
            },
            "from_bits" => match (result_ty, values.as_slice()) {
                (Type::Float(format), [Value::Integer(bits)]) => {
                    let bits = u64::try_from(bits)
                        .map_err(|_| "from_bits requires an unsigned integer".to_string())?;
                    Ok(Value::Float(format, bits))
                }
                _ => Err("from_bits requires an integer bit pattern".into()),
            },
            "is_nan" | "is_inf" | "signbit" => match values.as_slice() {
                [Value::Float(format, bits)] => {
                    let frac_bits = format.fraction_bits();
                    let exp_mask = (1_u64 << (format.bits() - 1 - frac_bits)) - 1;
                    let exp = (bits >> frac_bits) & exp_mask;
                    let frac = bits & ((1_u64 << frac_bits) - 1);
                    let flag = match name {
                        "is_nan" => exp == exp_mask && frac != 0,
                        "is_inf" => exp == exp_mask && frac == 0,
                        _ => (bits >> (format.bits() - 1)) != 0,
                    };
                    Ok(Value::Bool(flag))
                }
                _ => Err("float classification requires a float operand".into()),
            },
            "fma" => match values.as_slice() {
                [
                    Value::Float(Format::F32, a),
                    Value::Float(Format::F32, b),
                    Value::Float(Format::F32, c),
                ] => {
                    let result = f32::from_bits(u32::try_from(*a).expect("f32 bits fit in u32"))
                        .mul_add(
                            f32::from_bits(u32::try_from(*b).expect("f32 bits fit in u32")),
                            f32::from_bits(u32::try_from(*c).expect("f32 bits fit in u32")),
                        );
                    Ok(Value::Float(Format::F32, u64::from(result.to_bits())))
                }
                [
                    Value::Float(Format::F64, a),
                    Value::Float(Format::F64, b),
                    Value::Float(Format::F64, c),
                ] => {
                    let result = f64::from_bits(*a).mul_add(f64::from_bits(*b), f64::from_bits(*c));
                    Ok(Value::Float(Format::F64, result.to_bits()))
                }
                _ => Err("fma requires matching float operands".into()),
            },
            "is_ok" => match values.as_slice() {
                [Value::Option(value)] => Ok(Value::Bool(value.is_some())),
                _ => Err("is_ok requires an Option numeric value".into()),
            },
            "value_or" => match values.as_slice() {
                [Value::Option(value), fallback] => Ok(value
                    .as_ref()
                    .map_or_else(|| fallback.clone(), |value| (**value).clone())),
                _ => Err("value_or requires an Option numeric value".into()),
            },
            _ => {
                let (mode, op) = name
                    .split_once('_')
                    .ok_or_else(|| "unsupported comptime numeric primitive".to_string())?;
                let Type::Integer(integer) = args[0].ty else {
                    return Err("comptime numeric operation requires integer operands".into());
                };
                let Value::Integer(a) = &values[0] else {
                    return Err("comptime numeric operation requires integer operands".into());
                };
                let b = match values.get(1) {
                    Some(Value::Integer(b)) => Some(b),
                    Some(_) => {
                        return Err("comptime numeric operation requires integer operands".into());
                    }
                    None => None,
                };
                let (min, max) = integer_bounds(integer);
                // Error codes match src/runtime/integer.c: 0 ok, 1 overflow, 2 div-by-zero, 3 shift.
                let (raw, error) = match op {
                    "add" => {
                        let raw = a + b.unwrap();
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "sub" => {
                        let raw = a - b.unwrap();
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "mul" => {
                        let raw = a * b.unwrap();
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "div" => {
                        let b = b.unwrap();
                        if b.sign() == Sign::NoSign {
                            (BigInt::from(0), 2)
                        } else {
                            let raw = a / b;
                            let overflow = raw < min || raw > max;
                            (raw, u8::from(overflow))
                        }
                    }
                    "rem" => {
                        let b = b.unwrap();
                        if b.sign() == Sign::NoSign {
                            (BigInt::from(0), 2)
                        } else {
                            (a % b, 0)
                        }
                    }
                    "neg" => {
                        let raw = -a;
                        let overflow = raw < min || raw > max;
                        (raw, u8::from(overflow))
                    }
                    "shl" => {
                        let b = b.unwrap();
                        if let Ok(shift) = usize::try_from(b)
                            && shift < usize::from(integer.bits)
                        {
                            let raw = a << shift;
                            let overflow = raw < min || raw > max;
                            (raw, u8::from(overflow))
                        } else {
                            (BigInt::from(0), 3)
                        }
                    }
                    "shr" => {
                        let b = b.unwrap();
                        if let Ok(shift) = usize::try_from(b)
                            && shift < usize::from(integer.bits)
                        {
                            (a >> shift, 0)
                        } else {
                            (BigInt::from(0), 3)
                        }
                    }
                    _ => return Err("unsupported comptime numeric primitive".into()),
                };
                match mode {
                    "checked" => {
                        let wrapped = wrap_integer(&raw, integer);
                        Ok(Value::Option(if error == 0 {
                            Some(Box::new(Value::Integer(wrapped)))
                        } else {
                            None
                        }))
                    }
                    "wrapping" | "saturating" => {
                        if error == 2 {
                            return Err("comptime division by zero".into());
                        }
                        if error == 3 {
                            return Err("invalid comptime shift count".into());
                        }
                        let result = if mode == "wrapping" {
                            wrap_integer(&raw, integer)
                        } else if raw < min {
                            min
                        } else if raw > max {
                            max
                        } else {
                            raw
                        };
                        Ok(Value::Integer(result))
                    }
                    _ => Err("unsupported comptime numeric mode".into()),
                }
            }
        }
    }

    pub(super) fn convert(
        mode: Mode,
        source: Number,
        target: Number,
        value: Value,
    ) -> Result<Value, String> {
        #[derive(Clone, Copy)]
        enum Special {
            Inf,
            Nan,
        }
        let (negative, magnitude, exponent, special) = match (source, value) {
            (Number::Integer(_), Value::Integer(n)) => {
                (n.sign() == Sign::Minus, n.magnitude().clone(), 0_i64, None)
            }
            (Number::Float(format), Value::Float(_, bits)) => {
                let frac_bits = format.fraction_bits();
                let bias = format.exponent_bias();
                let total_bits = format.bits();
                let exp_mask = (1_u64 << (total_bits - 1 - frac_bits)) - 1;
                let sign = (bits >> (total_bits - 1)) != 0;
                let exp_bits = (bits >> frac_bits) & exp_mask;
                let sig_bits = bits & ((1_u64 << frac_bits) - 1);
                if exp_bits == exp_mask {
                    (
                        sign,
                        BigUint::default(),
                        0,
                        Some(if sig_bits == 0 {
                            Special::Inf
                        } else {
                            Special::Nan
                        }),
                    )
                } else {
                    let significand = if exp_bits != 0 {
                        sig_bits | (1_u64 << frac_bits)
                    } else {
                        sig_bits
                    };
                    let exp_bits_i64 = if exp_bits == 0 {
                        1
                    } else {
                        i64::try_from(exp_bits).expect("IEEE 754 exponent fits in i64")
                    };
                    let exp = exp_bits_i64 - bias - i64::from(frac_bits);
                    (sign, BigUint::from(significand), exp, None)
                }
            }
            _ => return Err("comptime conversion source mismatch".into()),
        };

        let rounding = if let Mode::Round(rounding) = mode {
            rounding
        } else {
            Rounding::NearestEven
        };
        let exact = matches!(mode, Mode::Exact | Mode::Assert);

        let (result, error) = match target {
            Number::Integer(integer) => {
                if special.is_some() {
                    (Value::Integer(BigInt::from(0)), true)
                } else if magnitude == BigUint::default() {
                    (Value::Integer(BigInt::from(0)), false)
                } else {
                    let (scaled, inexact, overflow_shift) = if exponent >= 0 {
                        let exp_u64 = u64::try_from(exponent).expect("exponent >= 0");
                        if magnitude.bits().saturating_add(exp_u64) > 128 {
                            (BigUint::default(), false, true)
                        } else {
                            let shift =
                                usize::try_from(exp_u64).expect("exponent <= 128 fits in usize");
                            (&magnitude << shift, false, false)
                        }
                    } else {
                        let (rounded, inexact) =
                            round_shift(&magnitude, exponent.unsigned_abs(), negative, rounding);
                        (rounded, inexact, false)
                    };
                    let limit = if integer.signed {
                        if negative {
                            BigUint::from(1_u8) << usize::from(integer.bits - 1)
                        } else {
                            (BigUint::from(1_u8) << usize::from(integer.bits - 1)) - 1_u8
                        }
                    } else {
                        (BigUint::from(1_u8) << usize::from(integer.bits)) - 1_u8
                    };
                    let error = overflow_shift
                        || (mode != Mode::Truncate
                            && ((exact && inexact)
                                || (negative && !integer.signed && scaled != BigUint::default())
                                || scaled > limit));
                    let signed_val = BigInt::from_biguint(
                        if negative { Sign::Minus } else { Sign::Plus },
                        scaled,
                    );
                    (Value::Integer(wrap_integer(&signed_val, integer)), error)
                }
            }
            Number::Float(format) => {
                let frac = i64::from(format.fraction_bits());
                let bias = format.exponent_bias();
                let sign_bit = if negative {
                    1_u64 << (format.bits() - 1)
                } else {
                    0
                };
                let infinity = u64::try_from(bias * 2 + 1).expect("exponent bias >= 0") << frac;
                let (bits, error) = if let Some(sp) = special {
                    match sp {
                        Special::Inf => (sign_bit | infinity, false),
                        Special::Nan => (sign_bit | infinity | (1_u64 << (frac - 1)), exact),
                    }
                } else if magnitude == BigUint::default() {
                    (sign_bit, false)
                } else {
                    let significant = i64::try_from(magnitude.bits())
                        .expect("comptime integer bit width fits in i64");
                    let mut highest = significant - 1 + exponent;
                    let mut scale = highest.max(1 - bias) - frac;
                    let shift = scale - exponent;
                    let (mut rounded, inexact) = if shift > 0 {
                        round_shift(&magnitude, shift.unsigned_abs(), negative, rounding)
                    } else {
                        let lshift =
                            usize::try_from(shift.unsigned_abs()).expect("shift fits in usize");
                        (&magnitude << lshift, false)
                    };
                    if rounded.bits() > u64::try_from(frac + 1).expect("fraction >= 0") {
                        rounded >>= 1_usize;
                        scale += 1;
                    }
                    highest = scale + frac;
                    if highest > bias {
                        let to_infinity = rounding == Rounding::NearestEven
                            || (rounding == Rounding::TowardPositive && !negative)
                            || (rounding == Rounding::TowardNegative && negative);
                        (
                            sign_bit | if to_infinity { infinity } else { infinity - 1 },
                            exact,
                        )
                    } else {
                        let sig = rounded.to_u64_digits().first().copied().unwrap_or(0);
                        let exp_bits = if sig >= (1_u64 << frac) {
                            u64::try_from(highest + bias).expect("normalized exponent >= 1") << frac
                        } else {
                            0
                        };
                        (
                            sign_bit | exp_bits | (sig & ((1_u64 << frac) - 1)),
                            exact && inexact,
                        )
                    }
                };
                (Value::Float(format, bits), error)
            }
        };

        if mode.checked() {
            Ok(Value::Option(if error {
                None
            } else {
                Some(Box::new(result))
            }))
        } else if mode == Mode::Assert && error {
            Err("comptime numeric conversion failed".into())
        } else {
            Ok(result)
        }
    }
}

fn integer_bounds(integer: Integer) -> (BigInt, BigInt) {
    let magnitude = BigInt::from(1) << usize::from(integer.bits - u8::from(integer.signed));
    if integer.signed {
        (-&magnitude, magnitude - 1)
    } else {
        (BigInt::from(0), magnitude - 1)
    }
}

fn wrap_integer(raw: &BigInt, integer: Integer) -> BigInt {
    let modulus = BigInt::from(1_u8) << usize::from(integer.bits);
    let bits = ((raw % &modulus) + &modulus) % &modulus;
    if integer.signed {
        let sign = BigInt::from(1_u8) << usize::from(integer.bits - 1);
        if bits >= sign { bits - modulus } else { bits }
    } else {
        bits
    }
}

fn round_shift(
    magnitude: &BigUint,
    shift: u64,
    negative: bool,
    rounding: Rounding,
) -> (BigUint, bool) {
    if shift == 0 {
        return (magnitude.clone(), false);
    }
    if shift > magnitude.bits() {
        let inexact = *magnitude != BigUint::default();
        let increment = inexact
            && match rounding {
                Rounding::TowardPositive => !negative,
                Rounding::TowardNegative => negative,
                Rounding::TowardZero | Rounding::NearestEven => false,
            };
        return (BigUint::from(u8::from(increment)), inexact);
    }
    let shift = usize::try_from(shift).expect("shift <= magnitude.bits() fits in usize");
    let mut quotient = magnitude >> shift;
    let mask = (BigUint::from(1_u8) << shift) - 1_u8;
    let remainder = magnitude & mask;
    let inexact = remainder != BigUint::default();
    let increment = inexact
        && match rounding {
            Rounding::TowardZero => false,
            Rounding::TowardPositive => !negative,
            Rounding::TowardNegative => negative,
            Rounding::NearestEven => {
                let half = BigUint::from(1_u8) << (shift - 1);
                let cmp = remainder.cmp(&half);
                cmp.is_gt() || (cmp.is_eq() && quotient.bit(0))
            }
        };
    if increment {
        quotient += 1_u8;
    }
    (quotient, inexact)
}

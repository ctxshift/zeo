use crate::arithmetic::convert::{Mode, Number, Rounding};
use crate::check::{Expression, ExpressionKind, Type};
use num_bigint::BigUint;

struct Ratio {
    numerator: BigUint,
    denominator: BigUint,
    negative: bool,
}

impl Ratio {
    fn parse(text: &str) -> Result<Self, String> {
        let negative = text.starts_with('-');
        let text = text.strip_prefix('-').unwrap_or(text);
        let invalid = || "malformed numeric literal".to_owned();
        let (radix, digits) = if let Some(digits) = text.strip_prefix("0x") {
            (16, digits)
        } else if let Some(digits) = text.strip_prefix("0o") {
            (8, digits)
        } else if let Some(digits) = text.strip_prefix("0b") {
            (2, digits)
        } else {
            (10, text)
        };
        for (index, byte) in digits.bytes().enumerate() {
            if byte == b'_'
                && (index == 0
                    || !char::from(digits.as_bytes()[index - 1]).is_digit(radix)
                    || !digits
                        .as_bytes()
                        .get(index + 1)
                        .is_some_and(|b| char::from(*b).is_digit(radix)))
            {
                return Err(invalid());
            }
        }
        let digits = digits.replace('_', "");
        if radix != 10 || !digits.contains(['.', 'e', 'E']) {
            return Ok(Self {
                numerator: BigUint::parse_bytes(digits.as_bytes(), radix).ok_or_else(invalid)?,
                denominator: 1_u8.into(),
                negative,
            });
        }
        let (mantissa, exponent) = if let Some((mantissa, exponent)) = digits.split_once(['e', 'E'])
        {
            let exponent_digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
            if exponent_digits.is_empty() || !exponent_digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            (
                mantissa,
                exponent
                    .parse::<i64>()
                    .unwrap_or(if exponent.starts_with('-') {
                        i64::MIN
                    } else {
                        i64::MAX
                    }),
            )
        } else {
            (digits.as_str(), 0)
        };
        if mantissa.matches('.').count() > 1 {
            return Err(invalid());
        }
        let fraction = mantissa
            .split_once('.')
            .map_or(0, |(_, digits)| digits.len());
        let integer = mantissa.replace('.', "");
        if integer.is_empty() || !integer.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        let integer = integer.trim_start_matches('0');
        if integer.is_empty() {
            return Ok(Self {
                numerator: BigUint::default(),
                denominator: 1_u8.into(),
                negative,
            });
        }
        let trimmed = integer.trim_end_matches('0');
        let fraction = i64::try_from(fraction).unwrap_or(i64::MAX);
        let trailing_zeros = i64::try_from(integer.len() - trimmed.len()).unwrap_or(i64::MAX);
        let trimmed_len = i64::try_from(trimmed.len()).unwrap_or(i64::MAX);
        let scale = exponent
            .saturating_sub(fraction)
            .saturating_add(trailing_zeros);
        let position = scale.saturating_add(trimmed_len);
        // Beyond these bounds all supported destinations have identical range
        // and directed-rounding outcomes. Avoid powers proportional to an
        // arbitrarily large exponent in a tiny source literal.
        let (numerator, denominator) = if position > 400 {
            (BigUint::from(10_u8).pow(400), BigUint::from(1_u8))
        } else if position < -400 {
            (BigUint::from(1_u8), BigUint::from(10_u8).pow(400))
        } else {
            let numerator = BigUint::parse_bytes(trimmed.as_bytes(), 10).ok_or_else(invalid)?;
            let power = u32::try_from(scale.unsigned_abs())
                .map_err(|_| "numeric literal exceeds compiler resource limit")?;
            if scale >= 0 {
                (
                    numerator * BigUint::from(10_u8).pow(power),
                    BigUint::from(1_u8),
                )
            } else {
                (numerator, BigUint::from(10_u8).pow(power))
            }
        };
        Ok(Self {
            numerator,
            denominator,
            negative,
        })
    }

    fn rounded(&self, scale: i64, rounding: Rounding) -> (BigUint, bool) {
        let shift = usize::try_from(scale.unsigned_abs()).expect("IEEE 754 scale fits in usize");
        let (numerator, denominator) = if scale < 0 {
            (&self.numerator << shift, self.denominator.clone())
        } else {
            (self.numerator.clone(), &self.denominator << shift)
        };
        let mut quotient = &numerator / &denominator;
        let remainder = &numerator % &denominator;
        let inexact = remainder != BigUint::default();
        let increment = inexact
            && match rounding {
                Rounding::TowardZero => false,
                Rounding::TowardPositive => !self.negative,
                Rounding::TowardNegative => self.negative,
                Rounding::NearestEven => {
                    let comparison = (&remainder << 1_usize).cmp(&denominator);
                    comparison.is_gt() || (comparison.is_eq() && quotient.bit(0))
                }
            };
        if increment {
            quotient += 1_u8;
        }
        (quotient, inexact)
    }
}

pub fn convert(text: &str, target: Number, mode: Mode) -> Result<(Expression, bool), String> {
    if mode == Mode::Truncate
        && (crate::arithmetic::float::is_literal(text) || matches!(target, Number::Float(_)))
    {
        return Err("truncate requires integer source and destination".into());
    }
    let ratio = Ratio::parse(text)?;
    let rounding = if let Mode::Round(rounding) = mode {
        rounding
    } else {
        Rounding::NearestEven
    };
    let exact = matches!(mode, Mode::Exact | Mode::Assert);
    let (kind, error) = match target {
        Number::Integer(integer) => {
            let (magnitude, inexact) = ratio.rounded(0, rounding);
            let limit = if ratio.negative && integer.signed {
                BigUint::from(1_u8) << usize::from(integer.bits - 1)
            } else {
                BigUint::from(integer.max())
            };
            let error = mode != Mode::Truncate
                && ((exact && inexact)
                    || magnitude > limit
                    || (ratio.negative && !integer.signed && magnitude != BigUint::default()));
            let modulus = BigUint::from(1_u8) << usize::from(integer.bits);
            let magnitude = magnitude % &modulus;
            let bits = if ratio.negative && magnitude != BigUint::default() {
                &modulus - magnitude
            } else {
                magnitude
            };
            let value = if integer.signed && bits.bit(u64::from(integer.bits - 1)) {
                format!("-{}", &modulus - bits)
            } else {
                bits.to_string()
            };
            (ExpressionKind::Integer(value), error)
        }
        Number::Float(format) => {
            let fraction = i64::from(format.fraction_bits());
            let bias = format.exponent_bias();
            let sign = if ratio.negative {
                1_u64 << (format.bits() - 1)
            } else {
                0
            };
            if ratio.numerator == BigUint::default() {
                return Ok((
                    Expression {
                        source_offset: None,
                        ty: Type::Float(format),
                        kind: ExpressionKind::Float(sign),
                    },
                    false,
                ));
            }
            let num_bits = i64::try_from(ratio.numerator.bits()).expect("bounded literal ratio");
            let den_bits = i64::try_from(ratio.denominator.bits()).expect("bounded literal ratio");
            let mut highest = num_bits - den_bits;
            let shift = usize::try_from(highest.unsigned_abs()).expect("exponent fits in usize");
            let below = if highest >= 0 {
                ratio.numerator < (&ratio.denominator << shift)
            } else {
                (&ratio.numerator << shift) < ratio.denominator
            };
            if below {
                highest -= 1;
            }
            let mut scale = highest.max(1 - bias) - fraction;
            let (mut rounded, inexact) = ratio.rounded(scale, rounding);
            if rounded.bits() > u64::try_from(fraction + 1).expect("fraction >= 0") {
                rounded >>= 1_usize;
                scale += 1;
            }
            highest = scale + fraction;
            let (bits, error) = if highest > bias {
                let infinity = u64::try_from(bias * 2 + 1).expect("bias >= 0") << fraction;
                let to_infinity = rounding == Rounding::NearestEven
                    || (rounding == Rounding::TowardPositive && !ratio.negative)
                    || (rounding == Rounding::TowardNegative && ratio.negative);
                (
                    sign | if to_infinity { infinity } else { infinity - 1 },
                    exact,
                )
            } else {
                let significand = rounded.to_u64_digits().first().copied().unwrap_or(0);
                let exponent = if significand >= 1_u64 << fraction {
                    u64::try_from(highest + bias).expect("exponent >= 1") << fraction
                } else {
                    0
                };
                (
                    sign | exponent | (significand & ((1_u64 << fraction) - 1)),
                    exact && inexact,
                )
            };
            (ExpressionKind::Float(bits), error)
        }
    };
    Ok((
        Expression {
            source_offset: None,
            ty: target.ty(),
            kind,
        },
        error,
    ))
}

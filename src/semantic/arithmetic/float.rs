#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Format {
    F32,
    F64,
}

impl Format {
    pub fn bits(self) -> u8 {
        match self {
            Self::F32 => 32,
            Self::F64 => 64,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }
    pub fn c_type(self) -> &'static str {
        match self {
            Self::F32 => "float",
            Self::F64 => "double",
        }
    }
    pub fn fraction_bits(self) -> u8 {
        match self {
            Self::F32 => 23,
            Self::F64 => 52,
        }
    }
    pub fn exponent_bias(self) -> i64 {
        match self {
            Self::F32 => 127,
            Self::F64 => 1023,
        }
    }
    fn finite_maximum(self) -> num_bigint::BigUint {
        let precision = self.fraction_bits() + 1;
        let shift = usize::try_from(self.exponent_bias() + 1 - i64::from(precision))
            .expect("IEEE 754 finite shift is non-negative");
        num_bigint::BigUint::from((1_u64 << precision) - 1) << shift
    }
}

pub fn is_literal(text: &str) -> bool {
    let text = text.trim_start_matches('-');
    !["0x", "0o", "0b"]
        .iter()
        .any(|prefix| text.starts_with(prefix))
        && text.contains(['.', 'e', 'E'])
}

pub fn literal(text: &str, format: Format) -> Result<u64, String> {
    let bytes = text.as_bytes();
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'_'
            && (i == 0
                || !bytes[i - 1].is_ascii_digit()
                || !bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            return Err("malformed floating literal".into());
        }
    }
    let text = text.replace('_', "");
    let invalid = |_| "malformed floating literal".to_owned();
    let (encoded, finite) = if format == Format::F32 {
        let value = text.parse::<f32>().map_err(invalid)?;
        (u64::from(value.to_bits()), value.is_finite())
    } else {
        let value = text.parse::<f64>().map_err(invalid)?;
        (value.to_bits(), value.is_finite())
    };
    if !finite || exceeds_finite_range(&text, format) {
        return Err(format!(
            "floating literal is outside {} finite range",
            format.name()
        ));
    }
    Ok(encoded)
}

// Compare the exact decimal magnitude against (2^precision - 1) * 2^shift.
// A rounded float alone cannot distinguish MAX from a literal just above MAX.
fn exceeds_finite_range(text: &str, format: Format) -> bool {
    let text = text.trim_start_matches('-');
    let (mantissa, exponent) =
        text.split_once(['e', 'E'])
            .map_or((text, 0), |(mantissa, exponent)| {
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
            });
    let fraction = mantissa
        .split_once('.')
        .map_or(0, |(_, digits)| digits.len());
    let digits = mantissa.replace('.', "");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return false;
    }
    let maximum = format.finite_maximum().to_str_radix(10);
    let digit_count = i64::try_from(digits.len()).unwrap_or(i64::MAX);
    let fraction_digits = i64::try_from(fraction).unwrap_or(i64::MAX);
    let maximum_len = i64::try_from(maximum.len()).unwrap_or(i64::MAX);
    let position = digit_count.saturating_add(exponent.saturating_sub(fraction_digits));
    match position.cmp(&maximum_len) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => {
            let length = digits.len().max(maximum.len());
            digits
                .bytes()
                .chain(std::iter::repeat(b'0'))
                .take(length)
                .cmp(maximum.bytes().chain(std::iter::repeat(b'0')).take(length))
                .is_gt()
        }
    }
}

pub fn env_helper() -> &'static str {
    include_str!("../../codegen/runtime/float_env.c")
}

#[cfg(feature = "host")]
pub fn helpers(mode: crate::config::FloatMode) -> String {
    if mode.is_fast() {
        format!(
            "#define ZEO_FLOAT_FAST 1\n{}",
            include_str!("../../codegen/runtime/float.c")
        )
    } else {
        include_str!("../../codegen/runtime/float.c").to_owned()
    }
}

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Integer {
    pub signed: bool,
    pub bits: u8,
    pub index: bool,
}

impl Integer {
    pub fn parse(name: &str, pointer_bits: u8) -> Option<Self> {
        let signed = match name.as_bytes().first()? {
            b'i' => true,
            b'u' => false,
            _ => return None,
        };
        if matches!(name, "isize" | "usize") {
            return Some(Self {
                signed,
                bits: pointer_bits,
                index: true,
            });
        }
        let bits: u8 = name[1..].parse().ok()?;
        ((1..=128).contains(&bits) && name[1..] == bits.to_string()).then_some(Self {
            signed,
            bits,
            index: false,
        })
    }
    pub fn name(self) -> String {
        if self.index {
            return if self.signed { "isize" } else { "usize" }.into();
        }
        format!("{}{}", if self.signed { "i" } else { "u" }, self.bits)
    }
    pub fn c_type(self) -> String {
        if self.index {
            return if self.signed { "intptr_t" } else { "uintptr_t" }.into();
        }
        if self.bits > 64 {
            return "zeo_wide".into();
        }
        let storage = self.bits.next_power_of_two().max(8);
        format!("{}int{}_t", if self.signed { "" } else { "u" }, storage)
    }
    pub fn max(self) -> u128 {
        let bits = self.bits - u8::from(self.signed);
        if bits == 128 {
            u128::MAX
        } else {
            (1_u128 << bits) - 1
        }
    }
    pub fn decode(self, value: &str) -> String {
        if self.bits > 64 {
            value.into()
        } else if self.signed {
            format!(
                "(({})zeo_decode_signed({value}, {}))",
                self.c_type(),
                self.bits
            )
        } else {
            format!("(({})({value}))", self.c_type())
        }
    }

    pub fn literal(self, value: &str) -> String {
        self.literal_form(value, false)
    }

    pub fn static_literal(self, value: &str) -> String {
        self.literal_form(value, true)
    }

    fn literal_form(self, value: &str, initializer: bool) -> String {
        let (negative, magnitude) = value
            .strip_prefix('-')
            .map_or((false, value), |digits| (true, digits));
        let magnitude = magnitude.parse::<u128>().expect("checked integer literal");
        if self.bits > 64 {
            let mask = if self.bits == 128 {
                u128::MAX
            } else {
                (1_u128 << self.bits) - 1
            };
            let bits = (if negative {
                0_u128.wrapping_sub(magnitude)
            } else {
                magnitude
            }) & mask;
            let low = u64::try_from(bits & u128::from(u64::MAX)).expect("masked low 64 bits");
            let fields = format!("UINT64_C({low}), UINT64_C({})", bits >> 64);
            if initializer {
                format!("{{ {fields} }}")
            } else {
                format!("zeo_wide_make({fields})")
            }
        } else {
            let literal = if negative {
                format!("(-INT64_C({}) - INT64_C(1))", magnitude - 1)
            } else {
                format!("UINT64_C({magnitude})")
            };
            format!("(({})({literal}))", self.c_type())
        }
    }

    pub fn runtime(self) -> &'static str {
        if self.bits > 64 { "zeo_wide" } else { "zeo" }
    }

    pub fn operand(self, value: &str, wide: bool) -> String {
        if self.bits > 64 {
            if wide {
                value.into()
            } else {
                format!("zeo_wide_count({value})")
            }
        } else if wide {
            format!(
                "zeo_wide_from_narrow((uint64_t)({value}), {})",
                if self.signed {
                    format!("({value}) < 0")
                } else {
                    "false".into()
                }
            )
        } else {
            format!("(uint64_t)({value})")
        }
    }
}

pub fn operation(op: &str) -> u8 {
    match op {
        "+" => 0,
        "-" => 1,
        "*" => 2,
        "/" => 3,
        "%" => 4,
        "<<" => 5,
        ">>" => 6,
        "&" => 7,
        "|" => 8,
        "^" => 9,
        "neg" => 10,
        "~" => 11,
        _ => unreachable!("checked integer operator"),
    }
}

// Arithmetic is performed on unsigned bits and magnitudes. No signed C
// overflow, negative shift, or out-of-range unsigned-to-signed cast is used.
pub fn helpers(runtime_checks: bool) -> String {
    use std::fmt::Write as _;
    let mut code = String::new();
    // Instantiate the same arithmetic with and without validation. The C
    // preprocessor removes validation expressions even in unoptimized builds.
    // Explicit numeric operations always use the checked specialization.
    for checked in [true, false] {
        if !checked && runtime_checks {
            continue;
        }
        let suffix = if checked {
            "calculate"
        } else {
            "unchecked_calculate"
        };
        let _ = writeln!(
            code,
            "#define ZEO_CHECKED {}\n#define ZEO_CHECK(expression) {}\n#define ZEO_CALCULATE zeo_{suffix}\n#define ZEO_WIDE_CALCULATE zeo_wide_{suffix}",
            u8::from(checked),
            if checked { "(expression)" } else { "0" }
        );
        code.push_str(include_str!("../../codegen/runtime/integer.c"));
        code.push_str(include_str!("../../codegen/runtime/wide_integer.c"));
        code.push_str("#undef ZEO_CHECKED\n#undef ZEO_CHECK\n#undef ZEO_CALCULATE\n#undef ZEO_WIDE_CALCULATE\n");
    }
    code
}

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Integer {
    pub signed: bool,
    pub bits: u8,
}

impl Integer {
    pub fn parse(name: &str) -> Option<Self> {
        let signed = match name.as_bytes().first()? {
            b'i' => true,
            b'u' => false,
            _ => return None,
        };
        let bits = name[1..].parse().ok()?;
        [8, 16, 32, 64]
            .contains(&bits)
            .then_some(Self { signed, bits })
    }
    pub fn name(self) -> String {
        format!("{}{}", if self.signed { "i" } else { "u" }, self.bits)
    }
    pub fn c_type(self) -> String {
        format!("{}int{}_t", if self.signed { "" } else { "u" }, self.bits)
    }
    pub fn min(self) -> i128 {
        if self.signed {
            -(1_i128 << (self.bits - 1))
        } else {
            0
        }
    }
    pub fn max(self) -> i128 {
        (1_i128 << (self.bits - u8::from(self.signed))) - 1
    }
    pub fn decode(self, value: &str) -> String {
        format!("chalk_decode_{}({value})", self.name())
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
pub fn helpers() -> String {
    let mut code = include_str!("integer_runtime.c").to_owned();
    for bits in [8, 16, 32, 64] {
        for signed in [false, true] {
            let ty = Integer { signed, bits };
            let conversion = if signed {
                format!(
                    "if (a <= UINT64_C({})) return ({})a;\nreturn ({})((-INT64_C(1)) - (int64_t)(UINT64_C({}) - a));",
                    ty.max(),
                    ty.c_type(),
                    ty.c_type(),
                    (1_u128 << bits) - 1
                )
            } else {
                format!("return ({})a;", ty.c_type())
            };
            code.push_str(&format!(
                "\nstatic {} chalk_decode_{}(uint64_t a) {{ {conversion} }}\n",
                ty.c_type(),
                ty.name()
            ));
        }
    }
    code
}

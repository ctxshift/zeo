use super::{float::Format, integer::Integer};
use crate::check::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Number {
    Integer(Integer),
    Float(Format),
}

impl Number {
    pub fn from_type(ty: Type) -> Option<Self> {
        match ty {
            Type::Integer(integer) => Some(Self::Integer(integer)),
            Type::Float(format) => Some(Self::Float(format)),
            _ => None,
        }
    }
    pub fn ty(self) -> Type {
        match self {
            Self::Integer(integer) => Type::Integer(integer),
            Self::Float(format) => Type::Float(format),
        }
    }
    pub fn name(self) -> String {
        self.ty().name()
    }
    pub fn runtime(self) -> &'static str {
        match self {
            Self::Integer(integer) => integer.runtime(),
            Self::Float(Format::F32) => "zeo_f32",
            Self::Float(Format::F64) => "zeo_f64",
        }
    }
    pub fn decode(self, bits: &str) -> String {
        match self {
            Self::Integer(integer) => integer.decode(bits),
            Self::Float(_) => format!("{}_literal({bits})", self.runtime()),
        }
    }
    pub fn width(self) -> u8 {
        match self {
            Self::Integer(integer) => integer.bits,
            Self::Float(format) => format.bits(),
        }
    }
    pub fn signed(self) -> bool {
        matches!(self, Self::Integer(Integer { signed: true, .. }))
    }
    pub fn wide(self) -> bool {
        matches!(self, Self::Integer(Integer { bits: 65..=128, .. }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Rounding {
    NearestEven,
    TowardZero,
    TowardPositive,
    TowardNegative,
}

impl Rounding {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "num.nearest_even" => Some(Self::NearestEven),
            "num.toward_zero" => Some(Self::TowardZero),
            "num.toward_positive" => Some(Self::TowardPositive),
            "num.toward_negative" => Some(Self::TowardNegative),
            _ => None,
        }
    }
    pub fn code(self) -> u8 {
        match self {
            Self::NearestEven => 0,
            Self::TowardZero => 1,
            Self::TowardPositive => 2,
            Self::TowardNegative => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    Exact,
    Assert,
    Truncate,
    Round(Rounding),
}

impl Mode {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "exact" => Some(Self::Exact),
            "assert_exact" => Some(Self::Assert),
            "truncate" => Some(Self::Truncate),
            "round" => Some(Self::Round(Rounding::NearestEven)),
            _ => None,
        }
    }
    pub fn checked(self) -> bool {
        matches!(self, Self::Exact | Self::Round(_))
    }
}

pub fn helpers() -> &'static str {
    include_str!("../../codegen/runtime/conversion.c")
}

pub fn float_helpers() -> &'static str {
    include_str!("../../codegen/runtime/float_conversion.c")
}

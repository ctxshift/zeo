//! Fixed-width unsigned bit operations shared by runtime and comptime checking.
use crate::arithmetic::integer::Integer;
use crate::check::Type;

pub const COUNT_TYPE: Type = Type::Integer(Integer {
    signed: false,
    bits: 32,
    index: false,
});

#[derive(Clone, Copy)]
pub enum Operation {
    Leading,
    Trailing,
    Ones,
    Swap,
    Left,
    Right,
}

impl Operation {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "leading_zeros" => Self::Leading,
            "trailing_zeros" => Self::Trailing,
            "count_ones" => Self::Ones,
            "byte_swap" => Self::Swap,
            "rotate_left" => Self::Left,
            "rotate_right" => Self::Right,
            _ => return None,
        })
    }
    pub fn counts(self) -> bool {
        matches!(self, Self::Leading | Self::Trailing | Self::Ones)
    }
    pub fn rotates(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
    pub fn evaluate(self, value: u64, bits: u32, shift: u32) -> u64 {
        let mask = u64::MAX >> (64 - bits);
        let n = shift % bits;
        match self {
            Self::Leading => u64::from(value.leading_zeros() - (64 - bits)),
            Self::Trailing => u64::from(value.trailing_zeros().min(bits)),
            Self::Ones => u64::from(value.count_ones()),
            Self::Swap => value.swap_bytes() >> (64 - bits),
            Self::Left => ((value << n) | (value >> ((bits - n) % bits))) & mask,
            Self::Right => ((value >> n) | (value << ((bits - n) % bits))) & mask,
        }
    }
}

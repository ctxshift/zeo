//! Explicit caller-backed byte storage primitives for the bootstrap library.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    FixedAllocator,
    Buffer,
    UninitBuffer,
    Slice,
    SliceMut,
    RawPointer,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "FixedAllocator" => Self::FixedAllocator,
            "Buffer" => Self::Buffer,
            "UninitBuffer" => Self::UninitBuffer,
            "Slice" => Self::Slice,
            "SliceMut" => Self::SliceMut,
            "RawPointer" => Self::RawPointer,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::FixedAllocator => "FixedAllocator",
            Self::Buffer => "Buffer",
            Self::UninitBuffer => "UninitBuffer",
            Self::Slice => "Slice",
            Self::SliceMut => "SliceMut",
            Self::RawPointer => "RawPointer",
        }
    }
    pub fn owns(self) -> bool {
        matches!(
            self,
            Self::FixedAllocator | Self::Buffer | Self::UninitBuffer
        )
    }
    pub fn borrows(self) -> bool {
        self != Self::RawPointer
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Fixed(usize),
    End,
    Allocate { initialized: bool, panic: bool },
    Release,
    Slice { mutable: bool },
    Length,
    Raw,
    RawRead,
    RawWrite,
    AssumeInit,
}

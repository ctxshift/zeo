//! Explicit caller-backed byte storage primitives for the bootstrap library.
use serde::{Deserialize, Serialize};
pub mod objects;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Text,
    String,
    CString,
    FixedAllocator,
    HeapAllocator,
    Buffer,
    UninitBuffer,
    Slice,
    SliceMut,
    RawPointer,
    Arena,
    Region,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "Text" => Self::Text,
            "OwnedString" => Self::String,
            "CString" => Self::CString,
            "FixedAllocator" => Self::FixedAllocator,
            "HeapAllocator" => Self::HeapAllocator,
            "Buffer" => Self::Buffer,
            "UninitBuffer" => Self::UninitBuffer,
            "Slice" => Self::Slice,
            "SliceMut" => Self::SliceMut,
            "RawPointer" => Self::RawPointer,
            "Arena" => Self::Arena,
            "Region" => Self::Region,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::String => "OwnedString",
            Self::CString => "CString",
            Self::FixedAllocator => "FixedAllocator",
            Self::HeapAllocator => "HeapAllocator",
            Self::Buffer => "Buffer",
            Self::UninitBuffer => "UninitBuffer",
            Self::Slice => "Slice",
            Self::SliceMut => "SliceMut",
            Self::RawPointer => "RawPointer",
            Self::Arena => "Arena",
            Self::Region => "Region",
        }
    }
    pub fn owns(self) -> bool {
        matches!(
            self,
            Self::String
                | Self::CString
                | Self::FixedAllocator
                | Self::HeapAllocator
                | Self::Buffer
                | Self::UninitBuffer
                | Self::Arena
                | Self::Region
        )
    }
    pub fn borrows(self) -> bool {
        !matches!(self, Self::RawPointer | Self::HeapAllocator)
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Text(crate::text::Operation),
    Object(objects::Operation),
    Vector(objects::VectorOperation),
    Fixed(usize),
    Heap,
    End,
    Allocate { initialized: bool, panic: bool },
    HeapAllocate { panic: bool },
    Resize,
    Release,
    Slice { mutable: bool },
    Subslice,
    Length,
    Copy,
    Raw,
    RawSlice,
    RawSliceMut,
    RawRead,
    RawWrite,
    AssumeInit,
    Arena(usize),
    RegionBegin,
    RegionEnd,
    RegionReset,
    RegionAllocate,
}

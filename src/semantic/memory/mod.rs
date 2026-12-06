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
    Lease,
    LeaseMut,
    RawPointer,
    SendRawPtr,
    Arena,
    Region,
    ExecBuffer,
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
            "Lease" => Self::Lease,
            "LeaseMut" => Self::LeaseMut,
            "RawPointer" => Self::RawPointer,
            "SendRawPtr" => Self::SendRawPtr,
            "Arena" => Self::Arena,
            "Region" => Self::Region,
            "ExecBuffer" => Self::ExecBuffer,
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
            Self::Lease => "Lease",
            Self::LeaseMut => "LeaseMut",
            Self::RawPointer => "RawPointer",
            Self::SendRawPtr => "SendRawPtr",
            Self::Arena => "Arena",
            Self::Region => "Region",
            Self::ExecBuffer => "ExecBuffer",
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
                | Self::ExecBuffer
        )
    }
    pub fn borrows(self) -> bool {
        !matches!(
            self,
            Self::RawPointer | Self::SendRawPtr | Self::HeapAllocator | Self::ExecBuffer
        )
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Text(crate::text::Operation),
    Object(objects::Operation),
    Vector(objects::VectorOperation),
    Map(objects::MapOperation),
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
    SlicesEqual,
    Raw,
    RawSlice,
    RawSliceMut,
    SliceAsRawPtr,
    SliceMutAsRawPtr,
    RawRead,
    RawWrite,
    RawFromAddr,
    RawAddr,
    RawNull,
    RawIsNull,
    RawCopy,
    Lease,
    RawReadUsize,
    RawWriteUsize,
    RawReadU64,
    RawWriteU64,
    RawReadU32,
    RawWriteU32,
    RawPtrFromAddr,
    RawPtrAddr,
    RawPtrNull,
    RawPtrIsNull,
    RawPtrRead,
    RawPtrWrite,
    RawPtrOffset,
    RawPtrCast,
    RawPtrToRaw,
    RawPtrFromRaw,
    SendRaw,
    UnwrapRaw,
    AssumeInit,
    Arena(usize),
    RegionBegin,
    RegionEnd,
    RegionReset,
    RegionAllocate,
    AllocExec,
    ExecPtr,
    ExecSliceMut,
    ProtectExec,
    FreeExec,
    RawToCallback,
    SizeOf(crate::check::Type),
    AlignOf(crate::check::Type),
    AsciiPrefixLen,
    FindBytes,
    IndexOf,
    Compare,
    Fill,
    RawRef,
    RawRefMut,
    SliceFromRaw,
    SliceMutFromRaw,
    BorrowSliceRaw,
    BorrowSliceRawMut,
    SliceFromArray { length: usize, mutable: bool },
    SliceAsConst,
    SliceAsMut,
    SplitAt,
    SplitAtMut,
    BorrowRaw,
    BorrowRawMut,
    RefFromRaw,
    MutFromRaw,
}

//! Typed caller-owned slots keep C alignment and active-union storage explicit.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Storage,
    Arena,
    Region,
    Vacant,
    Owner,
    Vector,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "OwnerStorage" => Self::Storage,
            "OwnerArena" => Self::Arena,
            "OwnerRegion" => Self::Region,
            "VacantSlot" => Self::Vacant,
            "RegionOwner" => Self::Owner,
            "VectorStorage" => Self::Vector,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Storage => "OwnerStorage",
            Self::Arena => "OwnerArena",
            Self::Region => "OwnerRegion",
            Self::Vacant => "VacantSlot",
            Self::Owner => "RegionOwner",
            Self::Vector => "VectorStorage",
        }
    }
    pub fn owns(self) -> bool {
        self != Self::Storage
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum VectorOperation {
    Fixed(usize),
    Heap(crate::check::Type),
    Grow,
    Push(crate::check::Type),
    Pop(crate::check::Type),
    Clear,
    Get {
        mutable: bool,
        element: crate::check::Type,
    },
    Length,
    Capacity,
    End,
    CopyToRaw(crate::check::Type),
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum MapOperation {
    Heap {
        key: crate::check::Type,
        value: crate::check::Type,
    },
    Insert {
        key: crate::check::Type,
        value: crate::check::Type,
    },
    Get {
        mutable: bool,
        key: crate::check::Type,
        value: crate::check::Type,
    },
    Remove {
        key: crate::check::Type,
        value: crate::check::Type,
    },
    Contains {
        key: crate::check::Type,
    },
    Length,
    Capacity,
    End {
        key: crate::check::Type,
        value: crate::check::Type,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Storage,
    Arena(usize),
    Begin,
    End,
    Reset,
    Reserve,
    Cancel,
    Place,
    Borrow,
    Take,
}

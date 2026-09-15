//! Typed caller-owned slots keep C alignment and active-union storage explicit.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Storage,
    Arena,
    Region,
    Vacant,
    Owner,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "OwnerStorage" => Self::Storage,
            "OwnerArena" => Self::Arena,
            "OwnerRegion" => Self::Region,
            "VacantSlot" => Self::Vacant,
            "RegionOwner" => Self::Owner,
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
        }
    }
    pub fn owns(self) -> bool {
        self != Self::Storage
    }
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

//! Local cooperative cancellation; token borrows keep signal storage alive.
use crate::aggregate::{EnumerationKind, Shape, Types, Variant};
use crate::check::Type;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Source,
    Token,
}
impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "CancelSource" => Some(Self::Source),
            "CancelToken" => Some(Self::Token),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Source => "CancelSource",
            Self::Token => "CancelToken",
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Source,
    Token,
    Request,
    Requested,
    Check,
    Shield,
}
impl Types {
    pub fn cancellation(&mut self, kind: Kind) -> Type {
        let shape = Shape::Cancellation(kind);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }
    pub fn cancellation_kind(&self, ty: Type) -> Option<Kind> {
        if let Type::Aggregate(key) = ty
            && let Shape::Cancellation(kind) = self.get(key)
        {
            Some(*kind)
        } else {
            None
        }
    }
    pub fn cancelled(&mut self) -> Type {
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Cancellation,
            variants: vec![Variant {
                name: "Requested".into(),
                payload: None,
            }],
        };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }
}

//! Audited scalar interior-mutability contracts.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Atomic,
    Cell,
}
impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "AtomicI32" => Some(Self::Atomic),
            "CellI32" => Some(Self::Cell),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Atomic => "AtomicI32",
            Self::Cell => "CellI32",
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Create(Kind),
    Load(Kind),
    Store(Kind),
    WrappingFetchAdd,
}
impl Types {
    pub fn interior(&mut self, kind: Kind) -> Type {
        let shape = Shape::Interior(kind);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }
    pub fn interior_kind(&self, ty: Type) -> Option<Kind> {
        if let Type::Aggregate(key) = ty
            && let Shape::Interior(kind) = self.get(key)
        {
            Some(*kind)
        } else {
            None
        }
    }
    pub fn noncopy(&self, ty: Type) -> bool {
        if self.owns_resources(ty) || self.exclusive_reference(ty) {
            return true;
        }
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Interior(_) => true,
            Shape::Record { fields, .. } => fields.iter().any(|f| self.noncopy(f.ty)),
            Shape::Tuple(fields) => fields.iter().any(|t| self.noncopy(*t)),
            Shape::Array { element, length } => *length > 0 && self.noncopy(*element),
            Shape::Enumeration { variants, .. } => variants
                .iter()
                .any(|v| v.payload.is_some_and(|t| self.noncopy(t))),
            Shape::Closure(c) => c.captures.iter().any(|t| self.noncopy(*t)),
            _ => false,
        }
    }
}

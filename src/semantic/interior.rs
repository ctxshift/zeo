//! Audited scalar interior-mutability contracts.
use crate::aggregate::{Shape, Types};
use crate::arithmetic::integer::Integer;
use crate::check::Type;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AtomicKind {
    Bool,
    I32,
    U32,
    Usize,
    I64,
    U64,
}

impl AtomicKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bool => "AtomicBool",
            Self::I32 => "AtomicI32",
            Self::U32 => "AtomicU32",
            Self::Usize => "AtomicUsize",
            Self::I64 => "AtomicI64",
            Self::U64 => "AtomicU64",
        }
    }

    pub fn c_type(self) -> &'static str {
        match self {
            Self::Bool => "zeo_atomic_bool",
            Self::I32 => "zeo_atomic_i32",
            Self::U32 => "zeo_atomic_u32",
            Self::Usize => "zeo_atomic_usize",
            Self::I64 => "zeo_atomic_i64",
            Self::U64 => "zeo_atomic_u64",
        }
    }

    pub fn c_prefix(self) -> &'static str {
        match self {
            Self::Bool => "zeo_atomic_bool",
            Self::I32 => "zeo_atomic_i32",
            Self::U32 => "zeo_atomic_u32",
            Self::Usize => "zeo_atomic_usize",
            Self::I64 => "zeo_atomic_i64",
            Self::U64 => "zeo_atomic_u64",
        }
    }

    pub fn value_type(self, pointer_bits: u8) -> Type {
        match self {
            Self::Bool => Type::Bool,
            Self::I32 => Type::I32,
            Self::U32 => Type::Integer(Integer {
                signed: false,
                bits: 32,
                index: false,
            }),
            Self::Usize => Type::Integer(Integer {
                signed: false,
                bits: pointer_bits,
                index: true,
            }),
            Self::I64 => Type::Integer(Integer {
                signed: true,
                bits: 64,
                index: false,
            }),
            Self::U64 => Type::Integer(Integer {
                signed: false,
                bits: 64,
                index: false,
            }),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Atomic(AtomicKind),
    Cell,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "AtomicBool" => Some(Self::Atomic(AtomicKind::Bool)),
            "AtomicI32" => Some(Self::Atomic(AtomicKind::I32)),
            "AtomicU32" => Some(Self::Atomic(AtomicKind::U32)),
            "AtomicUsize" => Some(Self::Atomic(AtomicKind::Usize)),
            "AtomicI64" => Some(Self::Atomic(AtomicKind::I64)),
            "AtomicU64" => Some(Self::Atomic(AtomicKind::U64)),
            "CellI32" => Some(Self::Cell),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Atomic(kind) => kind.name(),
            Self::Cell => "CellI32",
        }
    }

    pub fn is_atomic(self) -> bool {
        matches!(self, Self::Atomic(_))
    }

    pub fn value_type(self, pointer_bits: u8) -> Type {
        match self {
            Self::Atomic(kind) => kind.value_type(pointer_bits),
            Self::Cell => Type::I32,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Create(Kind),
    Load(Kind),
    Store(Kind),
    WrappingFetchAdd(AtomicKind),
    CompareExchange { kind: AtomicKind, weak: bool },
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
            Shape::Interior(_) | Shape::Sync(crate::sync::Kind::SpinLock(_)) => true,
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

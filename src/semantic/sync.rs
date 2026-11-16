//! Synchronization primitives with explicit resource cleanup obligations.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Mutex,
    RwLock,
    Condvar,
    Thread,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "Mutex" => Some(Self::Mutex),
            "RwLock" => Some(Self::RwLock),
            "Condvar" => Some(Self::Condvar),
            "Thread" => Some(Self::Thread),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Mutex => "Mutex",
            Self::RwLock => "RwLock",
            Self::Condvar => "Condvar",
            Self::Thread => "Thread",
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Mutex,
    Lock,
    Unlock,
    Destroy,
    RwLock,
    ReadLock,
    ReadUnlock,
    WriteLock,
    WriteUnlock,
    DestroyRwLock,
    Condvar,
    CondWait,
    CondSignal,
    CondBroadcast,
    DestroyCondvar,
    SpawnThread,
    JoinThread,
}

impl Types {
    pub fn sync(&mut self, kind: Kind) -> Type {
        let shape = Shape::Sync(kind);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn sync_kind(&self, ty: Type) -> Option<Kind> {
        if let Type::Aggregate(key) = ty
            && let Shape::Sync(kind) = self.get(key)
        {
            Some(*kind)
        } else {
            None
        }
    }
}

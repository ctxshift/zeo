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
    MutexValue(Type),
    MutexGuard(Type),
    RwLockValue(Type),
    RwReadGuard(Type),
    RwWriteGuard(Type),
    SpinLock(Type),
    SpinGuard(Type),
    Arc(Type),
    JoinHandle(Type),
    ScopedThread(Type),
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

    pub fn inner(self) -> Option<Type> {
        match self {
            Self::MutexValue(ty)
            | Self::MutexGuard(ty)
            | Self::RwLockValue(ty)
            | Self::RwReadGuard(ty)
            | Self::RwWriteGuard(ty)
            | Self::SpinLock(ty)
            | Self::SpinGuard(ty)
            | Self::Arc(ty)
            | Self::JoinHandle(ty)
            | Self::ScopedThread(ty) => Some(ty),
            Self::Mutex | Self::RwLock | Self::Condvar | Self::Thread => None,
        }
    }

    pub fn display_name(self, types: &Types) -> String {
        match self {
            Self::Mutex => "Mutex".into(),
            Self::RwLock => "RwLock".into(),
            Self::Condvar => "Condvar".into(),
            Self::Thread => "Thread".into(),
            Self::MutexValue(ty) => format!("Mutex<{}>", types.name(ty)),
            Self::MutexGuard(ty) => format!("MutexGuard<{}>", types.name(ty)),
            Self::RwLockValue(ty) => format!("RwLock<{}>", types.name(ty)),
            Self::RwReadGuard(ty) => format!("RwReadGuard<{}>", types.name(ty)),
            Self::RwWriteGuard(ty) => format!("RwWriteGuard<{}>", types.name(ty)),
            Self::SpinLock(ty) => format!("SpinLock<{}>", types.name(ty)),
            Self::SpinGuard(ty) => format!("SpinGuard<{}>", types.name(ty)),
            Self::Arc(ty) => format!("Arc<{}>", types.name(ty)),
            Self::JoinHandle(ty) => format!("JoinHandle<{}>", types.name(ty)),
            Self::ScopedThread(ty) => format!("ScopedThread<{}>", types.name(ty)),
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Mutex,
    MutexValue,
    Lock,
    LockValue,
    TryLock,
    TryLockValue,
    Unlock,
    UnlockMutexGuard,
    IntoInnerMutex,
    SpinLock,
    LockSpin,
    TryLockSpin,
    UnlockSpinGuard,
    IntoInnerSpinLock,
    Destroy,
    DestroyMutexValue,
    RwLock,
    RwLockValue,
    ReadLock,
    ReadLockValue,
    TryReadLock,
    TryReadLockValue,
    ReadUnlock,
    UnlockRwReadGuard,
    WriteLock,
    WriteLockValue,
    TryWriteLock,
    TryWriteLockValue,
    WriteUnlock,
    UnlockRwWriteGuard,
    IntoInnerRwLock,
    DestroyRwLock,
    DestroyRwLockValue,
    GuardGet,
    GuardGetMut,
    Condvar,
    CondWait,
    CondWaitGuard,
    CondWaitTimeout,
    CondWaitTimeoutGuard,
    CondSignal,
    CondBroadcast,
    DestroyCondvar,
    Arc,
    TryArc,
    ArcClone,
    ArcGet,
    ArcCount,
    ArcRelease,
    ArcDrop,
    SpawnThread,
    JoinThread,
    SpawnClosure {
        function: usize,
        scoped: bool,
        offset: usize,
    },
    JoinClosure,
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

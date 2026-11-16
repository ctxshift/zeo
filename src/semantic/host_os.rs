//! Host OS primitives (`std.env`, `std.io`, `std.fs`, `std.time`).
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    File,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "File" => Some(Self::File),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::File => "File",
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    EnvArgCount,
    EnvArgAt,
    EnvVar,
    IoStdoutWrite,
    IoStderrWrite,
    IoStdinRead,
    FsOpenRead,
    FsOpenWrite,
    FsRead,
    FsWrite,
    FsSize,
    FsExists,
    FsIsDir,
    FsIsFile,
    FsStatSize,
    FsReadDir,
    FsClose,
    OsRandomBytes,
    TimeMonotonicNs,
    TimeSleepMs,
}

impl Types {
    pub fn host_os(&mut self, kind: Kind) -> Type {
        let shape = Shape::HostOs(kind);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn host_os_kind(&self, ty: Type) -> Option<Kind> {
        if let Type::Aggregate(key) = ty
            && let Shape::HostOs(kind) = self.get(key)
        {
            Some(*kind)
        } else {
            None
        }
    }
}

//! Host OS primitives (`intrinsic.env`, `intrinsic.io`, `intrinsic.fs`, `intrinsic.time`).
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    File,
    MappedFile,
    DynLib,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "File" => Some(Self::File),
            "MappedFile" => Some(Self::MappedFile),
            "DynLib" => Some(Self::DynLib),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::MappedFile => "MappedFile",
            Self::DynLib => "DynLib",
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
    FsMmapRead,
    FsMappedSlice,
    FsMappedLen,
    FsUnmap,
    OsCpuCount,
    OsCurrentExe,
    OsDlopen,
    OsDlsym,
    OsDlclose,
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

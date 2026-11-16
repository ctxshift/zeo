//! Host TCP networking and readiness polling types and operations.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    TcpListener,
    TcpStream,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "TcpListener" => Some(Self::TcpListener),
            "TcpStream" => Some(Self::TcpStream),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::TcpListener => "TcpListener",
            Self::TcpStream => "TcpStream",
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Bind,
    Accept,
    ListenerSetNonblocking,
    ListenerFd,
    ListenerPort,
    CloseListener,
    Connect,
    Read,
    Write,
    StreamSetNonblocking,
    StreamFd,
    CloseStream,
    PollIn,
    PollOut,
    PollErr,
    PollHup,
    PollFd,
}

impl Types {
    pub fn net(&mut self, kind: Kind) -> Type {
        let shape = Shape::Net(kind);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn net_kind(&self, ty: Type) -> Option<Kind> {
        if let Type::Aggregate(key) = ty
            && let Shape::Net(kind) = self.get(key)
        {
            Some(*kind)
        } else {
            None
        }
    }
}

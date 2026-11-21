//! Host TCP networking and readiness polling types and operations.
use crate::aggregate::{Shape, Types};
use crate::check::Type;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    TcpListener,
    TcpStream,
    UdpSocket,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "TcpListener" => Some(Self::TcpListener),
            "TcpStream" => Some(Self::TcpStream),
            "UdpSocket" => Some(Self::UdpSocket),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::TcpListener => "TcpListener",
            Self::TcpStream => "TcpStream",
            Self::UdpSocket => "UdpSocket",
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
    ConnectNonblocking,
    ConnectAddr4Nonblocking,
    Read,
    Write,
    StreamSetNonblocking,
    StreamSetNodelay,
    StreamSetKeepalive,
    StreamSetSendBuffer,
    StreamSetRecvBuffer,
    StreamError,
    StreamShutdown,
    StreamLocalAddr4,
    StreamPeerAddr4,
    ListenerAddr4,
    StreamFd,
    CloseStream,
    UdpBind,
    UdpSendTo,
    UdpRecv,
    UdpSetNonblocking,
    UdpFd,
    UdpPort,
    CloseUdp,
    RawOpenTcp,
    RawBind4,
    RawListen,
    RawAccept,
    RawConnect4,
    RawRecv,
    RawSend,
    RawAddr4,
    RawShutdown,
    RawClose,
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

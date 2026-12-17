use super::{
    Checker, Diagnostic, Expression, ExpressionKind, Integer, Result, Token, Type, syntax,
};
use crate::net::{Kind, Operation as Op};

impl Checker<'_> {
    fn reject_net_on_wasm(&self, namespace: &str, token: &Token) -> Result<()> {
        if self.project.settings.platform.is_wasm() {
            return Err(Diagnostic::new(
                token.offset,
                format!("{namespace} is not supported on WebAssembly targets"),
            ));
        }
        Ok(())
    }

    fn usize_type(&self) -> Type {
        Type::Integer(Integer {
            signed: false,
            bits: self.project.settings.pointer_bits,
            index: true,
        })
    }

    fn u8_type() -> Type {
        Type::Integer(Integer {
            signed: false,
            bits: 8,
            index: false,
        })
    }

    fn u16_type() -> Type {
        Type::Integer(Integer {
            signed: false,
            bits: 16,
            index: false,
        })
    }

    fn u32_type() -> Type {
        Type::Integer(Integer {
            signed: false,
            bits: 32,
            index: false,
        })
    }

    pub(super) fn net_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        self.reject_net_on_wasm("intrinsic.net", token)?;
        let (op, arity) = match name {
            "bind" => (Op::Bind, 2),
            "accept" => (Op::Accept, 1),
            "set_nonblocking" => (Op::ListenerSetNonblocking, 2),
            "listener_fd" => (Op::ListenerFd, 1),
            "listener_port" => (Op::ListenerPort, 1),
            "listener_addr4" => (Op::ListenerAddr4, 1),
            "close_listener" => (Op::CloseListener, 1),
            "connect" => (Op::Connect, 2),
            "connect_nonblocking" => (Op::ConnectNonblocking, 2),
            "read" => (Op::Read, 2),
            "write" => (Op::Write, 2),
            "stream_set_nodelay" => (Op::StreamSetNodelay, 2),
            "stream_set_keepalive" => (Op::StreamSetKeepalive, 2),
            "stream_set_send_buffer" => (Op::StreamSetSendBuffer, 2),
            "stream_set_recv_buffer" => (Op::StreamSetRecvBuffer, 2),
            "stream_error" => (Op::StreamError, 1),
            "stream_shutdown" => (Op::StreamShutdown, 2),
            "stream_local_addr4" => (Op::StreamLocalAddr4, 1),
            "stream_peer_addr4" => (Op::StreamPeerAddr4, 1),
            "stream_fd" => (Op::StreamFd, 1),
            "close_stream" => (Op::CloseStream, 1),
            "udp_bind" => (Op::UdpBind, 2),
            "udp_send_to" => (Op::UdpSendTo, 4),
            "udp_recv" => (Op::UdpRecv, 2),
            "udp_fd" => (Op::UdpFd, 1),
            "udp_port" => (Op::UdpPort, 1),
            "close_udp" => (Op::CloseUdp, 1),
            "raw_open_tcp" => (Op::RawOpenTcp, 0),
            "raw_bind4" => (Op::RawBind4, 3),
            "raw_listen" => (Op::RawListen, 2),
            "raw_accept" => (Op::RawAccept, 1),
            "connect_addr4_nonblocking" => (Op::ConnectAddr4Nonblocking, 2),
            "raw_connect4" => (Op::RawConnect4, 3),
            "raw_recv" => (Op::RawRecv, 3),
            "raw_send" => (Op::RawSend, 3),
            "raw_addr4" => (Op::RawAddr4, 2),
            "raw_shutdown" => (Op::RawShutdown, 2),
            "raw_close" => (Op::RawClose, 1),
            _ => {
                return Err(Diagnostic::new(token.offset, "unknown net operation"));
            }
        };
        if matches!(
            op,
            Op::RawOpenTcp
                | Op::RawBind4
                | Op::RawListen
                | Op::RawAccept
                | Op::RawConnect4
                | Op::RawRecv
                | Op::RawSend
                | Op::RawAddr4
                | Op::RawShutdown
                | Op::RawClose
        ) && self.unsafe_depth == 0
        {
            return Err(Diagnostic::new(
                token.offset,
                "raw socket operation requires an unsafe block",
            ));
        }
        if args.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong net operation argument count",
            ));
        }
        let require_net_ref =
            |checker: &Self, ty: Type, expected: Kind, want_mut: bool, msg: &str| {
                if !checker
                    .types
                    .reference_parts(ty)
                    .is_some_and(|(inner, mutable)| {
                        mutable == want_mut && checker.types.net_kind(inner) == Some(expected)
                    })
                {
                    return Err(Diagnostic::new(token.offset, msg));
                }
                Ok(())
            };
        let net_error = self.types.net_error();
        match op {
            Op::Bind
            | Op::Connect
            | Op::ConnectNonblocking
            | Op::ConnectAddr4Nonblocking
            | Op::UdpBind => {
                let host_ty = if matches!(op, Op::ConnectAddr4Nonblocking) {
                    Self::u32_type()
                } else {
                    self.types.memory(crate::memory::Kind::Text)
                };
                let host = self.expression_with(&args[0], Some(host_ty))?;
                self.require(host.ty, host_ty, args[0].span())?;
                let u16_ty = Self::u16_type();
                let port = self.expression_with(&args[1], Some(u16_ty))?;
                self.require(port.ty, u16_ty, args[1].span())?;
                let ok_ty = match op {
                    Op::Bind => self.types.net(Kind::TcpListener),
                    Op::Connect | Op::ConnectNonblocking | Op::ConnectAddr4Nonblocking => {
                        self.types.net(Kind::TcpStream)
                    }
                    Op::UdpBind => self.types.net(Kind::UdpSocket),
                    _ => unreachable!(),
                };
                let result_ty = self.types.result(ok_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![host, port]),
                })
            }
            Op::Accept => {
                let listener = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    listener.ty,
                    Kind::TcpListener,
                    false,
                    "intrinsic.net.accept requires a shared reference to a TcpListener",
                )?;
                let stream_ty = self.types.net(Kind::TcpStream);
                let result_ty = self.types.result(stream_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![listener]),
                })
            }
            Op::ListenerSetNonblocking => {
                let target = self.expression(&args[0])?;
                let resolved = match self.types.reference_parts(target.ty) {
                    Some((inner, false))
                        if self.types.net_kind(inner) == Some(Kind::TcpListener) =>
                    {
                        Op::ListenerSetNonblocking
                    }
                    Some((inner, false)) if self.types.net_kind(inner) == Some(Kind::TcpStream) => {
                        Op::StreamSetNonblocking
                    }
                    Some((inner, false)) if self.types.net_kind(inner) == Some(Kind::UdpSocket) => {
                        Op::UdpSetNonblocking
                    }
                    _ => {
                        return Err(Diagnostic::new(
                            args[0].span().start,
                            "intrinsic.net.set_nonblocking requires &TcpListener, &TcpStream, or &UdpSocket",
                        ));
                    }
                };
                let nonblocking = self.expression_with(&args[1], Some(Type::Bool))?;
                self.require(nonblocking.ty, Type::Bool, args[1].span())?;
                let result_ty = self.types.result(Type::Void, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(resolved, vec![target, nonblocking]),
                })
            }
            Op::ListenerFd => {
                let listener = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    listener.ty,
                    Kind::TcpListener,
                    false,
                    "intrinsic.net.listener_fd requires a shared reference to a TcpListener",
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.usize_type(),
                    kind: ExpressionKind::Net(op, vec![listener]),
                })
            }
            Op::ListenerPort => {
                let listener = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    listener.ty,
                    Kind::TcpListener,
                    false,
                    "intrinsic.net.listener_port requires a shared reference to a TcpListener",
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: Self::u16_type(),
                    kind: ExpressionKind::Net(op, vec![listener]),
                })
            }
            Op::CloseListener => {
                let listener_ty = self.types.net(Kind::TcpListener);
                let target = self.expression_with(&args[0], Some(listener_ty))?;
                self.require(target.ty, listener_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Net(op, vec![target]),
                })
            }
            Op::Read => {
                let stream = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    stream.ty,
                    Kind::TcpStream,
                    true,
                    "intrinsic.net.read requires a mutable reference to a TcpStream",
                )?;
                let slice_mut_ty = self.types.memory(crate::memory::Kind::SliceMut);
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                let usize_ty = self.usize_type();
                let result_ty = self.types.result(usize_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![stream, buf]),
                })
            }
            Op::Write => {
                let stream = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    stream.ty,
                    Kind::TcpStream,
                    true,
                    "intrinsic.net.write requires a mutable reference to a TcpStream",
                )?;
                let slice_ty = self.types.memory(crate::memory::Kind::Slice);
                let buf = self.expression_with(&args[1], Some(slice_ty))?;
                self.require(buf.ty, slice_ty, args[1].span())?;
                let usize_ty = self.usize_type();
                let result_ty = self.types.result(usize_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![stream, buf]),
                })
            }
            Op::StreamFd => {
                let stream = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    stream.ty,
                    Kind::TcpStream,
                    false,
                    "intrinsic.net.stream_fd requires a shared reference to a TcpStream",
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.usize_type(),
                    kind: ExpressionKind::Net(op, vec![stream]),
                })
            }
            Op::StreamSetNodelay | Op::StreamSetKeepalive => {
                let stream = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    stream.ty,
                    Kind::TcpStream,
                    false,
                    "intrinsic.net stream option requires a shared reference to a TcpStream",
                )?;
                let enabled = self.expression_with(&args[1], Some(Type::Bool))?;
                self.require(enabled.ty, Type::Bool, args[1].span())?;
                let result_ty = self.types.result(Type::Void, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![stream, enabled]),
                })
            }
            Op::StreamSetSendBuffer | Op::StreamSetRecvBuffer => {
                let stream = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    stream.ty,
                    Kind::TcpStream,
                    false,
                    "intrinsic.net stream buffer option requires a shared reference to a TcpStream",
                )?;
                let usize_ty = self.usize_type();
                let size = self.expression_with(&args[1], Some(usize_ty))?;
                self.require(size.ty, usize_ty, args[1].span())?;
                let result_ty = self.types.result(Type::Void, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![stream, size]),
                })
            }
            Op::StreamError => {
                let stream = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    stream.ty,
                    Kind::TcpStream,
                    false,
                    "intrinsic.net.stream_error requires a shared reference to a TcpStream",
                )?;
                let result_ty = self.types.result(Type::I32, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![stream]),
                })
            }
            Op::StreamShutdown => {
                let stream = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    stream.ty,
                    Kind::TcpStream,
                    false,
                    "intrinsic.net.stream_shutdown requires a shared reference to a TcpStream",
                )?;
                let how = self.expression_with(&args[1], Some(Type::I32))?;
                self.require(how.ty, Type::I32, args[1].span())?;
                let result_ty = self.types.result(Type::Void, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![stream, how]),
                })
            }
            Op::StreamLocalAddr4 | Op::StreamPeerAddr4 | Op::ListenerAddr4 => {
                let target = self.expression(&args[0])?;
                let expected = if matches!(op, Op::ListenerAddr4) {
                    Kind::TcpListener
                } else {
                    Kind::TcpStream
                };
                require_net_ref(
                    self,
                    target.ty,
                    expected,
                    false,
                    "intrinsic.net address query requires a shared reference to the socket",
                )?;
                let addr_ty = self
                    .types
                    .tuple(vec![Self::u32_type(), Self::u16_type()], token)?;
                let result_ty = self.types.result(addr_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![target]),
                })
            }
            Op::CloseStream => {
                let stream_ty = self.types.net(Kind::TcpStream);
                let target = self.expression_with(&args[0], Some(stream_ty))?;
                self.require(target.ty, stream_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Net(op, vec![target]),
                })
            }
            Op::UdpSendTo => {
                let sock = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    sock.ty,
                    Kind::UdpSocket,
                    true,
                    "intrinsic.net.udp_send_to requires a mutable reference to a UdpSocket",
                )?;
                let text_ty = self.types.memory(crate::memory::Kind::Text);
                let host = self.expression_with(&args[1], Some(text_ty))?;
                self.require(host.ty, text_ty, args[1].span())?;
                let u16_ty = Self::u16_type();
                let port = self.expression_with(&args[2], Some(u16_ty))?;
                self.require(port.ty, u16_ty, args[2].span())?;
                let slice_ty = self.types.memory(crate::memory::Kind::Slice);
                let data = self.expression_with(&args[3], Some(slice_ty))?;
                self.require(data.ty, slice_ty, args[3].span())?;
                let usize_ty = self.usize_type();
                let result_ty = self.types.result(usize_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![sock, host, port, data]),
                })
            }
            Op::UdpRecv => {
                let sock = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    sock.ty,
                    Kind::UdpSocket,
                    true,
                    "intrinsic.net.udp_recv requires a mutable reference to a UdpSocket",
                )?;
                let slice_mut_ty = self.types.memory(crate::memory::Kind::SliceMut);
                let buf = self.expression_with(&args[1], Some(slice_mut_ty))?;
                self.require(buf.ty, slice_mut_ty, args[1].span())?;
                let usize_ty = self.usize_type();
                let result_ty = self.types.result(usize_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![sock, buf]),
                })
            }
            Op::UdpFd => {
                let sock = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    sock.ty,
                    Kind::UdpSocket,
                    false,
                    "intrinsic.net.udp_fd requires a shared reference to a UdpSocket",
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: self.usize_type(),
                    kind: ExpressionKind::Net(op, vec![sock]),
                })
            }
            Op::UdpPort => {
                let sock = self.expression(&args[0])?;
                require_net_ref(
                    self,
                    sock.ty,
                    Kind::UdpSocket,
                    false,
                    "intrinsic.net.udp_port requires a shared reference to a UdpSocket",
                )?;
                Ok(Expression {
                    source_offset: None,
                    ty: Self::u16_type(),
                    kind: ExpressionKind::Net(op, vec![sock]),
                })
            }
            Op::CloseUdp => {
                let sock_ty = self.types.net(Kind::UdpSocket);
                let target = self.expression_with(&args[0], Some(sock_ty))?;
                self.require(target.ty, sock_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Net(op, vec![target]),
                })
            }
            Op::RawOpenTcp => {
                let usize_ty = self.usize_type();
                let result_ty = self.types.result(usize_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![]),
                })
            }
            Op::RawBind4 | Op::RawConnect4 => {
                let usize_ty = self.usize_type();
                let fd = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(fd.ty, usize_ty, args[0].span())?;
                let u32_ty = Self::u32_type();
                let ip_be = self.expression_with(&args[1], Some(u32_ty))?;
                self.require(ip_be.ty, u32_ty, args[1].span())?;
                let u16_ty = Self::u16_type();
                let port = self.expression_with(&args[2], Some(u16_ty))?;
                self.require(port.ty, u16_ty, args[2].span())?;
                let result_ty = self.types.result(Type::Void, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![fd, ip_be, port]),
                })
            }
            Op::RawListen | Op::RawShutdown => {
                let usize_ty = self.usize_type();
                let fd = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(fd.ty, usize_ty, args[0].span())?;
                let option = self.expression_with(&args[1], Some(Type::I32))?;
                self.require(option.ty, Type::I32, args[1].span())?;
                let result_ty = self.types.result(Type::Void, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![fd, option]),
                })
            }
            Op::RawAccept => {
                let usize_ty = self.usize_type();
                let lfd = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(lfd.ty, usize_ty, args[0].span())?;
                let result_ty = self.types.result(usize_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![lfd]),
                })
            }
            Op::RawRecv | Op::RawSend => {
                let usize_ty = self.usize_type();
                let fd = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(fd.ty, usize_ty, args[0].span())?;
                let ptr_ty = self.types.raw_ptr(Self::u8_type());
                let buf = self.expression_with(&args[1], Some(ptr_ty))?;
                if self.types.raw_ptr_element(buf.ty) != Some(Self::u8_type()) {
                    let msg = if matches!(op, Op::RawRecv) {
                        "intrinsic.net.raw_recv requires RawPtr<u8>"
                    } else {
                        "intrinsic.net.raw_send requires RawPtr<u8>"
                    };
                    return Err(Diagnostic::new(args[1].span().start, msg));
                }
                let len = self.expression_with(&args[2], Some(usize_ty))?;
                self.require(len.ty, usize_ty, args[2].span())?;
                let result_ty = self.types.result(usize_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![fd, buf, len]),
                })
            }
            Op::RawAddr4 => {
                let usize_ty = self.usize_type();
                let fd = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(fd.ty, usize_ty, args[0].span())?;
                let peer = self.expression_with(&args[1], Some(Type::Bool))?;
                self.require(peer.ty, Type::Bool, args[1].span())?;
                let addr_ty = self
                    .types
                    .tuple(vec![Self::u32_type(), Self::u16_type()], token)?;
                let result_ty = self.types.result(addr_ty, net_error, token)?;
                Ok(Expression {
                    source_offset: None,
                    ty: result_ty,
                    kind: ExpressionKind::Net(op, vec![fd, peer]),
                })
            }
            Op::RawClose => {
                let usize_ty = self.usize_type();
                let fd = self.expression_with(&args[0], Some(usize_ty))?;
                self.require(fd.ty, usize_ty, args[0].span())?;
                Ok(Expression {
                    source_offset: None,
                    ty: Type::Void,
                    kind: ExpressionKind::Net(op, vec![fd]),
                })
            }
            Op::StreamSetNonblocking
            | Op::UdpSetNonblocking
            | Op::PollIn
            | Op::PollOut
            | Op::PollErr
            | Op::PollHup
            | Op::PollFd => unreachable!(),
        }
    }

    pub(super) fn poll_constant(&self, token: &Token) -> Result<Option<Expression>> {
        if self.intrinsic_shadowed("poll", token) {
            return Ok(None);
        }
        let intrinsic = self.intrinsic_name(&token.text);
        let Some(name) = intrinsic.strip_prefix("poll.") else {
            return Ok(None);
        };
        if !crate::aggregate::Types::builtin_generic(self.project, self.file, "poll") {
            return Ok(None);
        }
        let op = match name {
            "POLLIN" => Op::PollIn,
            "POLLOUT" => Op::PollOut,
            "POLLERR" => Op::PollErr,
            "POLLHUP" => Op::PollHup,
            _ => return Ok(None),
        };
        self.reject_net_on_wasm("intrinsic.poll", token)?;
        Ok(Some(Expression {
            source_offset: None,
            ty: Type::I32,
            kind: ExpressionKind::Net(op, vec![]),
        }))
    }

    pub(super) fn poll_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        self.reject_net_on_wasm("intrinsic.poll", token)?;
        if name != "poll_fd" {
            return Err(Diagnostic::new(token.offset, "unknown poll operation"));
        }
        if args.len() != 3 {
            return Err(Diagnostic::new(
                token.offset,
                "wrong poll operation argument count",
            ));
        }
        let usize_ty = self.usize_type();
        let fd = self.expression_with(&args[0], Some(usize_ty))?;
        self.require(fd.ty, usize_ty, args[0].span())?;
        let events = self.expression_with(&args[1], Some(Type::I32))?;
        self.require(events.ty, Type::I32, args[1].span())?;
        let timeout_ms = self.expression_with(&args[2], Some(Type::I32))?;
        self.require(timeout_ms.ty, Type::I32, args[2].span())?;
        let net_error = self.types.net_error();
        let result_ty = self.types.result(Type::I32, net_error, token)?;
        Ok(Expression {
            source_offset: None,
            ty: result_ty,
            kind: ExpressionKind::Net(Op::PollFd, vec![fd, events, timeout_ms]),
        })
    }
}

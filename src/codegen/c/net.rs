use super::{Emitter, Expression, Type};
use crate::net::Operation as Op;

impl Emitter<'_> {
    pub(super) fn net_operation(&mut self, op: Op, args: &[Expression], ty: Type) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        match op {
            Op::Bind => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_bind({}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::Accept => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_accept({}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0]
                ));
                result
            }
            Op::ListenerSetNonblocking => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_listener_set_nonblocking({}, {}, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::ListenerFd => self.temporary(ty, &format!("zeo_net_listener_fd({})", values[0])),
            Op::ListenerPort => {
                self.temporary(ty, &format!("zeo_net_listener_port({})", values[0]))
            }
            Op::CloseListener => {
                self.line(&format!("zeo_net_close_listener({});", values[0]));
                String::new()
            }
            Op::Connect => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_connect({}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::ConnectNonblocking | Op::ConnectAddr4Nonblocking => {
                let helper = if matches!(op, Op::ConnectAddr4Nonblocking) {
                    "zeo_net_connect_addr4_nonblocking"
                } else {
                    "zeo_net_connect_nonblocking"
                };
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if ({helper}({}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::Read => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_read({}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::Write => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_write({}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::StreamSetNonblocking => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_stream_set_nonblocking({}, {}, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::StreamSetNodelay
            | Op::StreamSetKeepalive
            | Op::StreamSetSendBuffer
            | Op::StreamSetRecvBuffer
            | Op::StreamShutdown => {
                let helper = match op {
                    Op::StreamSetNodelay => "zeo_net_stream_set_nodelay",
                    Op::StreamSetKeepalive => "zeo_net_stream_set_keepalive",
                    Op::StreamSetSendBuffer => "zeo_net_stream_set_send_buffer",
                    Op::StreamSetRecvBuffer => "zeo_net_stream_set_recv_buffer",
                    Op::StreamShutdown => "zeo_net_stream_shutdown",
                    _ => unreachable!(),
                };
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if ({helper}({}, {}, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::StreamError => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_stream_error({}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0]
                ));
                result
            }
            Op::StreamLocalAddr4 | Op::StreamPeerAddr4 | Op::ListenerAddr4 => {
                let helper = match op {
                    Op::StreamLocalAddr4 => "zeo_net_stream_local_addr4",
                    Op::StreamPeerAddr4 => "zeo_net_stream_peer_addr4",
                    Op::ListenerAddr4 => "zeo_net_listener_addr4",
                    _ => unreachable!(),
                };
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if ({helper}({}, &{result}.payload.v0.f0.f0, &{result}.payload.v0.f0.f1, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0]
                ));
                result
            }
            Op::StreamFd => self.temporary(ty, &format!("zeo_net_stream_fd({})", values[0])),
            Op::CloseStream => {
                self.line(&format!("zeo_net_close_stream({});", values[0]));
                String::new()
            }
            Op::UdpBind => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_udp_bind({}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::UdpSendTo => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_udp_send_to({}, {}, {}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1], values[2], values[3]
                ));
                result
            }
            Op::UdpRecv => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_udp_recv({}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::UdpSetNonblocking => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_udp_set_nonblocking({}, {}, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::UdpFd => self.temporary(ty, &format!("zeo_net_udp_fd({})", values[0])),
            Op::UdpPort => self.temporary(ty, &format!("zeo_net_udp_port({})", values[0])),
            Op::CloseUdp => {
                self.line(&format!("zeo_net_close_udp({});", values[0]));
                String::new()
            }
            Op::RawOpenTcp => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_raw_open_tcp(&{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}"
                ));
                result
            }
            Op::RawBind4 | Op::RawConnect4 => {
                let helper = if matches!(op, Op::RawBind4) {
                    "zeo_net_raw_bind4"
                } else {
                    "zeo_net_raw_connect4"
                };
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if ({helper}({}, {}, {}, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1], values[2]
                ));
                result
            }
            Op::RawListen | Op::RawShutdown => {
                let helper = if matches!(op, Op::RawListen) {
                    "zeo_net_raw_listen"
                } else {
                    "zeo_net_raw_shutdown"
                };
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if ({helper}({}, {}, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; {result}.payload.zeo_empty = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::RawAccept => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_raw_accept({}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0]
                ));
                result
            }
            Op::RawRecv | Op::RawSend => {
                let helper = if matches!(op, Op::RawRecv) {
                    "zeo_net_raw_recv"
                } else {
                    "zeo_net_raw_send"
                };
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if ({helper}({}, {}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1], values[2]
                ));
                result
            }
            Op::RawAddr4 => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_net_raw_addr4({}, {}, &{result}.payload.v0.f0.f0, &{result}.payload.v0.f0.f1, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1]
                ));
                result
            }
            Op::RawClose => {
                self.line(&format!("zeo_net_raw_close({});", values[0]));
                String::new()
            }
            Op::PollIn => "ZEO_POLLIN".into(),
            Op::PollOut => "ZEO_POLLOUT".into(),
            Op::PollErr => "ZEO_POLLERR".into(),
            Op::PollHup => "ZEO_POLLHUP".into(),
            Op::PollFd => {
                let result = self.temporary(ty, "{0}");
                self.line(&format!(
                    "if (zeo_poll_fd({}, {}, {}, &{result}.payload.v0.f0, &{result}.payload.v1.f0.tag)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; }}",
                    values[0], values[1], values[2]
                ));
                result
            }
        }
    }
}

wit_bindgen::generate!({ path: "wit" });

use std::{cell::RefCell, collections::BTreeMap};
use wasip2::{
    clocks::monotonic_clock::subscribe_duration,
    io::{
        poll::{Pollable, poll},
        streams::{InputStream, OutputStream, StreamError},
    },
    sockets::{
        instance_network::instance_network,
        network::{ErrorCode, IpAddressFamily, IpSocketAddress, Ipv4SocketAddress},
        tcp::TcpSocket,
        tcp_create_socket::create_tcp_socket,
    },
};
struct Endpoint {
    // WASI streams are child resources and must drop before the socket.
    streams: Option<(InputStream, OutputStream)>,
    socket: TcpSocket,
}
thread_local! {static HANDLES:RefCell<BTreeMap<i32,Endpoint>>=Default::default();}
fn add(handle: Endpoint) -> i32 {
    HANDLES.with_borrow_mut(|m| {
        for k in 1..=256 {
            if let std::collections::btree_map::Entry::Vacant(e) = m.entry(k) {
                e.insert(handle);
                return k;
            }
        }
        -1
    })
}
fn with<R>(key: i32, fail: R, f: impl FnOnce(&Endpoint) -> R) -> R {
    HANDLES.with_borrow(|m| m.get(&key).map(f).unwrap_or(fail))
}
fn wait_op(socket: &TcpSocket, op: impl Fn() -> Result<(), ErrorCode>) -> i32 {
    let ready = socket.subscribe();
    loop {
        match op() {
            Ok(()) => return 0,
            Err(ErrorCode::WouldBlock) => ready.block(),
            _ => return -1,
        }
    }
}
struct Bridge;
impl Guest for Bridge {
    fn net_open() -> i32 {
        create_tcp_socket(IpAddressFamily::Ipv4)
            .map(|socket| {
                add(Endpoint {
                    socket,
                    streams: None,
                })
            })
            .unwrap_or(-1)
    }
    fn net_bind(h: i32, p: u16) -> i32 {
        with(h, -1, |e| {
            let addr = IpSocketAddress::Ipv4(Ipv4SocketAddress {
                address: (127, 0, 0, 1),
                port: p,
            });
            if e.socket.start_bind(&instance_network(), addr).is_err() {
                return -1;
            }
            wait_op(&e.socket, || e.socket.finish_bind())
        })
    }
    fn net_listen(h: i32, backlog: u32) -> i32 {
        with(h, -1, |e| {
            if e.socket
                .set_listen_backlog_size(backlog.clamp(1, 128).into())
                .is_err()
                || e.socket.start_listen().is_err()
            {
                return -1;
            }
            wait_op(&e.socket, || e.socket.finish_listen())
        })
    }
    fn net_accept(h: i32) -> i32 {
        let result = with(h, Err(ErrorCode::InvalidArgument), |e| e.socket.accept());
        match result {
            Ok((socket, i, o)) => add(Endpoint {
                socket,
                streams: Some((i, o)),
            }),
            Err(ErrorCode::WouldBlock) => -2,
            _ => -1,
        }
    }
    fn net_poll(h: i32, wr: bool, timeout: u32) -> i32 {
        with(h, -1, |e| {
            let p: Pollable = match &e.streams {
                None => e.socket.subscribe(),
                Some((i, o)) => {
                    if wr {
                        o.subscribe()
                    } else {
                        i.subscribe()
                    }
                }
            };
            if timeout == 0 {
                return i32::from(p.ready());
            }
            let alarm = subscribe_duration(u64::from(timeout.min(25)) * 1_000_000);
            i32::from(poll(&[&p, &alarm]).contains(&0))
        })
    }
    fn net_recv(h: i32, len: u32) -> Result<Vec<u8>, i32> {
        with(h, Err(-1), |e| {
            let Some((i, _)) = &e.streams else {
                return Err(-1);
            };
            match i.read(len.min(65536).into()) {
                Ok(v) if v.is_empty() && len > 0 => Err(-2),
                Ok(v) => Ok(v),
                Err(StreamError::Closed) => Ok(vec![]),
                _ => Err(-1),
            }
        })
    }
    fn net_send(h: i32, data: Vec<u8>) -> i32 {
        with(h, -1, |e| {
            let Some((_, o)) = &e.streams else { return -1 };
            let Ok(avail) = o.check_write() else {
                return -1;
            };
            let n = data.len().min(avail as usize);
            if n == 0 && !data.is_empty() {
                return -2;
            }
            if o.write(&data[..n]).is_err() || o.flush().is_err() {
                return -1;
            }
            n as i32
        })
    }
    fn net_close(h: i32) {
        HANDLES.with_borrow_mut(|m| {
            m.remove(&h);
        });
    }
    fn net_wait(entries: Vec<u8>, timeout: u32) -> i32 {
        if entries.len() > 65536 || entries.len() % 8 != 0 {
            return -1;
        }
        let subscriptions = HANDLES.with_borrow(|m| {
            let mut pollables = Vec::with_capacity(entries.len() / 8 + 1);
            for chunk in entries.chunks_exact(8) {
                let h = i32::from_le_bytes(chunk[0..4].try_into().unwrap());
                let ev = chunk[4];
                let e = m.get(&h)?;
                match &e.streams {
                    None => {
                        if (ev & 1) != 0 {
                            pollables.push(e.socket.subscribe());
                        }
                    }
                    Some((i, o)) => {
                        if (ev & 1) != 0 {
                            pollables.push(i.subscribe());
                        }
                        if (ev & 2) != 0 {
                            pollables.push(o.subscribe());
                        }
                    }
                }
            }
            Some(pollables)
        });
        let Some(mut pollables) = subscriptions else {
            // A stale handle wakes the reactor so it can refresh its wait set.
            return 1;
        };
        let socket_count = pollables.len();
        if timeout == 0 {
            return i32::from(pollables.iter().any(|p| p.ready()));
        }
        pollables.push(subscribe_duration(u64::from(timeout) * 1_000_000));
        let refs: Vec<&Pollable> = pollables.iter().collect();
        i32::from(
            poll(&refs)
                .into_iter()
                .any(|idx| (idx as usize) < socket_count),
        )
    }
}

export!(Bridge);

fn main() {
    use std::io::{Read, Write};
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    let mut header = [0_u8; 16];
    while input.read_exact(&mut header).is_ok() {
        let word = |i: usize| i32::from_le_bytes(header[i..i + 4].try_into().unwrap());
        let (op, h, a, b) = (word(0), word(4), word(8), word(12));
        let mut data = vec![];
        let rc = match op {
            0 => Bridge::net_open(),
            1 => Bridge::net_bind(h, a as u16),
            2 => Bridge::net_listen(h, a as u32),
            3 => Bridge::net_accept(h),
            4 => Bridge::net_poll(h, a != 0, b as u32),
            5 => match Bridge::net_recv(h, a as u32) {
                Ok(v) => {
                    data = v;
                    data.len() as i32
                }
                Err(e) => e,
            },
            6 => {
                assert!((0..=65536).contains(&a));
                let mut v = vec![0; a as usize];
                input.read_exact(&mut v).unwrap();
                Bridge::net_send(h, v)
            }
            7 => {
                Bridge::net_close(h);
                0
            }
            8 => {
                assert!((0..=65536).contains(&a) && a % 8 == 0);
                let mut v = vec![0; a as usize];
                input.read_exact(&mut v).unwrap();
                Bridge::net_wait(v, b as u32)
            }
            _ => return,
        };
        out.write_all(&rc.to_le_bytes()).unwrap();
        out.write_all(&data).unwrap();
        out.flush().unwrap();
    }
}

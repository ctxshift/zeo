use crate::common;
use common::Workspace;

#[test]
fn loopback_tcp_roundtrip_and_poll_fd() {
    Workspace::new("zeo-net").run_program(
        r#"
        fn main() -> i32 {
            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(listener) => {
                    defer intrinsic.net.close_listener(move listener);

                    const port = intrinsic.net.listener_port(&listener);
                    if port == 0 {
                        return 2;
                    }
                    const lfd = intrinsic.net.listener_fd(&listener);
                    if lfd == 0 {
                        return 3;
                    }

                    // Before any client connects, polling with timeout 0 should report 0 events.
                    match intrinsic.poll.poll_fd(lfd, intrinsic.poll.POLLIN, 0) {
                        Result.Ok(idle_poll) => {
                            if idle_poll != 0 {
                                return 5;
                            }
                        }
                        Result.Err(_) => { return 4; }
                    }

                    match intrinsic.net.connect("127.0.0.1", port) {
                        Result.Ok(client) => {
                            var client_mut = move client;
                            defer intrinsic.net.close_stream(move client_mut);

                            match intrinsic.poll.poll_fd(lfd, intrinsic.poll.POLLIN, 1000) {
                                Result.Ok(l_ready) => {
                                    if (l_ready & intrinsic.poll.POLLIN) == 0 {
                                        return 8;
                                    }
                                }
                                Result.Err(_) => { return 7; }
                            }

                            match intrinsic.net.accept(&listener) {
                                Result.Ok(server) => {
                                    var server_mut = move server;
                                    defer intrinsic.net.close_stream(move server_mut);

                                    const cfd = intrinsic.net.stream_fd(&client_mut);
                                    const sfd = intrinsic.net.stream_fd(&server_mut);
                                    if cfd == 0 || sfd == 0 {
                                        return 10;
                                    }

                                    match intrinsic.poll.poll_fd(cfd, intrinsic.poll.POLLOUT, 1000) {
                                        Result.Ok(out_ready) => {
                                            if (out_ready & intrinsic.poll.POLLOUT) == 0 {
                                                return 12;
                                            }
                                        }
                                        Result.Err(_) => { return 11; }
                                    }

                                    const msg = intrinsic.text.bytes("ping");
                                    match intrinsic.net.write(&mut client_mut, msg) {
                                        Result.Ok(written) => {
                                            if written != 4 {
                                                return 14;
                                            }
                                        }
                                        Result.Err(_) => { return 13; }
                                    }

                                    match intrinsic.poll.poll_fd(sfd, intrinsic.poll.POLLIN, 1000) {
                                        Result.Ok(in_ready) => {
                                            if (in_ready & intrinsic.poll.POLLIN) == 0 {
                                                return 16;
                                            }
                                        }
                                        Result.Err(_) => { return 15; }
                                    }

                                    var storage: [u8; 16] = [0; 16];
                                    var alloc = intrinsic.mem.fixed(&mut storage);
                                    defer intrinsic.mem.end(move alloc);
                                    var rx = intrinsic.mem.allocate_or_panic(&mut alloc, 16, 0);
                                    defer intrinsic.mem.release(move rx);

                                    match intrinsic.net.read(&mut server_mut, intrinsic.mem.slice_mut(&mut rx)) {
                                        Result.Ok(read_n) => {
                                            if read_n != 4 {
                                                return 18;
                                            }
                                        }
                                        Result.Err(_) => { return 17; }
                                    }
                                    const rx_slice = intrinsic.mem.subslice(intrinsic.mem.slice(&rx), 0, 4);
                                    if rx_slice[0] != 112 || rx_slice[1] != 105 || rx_slice[2] != 110 || rx_slice[3] != 103 {
                                        return 19;
                                    }

                                    // Echo back and verify client receives it.
                                    match intrinsic.net.write(&mut server_mut, rx_slice) {
                                        Result.Ok(echoed) => {
                                            if echoed != 4 {
                                                return 21;
                                            }
                                        }
                                        Result.Err(_) => { return 20; }
                                    }

                                    var storage2: [u8; 16] = [0; 16];
                                    var alloc2 = intrinsic.mem.fixed(&mut storage2);
                                    defer intrinsic.mem.end(move alloc2);
                                    var rx2 = intrinsic.mem.allocate_or_panic(&mut alloc2, 16, 0);
                                    defer intrinsic.mem.release(move rx2);
                                    match intrinsic.net.read(&mut client_mut, intrinsic.mem.slice_mut(&mut rx2)) {
                                        Result.Ok(read2) => {
                                            if read2 != 4 {
                                                return 23;
                                            }
                                        }
                                        Result.Err(_) => { return 22; }
                                    }
                                    const rx2_slice = intrinsic.mem.subslice(intrinsic.mem.slice(&rx2), 0, 4);
                                    if rx2_slice[0] != 112 || rx2_slice[3] != 103 {
                                        return 24;
                                    }

                                    // Ensure POLLERR and POLLHUP constants are valid i32 values.
                                    const extra_flags: i32 = intrinsic.poll.POLLERR | intrinsic.poll.POLLHUP;
                                    if extra_flags == 0 {
                                        return 25;
                                    }
                                    return 42;
                                }
                                Result.Err(_) => { return 9; }
                            }
                        }
                        Result.Err(_) => { return 6; }
                    }
                }
                Result.Err(_) => { return 1; }
            }
        }
    "#,
    );
}

#[test]
fn nonblocking_would_block_and_error_variants() {
    Workspace::new("zeo-net").run_program(
        r#"
        fn main() -> i32 {
            // InvalidAddress on empty host
            match intrinsic.net.connect("", 80) {
                Result.Ok(s) => {
                    intrinsic.net.close_stream(move s);
                    return 1;
                }
                Result.Err(err) => {
                    match err {
                        NetError.InvalidAddress => {}
                        _ => { return 2; }
                    }
                }
            }

            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(listener) => {
                    defer intrinsic.net.close_listener(move listener);

                    match intrinsic.net.set_nonblocking(&listener, true) {
                        Result.Ok => {}
                        Result.Err(_) => { return 4; }
                    }

                    // Nonblocking accept with no pending connection -> WouldBlock
                    match intrinsic.net.accept(&listener) {
                        Result.Ok(s) => {
                            intrinsic.net.close_stream(move s);
                            return 5;
                        }
                        Result.Err(err) => {
                            match err {
                                NetError.WouldBlock => {}
                                _ => { return 6; }
                            }
                        }
                    }

                    const port = intrinsic.net.listener_port(&listener);
                    match intrinsic.net.connect("127.0.0.1", port) {
                        Result.Ok(client) => {
                            var client_mut = move client;
                            defer intrinsic.net.close_stream(move client_mut);

                            match intrinsic.net.set_nonblocking(&client_mut, true) {
                                Result.Ok => {}
                                Result.Err(_) => { return 8; }
                            }

                            var storage: [u8; 8] = [0; 8];
                            var alloc = intrinsic.mem.fixed(&mut storage);
                            defer intrinsic.mem.end(move alloc);
                            var rx = intrinsic.mem.allocate_or_panic(&mut alloc, 8, 0);
                            defer intrinsic.mem.release(move rx);

                            // Nonblocking read with no data -> WouldBlock
                            match intrinsic.net.read(&mut client_mut, intrinsic.mem.slice_mut(&mut rx)) {
                                Result.Ok(_) => { return 9; }
                                Result.Err(err) => {
                                    match err {
                                        NetError.WouldBlock => {}
                                        _ => { return 10; }
                                    }
                                }
                            }

                            match intrinsic.poll.poll_fd(
                                intrinsic.net.listener_fd(&listener),
                                intrinsic.poll.POLLIN,
                                1000,
                            ) {
                                Result.Ok(_) => {}
                                Result.Err(_) => { return 12; }
                            }

                            match intrinsic.net.accept(&listener) {
                                Result.Ok(server) => {
                                    intrinsic.net.close_stream(move server);
                                }
                                Result.Err(_) => { return 11; }
                            }

                            return 42;
                        }
                        Result.Err(_) => { return 7; }
                    }
                }
                Result.Err(_) => { return 3; }
            }
        }
    "#,
    );
}

#[test]
fn net_resources_are_send_not_sync_noncopy_and_require_close() {
    Workspace::new("zeo-net").run_program(
        r#"
        fn main() -> i32 {
            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(listener) => {
                    defer intrinsic.net.close_listener(move listener);
                    intrinsic.thread.require_send(&listener);

                    const port = intrinsic.net.listener_port(&listener);
                    match intrinsic.net.connect("127.0.0.1", port) {
                        Result.Ok(client) => {
                            defer intrinsic.net.close_stream(move client);
                            intrinsic.thread.require_send(&client);

                            match intrinsic.net.accept(&listener) {
                                Result.Ok(server) => {
                                    intrinsic.net.close_stream(move server);
                                    return 42;
                                }
                                Result.Err(_) => { return 3; }
                            }
                        }
                        Result.Err(_) => { return 2; }
                    }
                }
                Result.Err(_) => { return 1; }
            }
        }
    "#,
    );

    for bad_source in [
        // Unclosed TcpListener
        r#"fn main() -> i32 {
            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(l) => { return 0; }
                Result.Err(_) => { return 1; }
            }
        }"#,
        // Copying TcpListener
        r#"fn main() -> i32 {
            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(l) => {
                    const copy = l;
                    intrinsic.net.close_listener(move copy);
                    return 0;
                }
                Result.Err(_) => { return 1; }
            }
        }"#,
        // TcpListener is !Sync
        r#"fn main() -> i32 {
            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(l) => {
                    defer intrinsic.net.close_listener(move l);
                    intrinsic.thread.require_sync(&l);
                    return 0;
                }
                Result.Err(_) => { return 1; }
            }
        }"#,
        // TcpStream is !Sync
        r#"fn main() -> i32 {
            match intrinsic.net.connect("127.0.0.1", 1) {
                Result.Ok(s) => {
                    defer intrinsic.net.close_stream(move s);
                    intrinsic.thread.require_sync(&s);
                    return 0;
                }
                Result.Err(_) => { return 1; }
            }
        }"#,
    ] {
        let output = Workspace::new("zeo-net").program_command(bad_source, false);
        assert!(
            !output.status.success(),
            "unexpectedly accepted invalid net resource program: {bad_source}"
        );
    }
}

#[test]
fn wasm_target_rejects_net_and_poll() {
    for source in [
        r#"fn main() -> i32 {
            match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(l) => { intrinsic.net.close_listener(move l); return 0; }
                Result.Err(_) => { return 1; }
            }
        }"#,
        r"fn main() -> i32 {
            const _ = intrinsic.poll.poll_fd(0, intrinsic.poll.POLLIN, 0);
            return 0;
        }",
        r"fn takes_err(e: NetError) -> i32 { return 0; }
        fn main() -> i32 { return 0; }",
    ] {
        let work = Workspace::new("zeo-net-wasm");
        let input = work.source(source);
        let output = work.zeo(&[
            "check",
            "--platform",
            "wasm32-freestanding",
            input.to_str().unwrap(),
        ]);
        assert!(
            !output.status.success(),
            "wasm32-freestanding unexpectedly accepted: {source}"
        );
    }
}

#[test]
fn tcp_nonblocking_connect_options_shutdown_and_addr4() {
    let source = r#"
        fn main() -> i32 {
            var listener = match intrinsic.net.bind("127.0.0.1", 0) {
                Result.Ok(l) => move l,
                Result.Err(_) => return 1,
            };
            defer intrinsic.net.close_listener(move listener);

            const lport = intrinsic.net.listener_port(&listener);
            if lport == 0 { return 2; }

            match intrinsic.net.listener_addr4(&listener) {
                Result.Ok(addr) => {
                    if addr.0 != 2130706433 { return 3; }
                    if addr.1 != lport { return 4; }
                }
                Result.Err(_) => return 5,
            }

            var client = match intrinsic.net.connect_nonblocking("127.0.0.1", lport) {
                Result.Ok(c) => move c,
                Result.Err(_) => return 6,
            };
            defer intrinsic.net.close_stream(move client);

            const cfd = intrinsic.net.stream_fd(&client);
            match intrinsic.poll.poll_fd(cfd, intrinsic.poll.POLLOUT, 2000) {
                Result.Ok(rev) => {
                    if (rev & intrinsic.poll.POLLOUT) == 0 { return 7; }
                }
                Result.Err(_) => return 8,
            }
            match intrinsic.net.stream_error(&client) {
                Result.Ok(so_err) => {
                    if so_err != 0 { return 9; }
                }
                Result.Err(_) => return 10,
            }

            var server = match intrinsic.net.accept(&listener) {
                Result.Ok(s) => move s,
                Result.Err(_) => return 11,
            };
            defer intrinsic.net.close_stream(move server);

            match intrinsic.net.stream_set_nodelay(&client, true) {
                Result.Ok => {}
                Result.Err(_) => return 12,
            }
            match intrinsic.net.stream_set_keepalive(&client, true) {
                Result.Ok => {}
                Result.Err(_) => return 13,
            }
            match intrinsic.net.stream_set_send_buffer(&client, 65536) {
                Result.Ok => {}
                Result.Err(_) => return 14,
            }
            match intrinsic.net.stream_set_recv_buffer(&client, 65536) {
                Result.Ok => {}
                Result.Err(_) => return 15,
            }

            const cl = match intrinsic.net.stream_local_addr4(&client) {
                Result.Ok(a) => a,
                Result.Err(_) => return 16,
            };
            const cp = match intrinsic.net.stream_peer_addr4(&client) {
                Result.Ok(a) => a,
                Result.Err(_) => return 17,
            };
            const sl = match intrinsic.net.stream_local_addr4(&server) {
                Result.Ok(a) => a,
                Result.Err(_) => return 18,
            };
            const sp = match intrinsic.net.stream_peer_addr4(&server) {
                Result.Ok(a) => a,
                Result.Err(_) => return 19,
            };
            if cl.0 != 2130706433 || cp.0 != 2130706433 || sl.0 != 2130706433 || sp.0 != 2130706433 {
                return 20;
            }
            if cp.1 != lport || sl.1 != lport { return 21; }
            if cl.1 == 0 || cl.1 != sp.1 { return 22; }

            match intrinsic.net.stream_shutdown(&client, 99) {
                Result.Ok => return 23,
                Result.Err(err) => match err {
                    NetError.InvalidAddress => {}
                    _ => return 24,
                },
            }

            match intrinsic.net.stream_shutdown(&client, 1) {
                Result.Ok => {}
                Result.Err(_) => return 25,
            }

            var buf_storage: [u8; 32] = [0; 32];
            var alloc = intrinsic.mem.fixed(&mut buf_storage);
            defer intrinsic.mem.end(move alloc);
            var rx = intrinsic.mem.allocate_or_panic(&mut alloc, 16, 0);
            defer intrinsic.mem.release(move rx);
            match intrinsic.net.read(&mut server, intrinsic.mem.slice_mut(&mut rx)) {
                Result.Ok(n) => {
                    if n != 0 { return 26; }
                }
                Result.Err(_) => return 27,
            }

            return 42;
        }
        "#;
    Workspace::new("zeo-net-ext").run_program(source);
    Workspace::new("zeo-net-addr4").run_program(&source.replace(
        r#"connect_nonblocking("127.0.0.1","#,
        "connect_addr4_nonblocking(2130706433,",
    ));
}

#[test]
fn raw_socket_ops_roundtrip_and_safety_rejections() {
    Workspace::new("zeo-net-raw").run_program(
        r#"
        fn close_raw(fd: usize) -> void {
            unsafe { intrinsic.net.raw_close(fd); }
        }

        fn main() -> i32 {
            var lfd: usize = 0;
            unsafe {
                lfd = match intrinsic.net.raw_open_tcp() {
                    Result.Ok(fd) => fd,
                    Result.Err(_) => return 1,
                };
            }
            defer close_raw(lfd);

            var laddr: (u32, u16) = (0, 0);
            unsafe {
                match intrinsic.net.raw_bind4(lfd, 2130706433, 0) {
                    Result.Ok => {}
                    Result.Err(_) => return 2,
                }
                match intrinsic.net.raw_listen(lfd, 16) {
                    Result.Ok => {}
                    Result.Err(_) => return 3,
                }
                laddr = match intrinsic.net.raw_addr4(lfd, false) {
                    Result.Ok(a) => a,
                    Result.Err(_) => return 4,
                };
            }
            if laddr.0 != 2130706433 || laddr.1 == 0 {
                return 5;
            }

            // Non-blocking accept on idle listener must fail with WouldBlock.
            unsafe {
                match intrinsic.net.raw_accept(lfd) {
                    Result.Ok(extra) => {
                        intrinsic.net.raw_close(extra);
                        return 6;
                    }
                    Result.Err(err) => match err {
                        NetError.WouldBlock => {}
                        _ => return 7,
                    },
                }
            }

            var cfd: usize = 0;
            unsafe {
                cfd = match intrinsic.net.raw_open_tcp() {
                    Result.Ok(fd) => fd,
                    Result.Err(_) => return 8,
                };
            }
            defer close_raw(cfd);

            var connect_blocked = false;
            unsafe {
                match intrinsic.net.raw_connect4(cfd, 2130706433, laddr.1) {
                    Result.Ok => {}
                    Result.Err(err) => match err {
                        NetError.WouldBlock => { connect_blocked = true; }
                        _ => return 11,
                    },
                }
            }
            if connect_blocked {
                match intrinsic.poll.poll_fd(cfd, intrinsic.poll.POLLOUT, 1000) {
                    Result.Ok(rev) => {
                        if (rev & intrinsic.poll.POLLOUT) == 0 {
                            return 9;
                        }
                    }
                    Result.Err(_) => return 10,
                }
            }

            match intrinsic.poll.poll_fd(lfd, intrinsic.poll.POLLIN, 1000) {
                Result.Ok(rev) => {
                    if (rev & intrinsic.poll.POLLIN) == 0 {
                        return 12;
                    }
                }
                Result.Err(_) => return 13,
            }

            var sfd: usize = 0;
            unsafe {
                sfd = match intrinsic.net.raw_accept(lfd) {
                    Result.Ok(fd) => fd,
                    Result.Err(_) => return 14,
                };
            }
            defer close_raw(sfd);

            var c_local: (u32, u16) = (0, 0);
            var s_peer: (u32, u16) = (0, 0);
            unsafe {
                c_local = match intrinsic.net.raw_addr4(cfd, false) {
                    Result.Ok(a) => a,
                    Result.Err(_) => return 15,
                };
                s_peer = match intrinsic.net.raw_addr4(sfd, true) {
                    Result.Ok(a) => a,
                    Result.Err(_) => return 16,
                };
            }
            if c_local.0 != 2130706433 || s_peer.0 != 2130706433 || c_local.1 != s_peer.1 {
                return 17;
            }

            const payload = intrinsic.text.bytes("raw_ok");
            const plen = intrinsic.mem.len(payload);
            var sent: usize = 0;
            unsafe {
                sent = match intrinsic.net.raw_send(cfd, intrinsic.mem.slice_as_raw_ptr(u8, payload), plen) {
                    Result.Ok(n) => n,
                    Result.Err(_) => return 18,
                };
            }
            if sent != plen {
                return 19;
            }

            match intrinsic.poll.poll_fd(sfd, intrinsic.poll.POLLIN, 1000) {
                Result.Ok(rev) => {
                    if (rev & intrinsic.poll.POLLIN) == 0 {
                        return 20;
                    }
                }
                Result.Err(_) => return 21,
            }

            var storage: [u8; 32] = [0; 32];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var rx = intrinsic.mem.allocate_or_panic(&mut alloc, 16, 0);
            defer intrinsic.mem.release(move rx);
            var got: usize = 0;
            unsafe {
                const rx_ptr = intrinsic.mem.raw_ptr_from_raw(u8, intrinsic.mem.raw(&mut rx));
                got = match intrinsic.net.raw_recv(sfd, rx_ptr, 16) {
                    Result.Ok(n) => n,
                    Result.Err(_) => return 22,
                };
            }
            if got != plen {
                return 23;
            }
            const rs = intrinsic.mem.subslice(intrinsic.mem.slice(&rx), 0, plen);
            for i in 0..plen {
                if rs[i] != payload[i] {
                    return 24;
                }
            }

            unsafe {
                match intrinsic.net.raw_shutdown(cfd, 1) {
                    Result.Ok => {}
                    Result.Err(_) => return 25,
                }
            }
            match intrinsic.poll.poll_fd(sfd, intrinsic.poll.POLLIN, 1000) {
                Result.Ok(_) => {}
                Result.Err(_) => return 26,
            }
            unsafe {
                const rx_ptr = intrinsic.mem.raw_ptr_from_raw(u8, intrinsic.mem.raw(&mut rx));
                match intrinsic.net.raw_recv(sfd, rx_ptr, 16) {
                    Result.Ok(n) => {
                        if n != 0 {
                            return 27;
                        }
                    }
                    Result.Err(_) => return 28,
                }
            }
            return 42;
        }
        "#,
    );

    for (source, expected) in [
        (
            "fn main() -> i32 { _ = intrinsic.net.raw_open_tcp(); return 0; }",
            "requires an unsafe block",
        ),
        (
            "fn main() -> i32 { unsafe { const p = intrinsic.mem.raw_ptr_null(u32); _ = intrinsic.net.raw_recv(0, p, 4); } return 0; }",
            "RawPtr<u8>",
        ),
        (
            "fn main() -> i32 { unsafe { const p = intrinsic.mem.raw_ptr_null(u32); _ = intrinsic.net.raw_send(0, p, 4); } return 0; }",
            "RawPtr<u8>",
        ),
    ] {
        let work = Workspace::new("zeo-net-raw-reject");
        let input = work.source(source);
        let output = work.zeo(&["check", input.to_str().unwrap()]);
        assert!(!output.status.success(), "unexpectedly accepted: {source}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.contains(expected), "expected '{expected}', got: {err}");
    }

    let wasm_work = Workspace::new("zeo-net-raw-wasm");
    let wasm_src = wasm_work.source(
        "export C fn check_wasm() -> i32 { unsafe { _ = intrinsic.net.raw_open_tcp(); } return 0; }",
    );
    let wasm_c = wasm_work.0.join("out.c");
    let wasm_out = wasm_work.zeo(&[
        "emit-c",
        wasm_src.to_str().unwrap(),
        "-o",
        wasm_c.to_str().unwrap(),
        "--platform",
        "wasm32-freestanding",
        "--kind",
        "shared-library",
    ]);
    assert!(!wasm_out.status.success());
    assert!(
        String::from_utf8_lossy(&wasm_out.stderr).contains("WebAssembly"),
        "{}",
        String::from_utf8_lossy(&wasm_out.stderr)
    );
}

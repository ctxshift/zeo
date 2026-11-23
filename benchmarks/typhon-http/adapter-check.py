# /// script
# dependencies = ["wasmtime==47.0.1"]
# ///
import socket
import struct
import time
import wasmtime
from net_host import NetHost
from wasi_net_host import PipeWasiNetHost, WasiNetHost


def check_guest_wait(host_class):
    """Exercise net_wait's guest pointer, size and cancellation contract."""
    store = wasmtime.Store()
    module = wasmtime.Module(
        store.engine,
        """
        (module
          (import "env" "net_wait" (func $wait (param i32 i32 i32) (result i32)))
          (memory (export "memory") 1)
          (func (export "wait") (param i32 i32 i32) (result i32)
            local.get 0 local.get 1 local.get 2 call $wait))
    """,
    )
    host = host_class(0)
    try:
        callback = wasmtime.Func(
            store, module.imports[0].type, host.callback("net_wait"), access_caller=True
        )
        exports = wasmtime.Instance(store, module, [callback]).exports(store)
        wait = exports["wait"]
        assert wait(store, 0, 7, 0) == -1
        assert wait(store, 65532, 8, 0) == -1
        assert wait(store, 0, -8, 0) == -1
        assert wait(store, 65536, 0, 0) == 0
        exports["memory"].write(store, struct.pack("<iB3x", 9999, 1), 65528)
        assert wait(store, 65528, 8, 0) == 1
        host.should_stop = lambda: True
        assert wait(store, 0, 0, -1) == -3
    finally:
        host.close()


def check(host_class):
    with socket.socket() as unused:
        unused.bind(("127.0.0.1", 0))
        port = unused.getsockname()[1]
    net = host_class(port)
    try:
        op = lambda k, *args: net.callback("net_" + k)(None, *args)
        listener = op("open")
        assert (
            op("bind", listener, 0, 1 if port == 65535 else port + 1) == -1
            and op("bind", listener, 0, port) == 0
        )
        assert op("listen", listener, 16) == 0
        assert op("accept", listener) == -2
        with socket.create_connection(("127.0.0.1", port), timeout=2) as client:
            assert op("poll", listener, 0, 25) == 1
            conn = op("accept", listener)
            assert conn > 0
            assert net.call("recv", conn, 64) == -2
            # 0-handle short wait must return 0 after elapsed timeout
            t0 = time.monotonic()
            assert net.call("wait", b"", 30) == 0
            assert time.monotonic() - t0 >= 0.015
            # Multi-handle wait across listener + conn with no traffic returns 0 on timeout
            both = struct.pack("<iB3xiB3x", listener, 1, conn, 1)
            assert net.call("wait", both, 15) == 0
            client.sendall(b"hello")
            assert net.call("wait", both, 250) == 1
            assert op("poll", conn, 0, 25) == 1
            assert net.call("recv", conn, 64) == b"hello"
            assert op("poll", conn, 1, 25) == 1
            assert net.call("send", conn, b"world") == 5
            with client.makefile("rb") as stream:
                assert stream.read(5) == b"world"
        assert net.call("wait", struct.pack("<iB3x", conn, 1), 250) == 1
        assert op("poll", conn, 0, 25) == 1
        assert net.call("recv", conn, 64) == b""
        # Invalid/unknown handle wakes immediately so caller can reclaim state
        assert net.call("wait", struct.pack("<iB3x", 9999, 1), 500) == 1
        op("close", conn)
        op("close", listener)
        print(
            f"PASS {host_class.__name__}: denied alternate port; accept, send, receive, would-block, EOF, wait, and readiness"
        )
    finally:
        net.close()


if __name__ == "__main__":
    for host_class in (NetHost, WasiNetHost, PipeWasiNetHost):
        check_guest_wait(host_class)
    for host_class in (WasiNetHost, PipeWasiNetHost):
        check(host_class)

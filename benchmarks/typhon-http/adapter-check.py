# /// script
# dependencies = ["wasmtime==47.0.1"]
# ///
import socket
from wasi_net_host import PipeWasiNetHost, WasiNetHost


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
            client.sendall(b"hello")
            assert op("poll", conn, 0, 25) == 1
            assert net.call("recv", conn, 64) == b"hello"
            assert op("poll", conn, 1, 25) == 1
            assert net.call("send", conn, b"world") == 5
            with client.makefile("rb") as stream:
                assert stream.read(5) == b"world"
        assert op("poll", conn, 0, 25) == 1
        assert net.call("recv", conn, 64) == b""
        op("close", conn)
        op("close", listener)
        print(
            f"PASS {host_class.__name__}: denied alternate port; accept, send, receive, would-block, EOF and readiness"
        )
    finally:
        net.close()


if __name__ == "__main__":
    for host_class in (WasiNetHost, PipeWasiNetHost):
        check(host_class)

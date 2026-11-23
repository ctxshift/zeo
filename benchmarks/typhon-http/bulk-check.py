# /// script
# dependencies = ["wasmtime==47.0.1"]
# ///
"""Compare fixed-signature and dynamic Wasmtime bindings on the same component."""

from contextlib import closing
import socket
import struct
import time

from bulk_wasi_net_host import BulkWasiNetHost
from wasi_net_host import WasiNetHost


def check(host_type):
    payload = bytes(range(256)) * 8
    with closing(host_type(0)) as host:
        # Bind through the same single-port grant used by the benchmark.
        with socket.socket() as ephemeral:
            ephemeral.bind(("127.0.0.1", 0))
            host.port = ephemeral.getsockname()[1]
        listener = host.call("open")
        assert host.callback("net_bind")(None, listener, 0, host.port) == 0
        assert host.callback("net_listen")(None, listener, 4) == 0
        with socket.socket() as peer:
            peer.settimeout(5)
            peer.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
            peer.connect(("127.0.0.1", host.port))
            assert host.call("poll", listener, False, 25) == 1
            handle = host.call("accept", listener)
            assert handle > 0
            assert host.call("recv", -1, 64) == -1
            assert host.call("send", -1, payload) == -1
            assert host.call("send", handle, b"") == 0
            peer.sendall(payload)
            received = bytearray()
            deadline = time.monotonic() + 5
            while len(received) < len(payload):
                assert time.monotonic() < deadline
                chunk = host.call("recv", handle, len(payload) - len(received))
                if chunk != -2:
                    assert isinstance(chunk, bytes) and chunk
                    received.extend(chunk)
            assert received == payload
            sent = 0
            deadline = time.monotonic() + 5
            while sent < len(payload):
                assert time.monotonic() < deadline
                count = host.call("send", handle, payload[sent:])
                if count == -2:
                    host.call("poll", handle, True, 25)
                else:
                    assert 0 < count <= len(payload) - sent
                    sent += count
            with peer.makefile("rb") as response:
                assert response.read(len(payload)) == payload
            # The peer now stops reading. A bounded nonblocking writer must
            # eventually observe backpressure without losing its handle.
            for _ in range(8192):
                count = host.call("send", handle, payload)
                if count == -2:
                    break
                assert 0 < count <= len(payload)
            else:
                raise AssertionError("no backpressure after 16 MiB")
            peer.shutdown(socket.SHUT_WR)
            wait_entry = struct.pack("<iB3xiB3x", listener, 1, handle, 1)
            assert host.call("wait", wait_entry, 250) == 1
            assert host.call("wait", b"", 25) == 0
            assert host.call("wait", struct.pack("<iB3x", 9999, 1), 500) == 1
            assert host.call("poll", handle, False, 25) == 1
            assert host.call("recv", handle, 1) == b""
            host.call("close", handle)
        host.call("close", listener)
    print(
        f"PASS {host_type.__name__}: binary data, errors, empty data, wait, and backpressure"
    )


if __name__ == "__main__":
    check(BulkWasiNetHost)
    check(WasiNetHost)

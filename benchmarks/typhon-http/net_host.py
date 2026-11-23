"""Single-instance nonblocking TCP adapter for the core Wasm HTTP spike."""

import math
import select
import socket
import struct
import time


WAIT_SLICE_MS = 100


def wait_entries(caller, ptr, length):
    """Read wasm32 records containing an i32 handle and a one-byte interest mask."""
    length &= 0xFFFFFFFF
    ptr &= 0xFFFFFFFF
    if length % 8 or length > 65536:
        raise ValueError("invalid socket wait list size")
    if not length:
        return b""
    memory = caller["memory"]
    if ptr + length > memory.data_len(caller):
        raise ValueError("socket wait list exceeds guest memory")
    return bytes(memory.read(caller, ptr, ptr + length))


def interruptible_wait(poll_once, timeout_ms, should_stop):
    """Limit shutdown latency while observing the guest's original deadline."""
    deadline = None if timeout_ms < 0 else time.monotonic() + timeout_ms / 1000
    while True:
        if should_stop is not None and should_stop():
            return -3
        remaining = (
            WAIT_SLICE_MS
            if deadline is None
            else max(0, math.ceil((deadline - time.monotonic()) * 1000))
        )
        result = poll_once(min(WAIT_SLICE_MS, remaining))
        if result or (deadline is not None and time.monotonic() >= deadline):
            return result


class NetHost:
    def __init__(self, port, should_stop=None):
        self.port = port
        self.should_stop = should_stop
        self.sockets = {}
        self.bound = set()
        self.next_handle = 1

    def add(self, conn):
        if len(self.sockets) >= 256:
            conn.close()
            return -1
        conn.setblocking(False)
        handle = self.next_handle
        self.next_handle += 1
        self.sockets[handle] = conn
        return handle

    def close(self):
        for conn in self.sockets.values():
            conn.close()
        self.sockets.clear()
        self.bound.clear()

    def callback(self, name, store=None):
        operation = {
            "net_open": self.open,
            "net_bind": self.bind,
            "net_listen": self.listen,
            "net_accept": self.accept,
            "net_poll": self.poll,
            "net_wait": self.wait,
            "net_close": self.release,
            "net_recv": self.recv,
            "net_send": self.send,
        }[name]

        def invoke(caller, *args):
            try:
                return operation(caller, *args)
            except BlockingIOError:
                return -2
            except (OSError, KeyError, ValueError, OverflowError):
                return None if name == "net_close" else -1

        return invoke

    def open(self, caller):
        return self.add(socket.socket(socket.AF_INET, socket.SOCK_STREAM))

    def bind(self, caller, handle, ip, port):
        # The spike maps the guest wildcard to the single granted loopback endpoint.
        if ip not in (0, 0x7F000001) or port != self.port:
            return -1
        self.sockets[handle].bind(("127.0.0.1", port))
        self.bound.add(handle)
        return 0

    def listen(self, caller, handle, backlog):
        if handle not in self.bound:
            return -1
        self.sockets[handle].listen(min(128, max(1, backlog)))
        return 0

    def accept(self, caller, handle):
        conn, _ = self.sockets[handle].accept()
        return self.add(conn)

    def poll(self, caller, handle, write, timeout_ms):
        conn = self.sockets[handle]
        readers, writers, _ = select.select(
            [] if write else [conn],
            [conn] if write else [],
            [],
            max(0, min(25, timeout_ms)) / 1000,
        )
        return int(bool(readers or writers))

    def wait(self, caller, ptr, length, timeout_ms):
        entries = wait_entries(caller, ptr, length)
        readers = set()
        writers = set()
        for handle, events in struct.iter_unpack("<iB3x", entries):
            conn = self.sockets.get(handle)
            if conn is None:
                return 1
            if events & 1:
                readers.add(conn)
            if events & 2:
                writers.add(conn)

        def poll_once(ms):
            if not readers and not writers:
                if ms:
                    time.sleep(ms / 1000)
                return 0
            r, w, _ = select.select(readers, writers, [], ms / 1000)
            return int(bool(r or w))

        return interruptible_wait(poll_once, timeout_ms, self.should_stop)

    def release(self, caller, handle):
        self.bound.discard(handle)
        self.sockets.pop(handle).close()

    @staticmethod
    def buffer(caller, ptr, length):
        mem = caller["memory"]
        ptr &= 0xFFFFFFFF
        length &= 0xFFFFFFFF
        if ptr + length > mem.data_len(caller):
            raise ValueError("invalid guest buffer")
        return mem, ptr, min(65536, length)

    def recv(self, caller, handle, ptr, length):
        mem, ptr, length = self.buffer(caller, ptr, length)
        data = self.sockets[handle].recv(length)
        if data:
            mem.write(caller, data, ptr)
        return len(data)

    def send(self, caller, handle, ptr, length):
        mem, ptr, length = self.buffer(caller, ptr, length)
        return self.sockets[handle].send(mem.read(caller, ptr, ptr + length))

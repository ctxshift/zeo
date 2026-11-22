"""Single-instance nonblocking TCP adapter for the core Wasm HTTP spike."""

import select
import socket


class NetHost:
    def __init__(self, port):
        self.port = port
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

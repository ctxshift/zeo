import pathlib
import subprocess
import struct


class WasiNetHost:
    def __init__(self, port):
        self.port = port
        self.bound = set()
        path = (
            pathlib.Path(__file__).resolve().parents[2]
            / "build/typhon-wasi-adapter/wasm32-wasip2/release/bridge.wasm"
        )
        self.proc = subprocess.Popen(
            ["wasmtime", "run", "-S", "inherit-network", path],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )

    def call(self, name, *args):
        op = [
            "open",
            "bind",
            "listen",
            "accept",
            "poll",
            "recv",
            "send",
            "close",
        ].index(name)
        h, a, b = (*args, 0, 0, 0)[:3]
        payload = b""
        if name == "send":
            payload = a
            a = len(payload)
        self.proc.stdin.write(struct.pack("<iiii", op, h, a, b) + payload)
        self.proc.stdin.flush()
        header = self.proc.stdout.read(4)
        if len(header) != 4:
            raise RuntimeError("socket bridge exited before returning a result")
        (rc,) = struct.unpack("<i", header)
        if name == "recv" and rc >= 0:
            if rc > a:
                raise RuntimeError("socket bridge exceeded the supplied buffer")
            data = self.proc.stdout.read(rc)
            if len(data) != rc:
                raise RuntimeError("socket bridge returned an incomplete payload")
            return data
        if name == "close":
            return None
        return rc

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        finally:
            if self.proc.poll() is None:
                self.proc.kill()
                self.proc.wait()
            self.proc.stdout.close()

    def callback(self, name, store=None):
        op = name.removeprefix("net_")

        def invoke(caller, *args):
            if op == "bind":
                h, ip, p = args
                if ip not in (0, 0x7F000001) or p != self.port:
                    return -1
                rc = self.call(op, h, p)
                if rc == 0:
                    self.bound.add(h)
                return rc
            if op == "listen":
                h, b = args
                if h not in self.bound:
                    return -1
                return self.call(op, h, min(128, max(1, b)))
            if op == "close":
                self.bound.discard(args[0])
                return self.call(op, *args)
            if op == "poll":
                h, wr, ms = args
                return self.call(op, h, bool(wr), min(25, max(0, ms)))
            if op in ("recv", "send"):
                h, p, n = args
                p &= 0xFFFFFFFF
                n &= 0xFFFFFFFF
                mem = caller["memory"]
                if p + n > mem.data_len(caller):
                    return -1
                n = min(n, 65536)
                if op == "send":
                    return self.call(op, h, bytes(mem.read(caller, p, p + n)))
                data = self.call(op, h, n)
                if isinstance(data, int):
                    return data
                if data:
                    mem.write(caller, data, p)
                return len(data)
            return self.call(op, *args)

        return invoke

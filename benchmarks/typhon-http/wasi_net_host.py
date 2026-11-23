import pathlib
import subprocess
import struct
from net_host import interruptible_wait, wait_entries


ADAPTER = (
    pathlib.Path(__file__).resolve().parents[2]
    / "build/typhon-wasi-adapter/wasm32-wasip2/release/bridge.wasm"
)


class SocketGrant:
    def __init__(self, port, should_stop=None):
        self.port = port
        self.should_stop = should_stop
        self.bound = set()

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
            if op == "wait":
                p, n, ms = args
                try:
                    entries = wait_entries(caller, p, n)
                except ValueError:
                    return -1
                return interruptible_wait(
                    lambda timeout: self.call("wait", entries, timeout),
                    ms,
                    self.should_stop,
                )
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


class PipeWasiNetHost(SocketGrant):
    def __init__(self, port, should_stop=None):
        super().__init__(port, should_stop=should_stop)
        self.proc = subprocess.Popen(
            ["wasmtime", "run", "-S", "inherit-network", ADAPTER],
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
            "wait",
        ].index(name)
        h, a, b = (*args, 0, 0, 0)[:3]
        payload = b""
        if name == "send":
            payload = a
            a = len(payload)
        elif name == "wait":
            payload = args[0]
            h = 0
            a = len(payload)
            b = args[1]
        self.proc.stdin.write(struct.pack("<iiiI", op, h, a, b & 0xFFFFFFFF) + payload)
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


class WasiNetHost(SocketGrant):
    def __init__(self, port, engine=None, should_stop=None):
        super().__init__(port, should_stop=should_stop)
        import wasmtime
        from wasmtime import component
        from wasmtime import _bindings as ffi

        if engine is None:
            engine = wasmtime.Engine()
        self.store = wasmtime.Store(engine)
        try:
            with wasmtime.WasiConfig() as config:
                # wasmtime-py 47 exposes this WASI C API only in its generated bindings.
                ffi.wasi_config_inherit_network(config.ptr())
                self.store.set_wasi(config)
            with (
                component.Component.from_file(engine, ADAPTER) as module,
                component.Linker(engine) as linker,
            ):
                linker.add_wasip2()
                instance = linker.instantiate(self.store, module)
                self.functions = {}
                for op in (
                    "open",
                    "bind",
                    "listen",
                    "accept",
                    "recv",
                    "send",
                    "poll",
                    "close",
                    "wait",
                ):
                    function = instance.get_func(self.store, "net-" + op)
                    if function is None:
                        raise ValueError(f"WASI adapter is missing net-{op}")
                    self.functions[op] = function
        except BaseException:
            self.store.close()
            raise

    def call(self, name, *args):
        function = self.functions[name]
        result = function(self.store, *args)
        function.post_return(self.store)
        return result

    def close(self):
        self.store.close()

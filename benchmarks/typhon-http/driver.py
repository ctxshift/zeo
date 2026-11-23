# /// script
# dependencies = ["wasmtime==47.0.1"]
# ///
from contextlib import closing
import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import tempfile
import sys
import time
from dataclasses import asdict

ROOT = Path(__file__).resolve().parents[2]
TYPHON_ROOT = Path(
    os.environ.get("TYPHON_ZEO_ROOT", ROOT.parent / "typhon-zeo")
).resolve()
sys.path.insert(0, str(TYPHON_ROOT / "scripts"))
import http_bench as bench
import common


def serve(module_path, directory, port, backend):
    if backend == "wasi":
        from bulk_wasi_net_host import BulkWasiNetHost as NetHost
    elif backend == "wasi-dynamic":
        from wasi_net_host import WasiNetHost as NetHost
    elif backend == "wasi-pipe":
        from wasi_net_host import PipeWasiNetHost as NetHost
    else:
        from net_host import NetHost
    import wasmtime as wt

    cfg = wt.Config()
    cfg.strategy = "cranelift"
    cfg.cranelift_opt_level = "speed"
    engine = wt.Engine(cfg)
    store = wt.Store(engine)
    module = wt.Module.from_file(engine, module_path)
    stop_file = directory / "stop"
    deadline = time.monotonic() + int(os.environ.get("TYPHON_WASM_TIMEOUT", "240"))
    should_stop = lambda: time.monotonic() >= deadline or stop_file.exists()
    with closing(
        NetHost(port, engine, should_stop=should_stop)
        if backend in ("wasi", "wasi-dynamic")
        else NetHost(port, should_stop=should_stop)
    ) as host:
        by_name = {}
        for base in (
            directory,
            common.ELIXIR_BEAM_DIR,
            common.HTTP_BENCH_EBIN,
            common.HTTP_BENCH_CONS,
        ):
            for p in base.glob("*.beam"):
                by_name.setdefault(p.stem, p)
        pending = None

        def lookup(ptr, size):
            nonlocal pending
            if size < 1 or size > 255 or ptr < 0 or ptr + size > memory.data_len(store):
                return 0
            name = bytes(memory.read(store, ptr, ptr + size)).decode("utf8")
            path = by_name.get(name)
            pending = path.read_bytes() if path else None
            print("module", name, len(pending or b""), flush=True)
            return len(pending or b"")

        def copy(ptr, size):
            if (
                pending is None
                or len(pending) != size
                or ptr < 0
                or ptr + size > memory.data_len(store)
            ):
                raise ValueError("invalid BEAM copy")
            memory.write(store, pending, ptr)

        def mul(ptr, al, ah, bl, bh):
            mask = (1 << 64) - 1
            product = ((ah << 64) | (al & mask)) * ((bh << 64) | (bl & mask))
            memory.write(store, (product % (1 << 128)).to_bytes(16, "little"), ptr)

        next_stop_check = 0.0

        def keep_running():
            nonlocal next_stop_check
            now = time.monotonic()
            if now >= deadline:
                return 0
            if now >= next_stop_check:
                next_stop_check = now + 0.25
                return int(not stop_file.exists())
            return 1

        funcs = {
            "__multi3": mul,
            "typhon_module_size": lookup,
            "typhon_module_copy": copy,
            "typhon_host_monotonic_ns": time.monotonic_ns,
            "typhon_http_continue": keep_running,
        }
        imports = []
        for imp in module.imports:
            if imp.module != "env":
                raise ValueError(f"unexpected import namespace {imp.module}")
            if imp.name.startswith("net_"):
                call = host.callback(imp.name, store)
                imports.append(wt.Func(store, imp.type, call, access_caller=True))
            else:
                imports.append(wt.Func(store, imp.type, funcs[imp.name]))
        exports = wt.Instance(store, module, imports).exports(store)
        memory = exports["memory"]
        if "__stack_pointer" in exports:
            memory.grow(store, 128)
            exports["__stack_pointer"].set_value(store, memory.data_len(store) - 16)
        rc = exports["typhon_http_run"](store)
    print("typhon_http_run", rc, flush=True)
    if rc != 0:
        raise SystemExit(1)


def run(args, directory):
    port = bench._available_port(0)
    token = secrets.token_hex(3)
    beam = bench._compile_guest(directory, port, token, shutil.which("elixirc"))
    if args.backend == "native":
        native = (
            Path(args.native_bin)
            if args.native_bin
            else TYPHON_ROOT
            / "build"
            / ("typhon-shipping.exe" if os.name == "nt" else "typhon-shipping")
        )
        cmd = [
            str(native),
            "--pa",
            str(common.ELIXIR_BEAM_DIR),
            "--pa",
            str(common.HTTP_BENCH_EBIN),
            "--pa",
            str(common.HTTP_BENCH_CONS),
            "--schedulers",
            "1",
            str(beam),
            "start",
        ]
    else:
        cmd = [
            sys.executable,
            __file__,
            "--serve",
            str(args.module),
            str(directory),
            str(port),
            args.backend,
        ]
    # Reuse the canonical readiness, warm-up, response and timed request checks.
    env = dict(os.environ, HTTP_BENCH_MODE="inline")
    res = bench._bench_server(
        "Typhon " + args.backend,
        cmd,
        env,
        port,
        args.connections,
        args.serial_requests,
        args.pipeline_requests,
        args.pipeline_depth,
        token.encode(),
    )
    for r in res:
        print(json.dumps(asdict(r)), flush=True)


if __name__ == "__main__":
    if "--serve" in sys.argv:
        serve(sys.argv[2], Path(sys.argv[3]), int(sys.argv[4]), sys.argv[5])
    else:
        ap = argparse.ArgumentParser()
        ap.add_argument(
            "backend", choices=["native", "core", "wasi", "wasi-pipe", "wasi-dynamic"]
        )
        ap.add_argument("module", nargs="?")
        ap.add_argument("--connections", type=int, default=4)
        ap.add_argument("--serial-requests", type=int, default=8000)
        ap.add_argument("--pipeline-requests", type=int, default=32000)
        ap.add_argument("--pipeline-depth", type=int, default=16)
        ap.add_argument("--native-bin")
        args = ap.parse_args()
        if args.backend != "native" and not args.module:
            ap.error("the selected backend requires a Typhon Wasm module")
        with tempfile.TemporaryDirectory() as temp:
            run(args, Path(temp))

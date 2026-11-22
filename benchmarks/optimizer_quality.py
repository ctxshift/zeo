# /// script
# requires-python = ">=3.11"
# dependencies = ["wasmtime==51.0.0"]
# ///
"""Compare Clang native, Clang Wasm, and direct Wasm on one checked integer kernel."""

import argparse
import ctypes
from importlib.metadata import version
import json
import os
from pathlib import Path
import platform
import statistics
import sys
import tempfile
from time import perf_counter_ns

import wasmtime as wt

from run import command, digest


SOURCE = Path(__file__).resolve().parent / "fixtures/optimizer-loop.zeo"
MASK = 0xffffffff


def checked(args):
    result = command([str(arg) for arg in args])
    if result["exit"] != 0:
        raise RuntimeError(f"{args[0]} failed: {result['stderr']}")
    return result["stdout"].strip()


def reference(rounds, seed):
    left, right = seed, 123456789
    for i in range(rounds):
        if left < right:
            left = (left + right) & MASK
        else:
            right = (right + left) & MASK
        left = (left + i) & MASK
    return (left + right) & MASK


def wasm_code_bytes(path):
    # Each section in an already validated core module has an id and a ULEB length.
    data = path.read_bytes()
    offset = 8
    while offset < len(data):
        section = data[offset]
        offset += 1
        length = 0
        shift = 0
        while True:
            byte = data[offset]
            offset += 1
            length |= (byte & 127) << shift
            if byte < 128:
                break
            shift += 7
        if section == 10:
            return length
        offset += length
    raise ValueError(f"missing Wasm code section: {path}")


def build(args, out):
    generated = out / "kernel.c"
    checked([args.compiler, "emit-c", SOURCE, "-o", generated, "--profile", "shipping",
             "--runtime-checks", "on"])
    native = out / ("kernel.dll" if sys.platform == "win32" else "kernel.so")
    shared_flags = ["-Wl,/EXPORT:mix"] if sys.platform == "win32" else ["-fPIC"]
    checked([args.clang, "-std=c17", args.level, "-shared", *shared_flags, generated, "-o", native])
    llvm, direct = out / "llvm.wasm", out / "direct.wasm"
    checked([args.wasm_clang or args.clang, "--target=wasm32-unknown-unknown", "-ffreestanding",
             "-std=c17", args.level, "-nostdlib", "-Wl,--no-entry", "-Wl,--export=mix",
             generated, "-o", llvm])
    checked([args.compiler, "build", SOURCE, "--kind", "shared-library", "--profile", "shipping",
             "--runtime-checks", "on", "--platform", "wasm32-freestanding", "--backend",
             "direct-wasm", "-o", direct])
    modules = {"llvm": llvm, "direct": direct}
    for name, path in list(modules.items()):
        optimized = out / f"{name}-opt.wasm"
        checked([args.wasm_opt, args.level, path, "-o", optimized])
        modules[f"{name}+opt"] = optimized
    return native, modules


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--clang", default=os.environ.get("CLANG", "clang"))
    parser.add_argument("--wasm-clang", default=os.environ.get("WASM_CLANG"),
                        help="Wasm-capable Clang with wasm-ld (defaults to --clang)")
    parser.add_argument("--wasm-opt", default=os.environ.get("WASM_OPT", "wasm-opt"))
    parser.add_argument("--goal", choices=["speed", "size"], default="speed")
    parser.add_argument("--output", type=Path, help="fresh directory (default: new run under build/optimizer)")
    parser.add_argument("--samples", type=int, default=20)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    args.level = "-O3" if args.goal == "speed" else "-Oz"
    args.compiler = args.compiler.resolve(strict=True)
    if args.output:
        out = args.output.resolve()
        out.mkdir(parents=True)
    else:
        parent = Path("build/optimizer").resolve()
        parent.mkdir(parents=True, exist_ok=True)
        out = Path(tempfile.mkdtemp(prefix=f"{args.goal}-", dir=parent))
    native, modules = build(args, out)
    config = wt.Config()
    config.strategy = "cranelift"
    config.cranelift_opt_level = "speed" if args.goal == "speed" else "speed_and_size"
    engine = wt.Engine(config)
    library = ctypes.CDLL(str(native))
    kernel = library.mix
    kernel.argtypes = [ctypes.c_uint32, ctypes.c_uint32]
    kernel.restype = ctypes.c_uint32
    calls = {"native": kernel}
    for name, path in modules.items():
        module = wt.Module.from_file(engine, path)
        store = wt.Store(engine)
        function = wt.Instance(store, module, []).exports(store)["mix"]
        calls[name] = lambda n, seed, f=function, s=store: f(s, n, seed) & MASK

    rounds = 1_000_000
    seeds = (0, 41, 0x80000001, MASK)
    expected = {seed: reference(rounds, seed) for seed in seeds}
    timings = {name: [] for name in calls}
    names = list(calls)
    for sample in range(-1, args.samples):
        offset = sample % len(names)
        for name in names[offset:] + names[:offset]:
            seed = seeds[sample % len(seeds)]
            start = perf_counter_ns()
            actual = calls[name](rounds, seed)
            elapsed = perf_counter_ns() - start
            if actual != expected[seed]:
                raise ValueError(f"{name}: seed {seed}: expected {expected[seed]}, got {actual}")
            if sample >= 0:
                timings[name].append(elapsed / rounds)
    files = {"native": native, **modules}
    rows = {name: {"artifact_bytes": path.stat().st_size, "artifact_sha256": digest(path),
                   "ns_per_iteration": timings[name], "median_ns": statistics.median(timings[name])}
            for name, path in files.items()}
    for name, path in modules.items():
        rows[name]["wasm_code_bytes"] = wasm_code_bytes(path)
    report = {"platform": platform.platform(), "machine": platform.machine(), "goal": args.goal,
              "rounds": rounds, "seeds": seeds, "source_sha256": digest(SOURCE),
              "zeo": checked([args.compiler, "--version"]), "zeo_sha256": digest(args.compiler),
              "clang": checked([args.clang, "--version"]).splitlines()[0],
              "wasm_clang": checked([args.wasm_clang or args.clang, "--version"]).splitlines()[0],
              "wasm_opt": checked([args.wasm_opt, "--version"]), "wasmtime": version("wasmtime"),
              "results": rows}
    (out / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    for name, row in rows.items():
        print(f"{name:12} {row['median_ns']:.3f} ns/iteration  {row['artifact_bytes']} bytes")
    print(out / "report.json")


if __name__ == "__main__":
    main()

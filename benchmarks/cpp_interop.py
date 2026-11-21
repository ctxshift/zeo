"""Measure direct C++ imports against a handwritten C ABI adapter."""

import argparse
import ctypes
import hashlib
import json
import report_paths
import os
from pathlib import Path
import platform
import signal
import statistics
import subprocess
import time


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def peak_rss_kib(process):
    if os.name == "nt":
        class Counters(ctypes.Structure):
            _fields_ = [("cb", ctypes.c_ulong), ("faults", ctypes.c_ulong),
                        ("peak", ctypes.c_size_t), ("working", ctypes.c_size_t),
                        ("peak_pool", ctypes.c_size_t), ("pool", ctypes.c_size_t),
                        ("peak_nonpaged", ctypes.c_size_t), ("nonpaged", ctypes.c_size_t),
                        ("pagefile_usage", ctypes.c_size_t), ("peak_pagefile_usage", ctypes.c_size_t)]
        counters = Counters()
        counters.cb = ctypes.sizeof(counters)
        if ctypes.windll.psapi.GetProcessMemoryInfo(
            int(process._handle), ctypes.byref(counters), counters.cb
        ):
            return counters.peak // 1024
        return None
    try:
        for line in Path(f"/proc/{process.pid}/status").read_text().splitlines():
            if line.startswith("VmHWM:"):
                return int(line.split()[1])
    except OSError:
        pass
    return None


def command(args, log, timeout=120):
    start = time.perf_counter()
    with log.with_suffix(".out").open("wb") as out, log.with_suffix(".err").open("wb") as err:
        process = subprocess.Popen(args, stdout=out, stderr=err,
                                   start_new_session=os.name != "nt")
        peak = None
        while process.poll() is None:
            sample = peak_rss_kib(process)
            peak = max(peak or 0, sample or 0) or None
            if time.perf_counter() - start > timeout:
                if os.name == "nt":
                    process.kill()
                else:
                    os.killpg(process.pid, signal.SIGKILL)
                raise TimeoutError(f"timed out: {args}")
            time.sleep(0.005)
    stderr = log.with_suffix(".err").read_text(errors="replace")
    record = {"command": list(map(str, args)), "seconds": time.perf_counter() - start,
              "exit": process.returncode, "peak_rss_kib": peak,
              "stderr": stderr[-4000:]}
    for line in stderr.splitlines():
        if line.startswith('{"'):
            try:
                value = json.loads(line)
            except json.JSONDecodeError:
                continue
            if value.get("kind") == "zeo.timings.v1":
                record["timings"] = value
    return record


def fixture(root, variant, calls):
    native = root / "src/native"
    app = root / "src/app"
    native.mkdir(parents=True)
    app.mkdir(parents=True)
    (root / "package.toml").write_text(
        "manifest-version = 1\n[package]\nname = 'cpp-bench'\nversion = '0.1.0'\n"
        "source-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\n"
        "sources = ['src/native/helper.cpp']\n[targets.app]\n"
        "kind = 'executable'\nroot-module = 'app'\n", encoding="utf-8")
    (native / "math.hpp").write_text(
        "namespace demo { inline int next(int value) noexcept { return value + 1; } }\n",
        encoding="utf-8")
    helper = """#include "math.hpp"
#include <cstdlib>
#include <new>
static int allocations = 0;
void* operator new(std::size_t size) { ++allocations; if (void* p = std::malloc(size)) return p; throw std::bad_alloc(); }
void operator delete(void* p) noexcept { std::free(p); }
extern "C" int allocation_count() { return allocations; }
"""
    if variant == "handwritten":
        helper += 'extern "C" int next(int value) noexcept { return demo::next(value); }\n'
    (native / "helper.cpp").write_text(helper, encoding="utf-8")
    prefix = ('cpp import api from "math.hpp" { demo::next; }\n'
              if variant == "generated" else 'extern C fn next(value: i32) -> i32;\n')
    call = "api.next(value)" if variant == "generated" else "next(value)"
    def zeo(edited):
        body = "const result = value;\n    " if edited else ""
        checked = "result" if edited else "value"
        return (prefix + "extern C fn allocation_count() -> i32;\n"
                "fn main() -> i32 { unsafe {\n"
                "    const before = allocation_count();\n"
                "    var value: i32 = 0;\n"
                f"    while value < {calls} {{ value = {call}; }}\n"
                f"    {body}const after = allocation_count();\n"
                f"    if {checked} != {calls} || before != after {{ return 1; }}\n"
                "    return 0;\n} }\n")
    (app / "main.zeo").write_text(zeo(False), encoding="utf-8")
    return zeo


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--notes", required=True)
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--calls", type=int, default=20_000_000)
    args = parser.parse_args()
    if args.samples < 1 or args.calls < 1:
        parser.error("samples and calls must be positive")
    compiler = args.compiler.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    report = {"schema": 1, "host": platform.platform(), "machine": platform.machine(),
              "compiler": str(compiler), "compiler_sha256": sha256(compiler),
              "notes": args.notes, "calls": args.calls,
              "method": "cold is an empty Zeo cache with warm OS cache; each build starts a new compiler process; runtime includes process launch; peak RSS sampled every 5 ms; variants alternate order",
              "cxx": os.environ.get("CXX", "cl" if os.name == "nt" else "c++"),
              "libclang_path": os.environ.get("LIBCLANG_PATH"), "records": []}
    for sample in range(args.samples):
        variants = ("generated", "handwritten") if sample % 2 == 0 else ("handwritten", "generated")
        for variant in variants:
            root = args.output / f"{variant}-{sample}"
            zeo = fixture(root, variant, args.calls)
            source_hashes = {str(path.relative_to(root)): sha256(path)
                             for path in sorted(root.rglob("*")) if path.is_file()}
            exe = root / ("app.exe" if os.name == "nt" else "app")
            build = [str(compiler), "build", str(root / "package.toml"),
                     "-o", str(exe), "--profile", "shipping", "--timings"]
            records = {"variant": variant, "sample": sample, "source_sha256": source_hashes}
            records["cold"] = command(build, root / "cold")
            if records["cold"]["exit"] != 0:
                raise RuntimeError(records["cold"]["stderr"])
            records["warm"] = command(build, root / "warm")
            if records["warm"]["exit"] != 0:
                raise RuntimeError(records["warm"]["stderr"])
            (root / "src/app/main.zeo").write_text(zeo(True), encoding="utf-8")
            records["edit"] = command(build, root / "edit")
            if records["edit"]["exit"] != 0:
                raise RuntimeError(records["edit"]["stderr"])
            runs = [command([str(exe)], root / f"runtime-{i}") for i in range(5)]
            records["runtime_runs"] = runs
            records["runtime"] = {"seconds": statistics.median(run["seconds"] for run in runs),
                                  "exit": next((run["exit"] for run in runs if run["exit"] != 0), 0)}
            (root / "src/app/main.zeo").write_text(
                zeo(True).replace("demo::next", "demo::missing"), encoding="utf-8")
            records["diagnostic"] = command(
                [str(compiler), "check", str(root / "package.toml"), "--timings"],
                root / "diagnostic") if variant == "generated" else None
            report["records"].append(records)
            for phase in ("cold", "warm", "edit", "runtime"):
                if records[phase]["exit"] != 0:
                    raise RuntimeError(f"{variant} {sample} {phase}: {records[phase]['stderr']}")
            counts = records["edit"].get("timings", {}).get("counts", {})
            if counts.get("cpp_source_objects_compiled", 0) or counts.get("cpp_adapter_objects_compiled", 0):
                raise RuntimeError("private Zeo edit launched C++ compilation")
            if variant == "generated" and records["diagnostic"]["exit"] == 0:
                raise RuntimeError("invalid C++ selection was accepted")
    report["medians"] = {
        variant: {phase: statistics.median(
            row[phase]["seconds"] for row in report["records"] if row["variant"] == variant)
                  for phase in ("cold", "warm", "edit", "runtime", "diagnostic")
                  if phase != "diagnostic" or variant == "generated"}
        for variant in ("generated", "handwritten")
    }
    (args.output / "report.json").write_text(report_paths.dumps(report), encoding="utf-8")
    print(json.dumps(report["medians"], indent=2))


if __name__ == "__main__":
    main()

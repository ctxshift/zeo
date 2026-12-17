"""Measure native reuse across separately restarted compiler processes."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import time


MODULE_COUNTS = (1, 10, 50, 100)
MANIFEST = """manifest-version = 1
[package]
name = 'warm-curve'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
"""


def write_fixture(root, count):
    files = {"package.toml": MANIFEST}
    names = [f"unit{i}" for i in range(count)]
    for name in names:
        files[f"src/{name}/{name}.zeo"] = "pub fn value() -> i32 { return 0; }\n"
    imports = "".join(f"use {name};\n" for name in names)
    expression = " + ".join(["42", *(f"{name}.value()" for name in names)])
    files["src/app/main.zeo"] = f"{imports}fn main() -> i32 {{ return {expression}; }}\n"
    hashes = {}
    for relative, contents in files.items():
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        data = contents.encode()
        path.write_bytes(data)
        hashes[relative] = hashlib.sha256(data).hexdigest()
    return hashes


def invoke(command, root, timeout):
    started = time.perf_counter()
    result = subprocess.run(command, cwd=root, capture_output=True, text=True, timeout=timeout)
    return result, time.perf_counter() - started


def native_version(root, timeout):
    cc = os.environ.get("CC") or ("cl" if os.name == "nt" else "cc")
    flag = "/?" if Path(cc).stem.lower() == "cl" else "--version"
    try:
        result, _ = invoke([cc, flag], root, timeout)
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"command": [cc, flag], "error": str(error)}
    lines = (result.stdout + result.stderr).splitlines()
    return {"command": [cc, flag], "exit": result.returncode, "version": lines[0] if lines else None}


def check_warm(counts, units, apple):
    if counts.get("compiled_objects", 0) or counts.get("reused_objects") != units:
        raise RuntimeError(f"expected reuse of {units} compiled objects, got {counts}")
    if apple and (
        counts.get("native_toolchain_probe_hits") != 1
        or counts.get("links") != 0
        or counts.get("reused_links") != 1
    ):
        raise RuntimeError(f"expected one Apple probe hit and linked image reuse, got {counts}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", required=True, type=Path, help="release Zeo binary")
    parser.add_argument("--output", required=True, type=Path, help="new results directory")
    parser.add_argument("--notes", required=True, help="background load and power conditions")
    parser.add_argument("--samples", type=int, default=10, help="warm restarts at 101 units")
    parser.add_argument("--timeout", type=float, default=240, help="per-process timeout in seconds")
    parser.add_argument("--require-apple-reuse", action="store_true")
    args = parser.parse_args()
    if args.samples < 3 or args.timeout <= 0:
        parser.error("use at least three warm restarts and a positive timeout")
    compiler = args.compiler.resolve(strict=True)
    output = args.output.resolve()
    output.mkdir(parents=True)
    report_path = output / "summary.json"
    report = {
        "schema": "zeo.native-warm-curve.v1",
        "compiler": str(compiler),
        "compiler_sha256": hashlib.sha256(compiler.read_bytes()).hexdigest(),
        "host": platform.platform(),
        "profile": "iteration",
        "runtime_checks": "on",
        "notes": args.notes,
        "require_apple_reuse": args.require_apple_reuse,
        "cases": {},
    }
    try:
        info, _ = invoke([str(compiler), "--build-info"], output, args.timeout)
        if info.returncode:
            raise RuntimeError(info.stderr)
        report["build_info"] = info.stdout
        report["native_toolchain"] = native_version(output, args.timeout)
        for count in MODULE_COUNTS:
            units = count + 1
            root = output / f"modules-{count}"
            image = root / ("app.exe" if os.name == "nt" else "app")
            command = [
                str(compiler), "build", "package.toml", "--profile", "iteration",
                "--runtime-checks", "on", "--timings", "--cache-dir", str(root / "cache"),
                "-o", str(image),
            ]
            samples = []
            case = {"command": command, "sources": write_fixture(root, count), "samples": samples}
            report["cases"][str(units)] = case
            for index in range(1 + (args.samples if count == MODULE_COUNTS[-1] else 3)):
                result, wall = invoke(command, root, args.timeout)
                (root / f"build-{index}.log").write_text(
                    result.stdout + result.stderr, encoding="utf-8"
                )
                sample = {"restart": index, "compiler_wall_seconds": wall, "exit": result.returncode}
                samples.append(sample)
                if result.returncode:
                    raise RuntimeError(f"{units} units, build {index} failed")
                timing = next(
                    json.loads(line)
                    for line in result.stderr.splitlines()
                    if '"kind":"zeo.timings.v1"' in line
                )
                sample["timing"] = timing
                if timing["counts"]["c_units"] != units:
                    raise RuntimeError(f"expected {units} generated C units")
                if index:
                    check_warm(timing["counts"], units, args.require_apple_reuse)
                program, _ = invoke([str(image)], root, args.timeout)
                sample["program_exit"] = program.returncode
                (root / f"program-{index}.log").write_text(
                    program.stdout + program.stderr, encoding="utf-8"
                )
                if program.returncode != 42:
                    raise RuntimeError(f"{units} units, build {index} returned {program.returncode}")
            third = samples[3]["timing"]["total_seconds"]
            median = statistics.median(sample["timing"]["total_seconds"] for sample in samples[1:])
            case.update(third_warm_seconds=third, median_warm_seconds=median)
            print(f"{units:3} units  third warm {third * 1000:7.2f} ms  median {median * 1000:7.2f} ms")
    except (OSError, RuntimeError, subprocess.TimeoutExpired, ValueError, KeyError, StopIteration) as error:
        report["error"] = str(error) or str(type(error).__name__)
        print(f"Benchmark failed. See {report_path}")
        return 1
    finally:
        report_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

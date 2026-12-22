#!/usr/bin/env python3
"""Compile and run the saved Windows x64 C artifacts from a strict differential."""

import argparse
import hashlib
import os
import platform
import shutil
import tomllib
from pathlib import Path

from compiler_differential import capture, differences, inventory, parse_json, program, save


ARMS = ("rust", "candidate")
PROGRAMS = {
    "valid": ("valid",),
    "probe": ("fold", "missing-assembler", "missing-source", "unknown-symbol"),
}
SYSTEM_LIBRARIES = (
    "advapi32.lib", "userenv.lib", "iphlpapi.lib", "psapi.lib", "ws2_32.lib",
    "dbghelp.lib", "ole32.lib", "shell32.lib", "bcrypt.lib", "user32.lib",
)


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def executable(name):
    resolved = shutil.which(name)
    if not resolved:
        raise ValueError(f"{name} was not found. Run through mise run toolchain.")
    return Path(resolved).resolve(strict=True)


def present_artifact(root, arm, case):
    artifact = root / arm / "outputs" / f"{case}-emit"
    observed = inventory(artifact)
    expected = parse_json((root / arm / "evidence" / f"{case}-emit" / "files.json").read_bytes())
    units = sorted((artifact / "unit.c").glob("*.c"))
    if not units or observed != expected:
        raise ValueError(f"Missing or changed C files for {arm} {case}")
    return artifact, units, observed


def package_assets(root, expected):
    if inventory(root) != expected:
        raise ValueError(f"Missing or changed locked package files under {root}")
    sources = []
    inputs = []
    for manifest in sorted(root.glob("*/*/*/package.toml")):
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        assets = data.get("native-assets", {}).get("windows-x64", {})
        if set(assets) - {"link-inputs"}:
            raise ValueError(f"Unexpected Windows native asset settings in {manifest}")
        for files, destination in (
            (data.get("common-sources", []) + data.get("native-sources", []), sources),
            (assets.get("link-inputs", []), inputs),
        ):
            for entry in files:
                asset = (manifest.parent / entry).resolve(strict=True)
                if not asset.is_relative_to(manifest.parent) or not asset.is_file():
                    raise ValueError(f"Invalid native asset {entry!r} in {manifest}")
                destination.append(asset)
    if not sources or not inputs:
        raise ValueError(f"Missing locked Windows native assets under {root}")
    return [*sources, *inputs, *SYSTEM_LIBRARIES]


def checkout_headers(payload):
    paths = (payload / "compiler/src/native", payload / "src/codegen/runtime")
    required = (paths[0] / "bootstrap_runtime.h", paths[1] / "memory.c")
    for path in required:
        if not path.is_file():
            raise ValueError(f"Missing compiler runtime header {path}")
    return paths


def execute_replay(root, payload, output, compilers, timeout):
    strict_path = root / "report.json"
    strict = parse_json(strict_path.read_bytes())
    if strict.get("mode") != "candidate-comparison" or strict.get("strict_c") is not True:
        raise ValueError("Expected a saved strict candidate comparison")
    headers = checkout_headers(payload)
    tools = [executable(name) for name in compilers]
    if len(set(tools)) != len(tools):
        raise ValueError("Supply each C compiler once")
    link = executable("link.exe")
    output.mkdir(parents=True, exist_ok=False)
    report = {
        "strict_report_sha256": sha256(strict_path),
        "strict_passed": strict["passed"],
        "compiler_sha256": strict["compiler_sha256"],
        "headers": {path.relative_to(payload).as_posix(): inventory(path) for path in headers},
        "link": {"path": str(link), "sha256": sha256(link)},
        "runs": [],
        "failures": [],
    }
    reference = {}
    for number, cc in enumerate(tools):
        record = {"cc": str(cc), "sha256": sha256(cc), "images": []}
        report["runs"].append(record)
        for arm in ARMS:
            assets = package_assets(root / arm / "packages", strict["package_inputs"])
            for case, names in PROGRAMS.items():
                artifact, units, files = present_artifact(root, arm, case)
                working = output / f"{number}-{arm}-{case}"
                working.mkdir()
                binary = working / "app.exe"
                args = [cc, "/nologo", "/std:c17", "/utf-8", "/fp:strict", "/MT",
                        f"/Fe{binary}", *(f"/I{path}" for path in headers), *units]
                if case == "probe":
                    args.extend(assets)
                compilation, _, _ = capture(args, working, working / "compile", timeout)
                image = {"arm": arm, "case": case, "emitted_files": files, "results": {}}
                record["images"].append(image)
                if compilation["exit"] != 0 or not binary.is_file():
                    report["failures"].append(f"{cc.name} {arm} {case}: C compilation failed")
                    continue
                image["sha256"] = sha256(binary)
                for name in names:
                    observed, passed = program(binary, working / name, working / f"{name}-receipt",
                                               timeout, (), name, probe=case == "probe")
                    key = case, name
                    fields = differences(reference[key], observed) if key in reference else []
                    reference.setdefault(key, observed)
                    image["results"][name] = {
                        "exit": observed.exit, "oracle_passed": passed, "differences": fields,
                    }
                    if not passed or fields:
                        report["failures"].append(f"{cc.name} {arm} {case}/{name}: execution differed")
                if inventory(artifact) != files:
                    report["failures"].append(f"{cc.name} {arm} {case}: emitted input files changed")
    report["passed"] = not report["failures"]
    save(output / "report.json", report)
    return report["passed"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--differential", required=True, type=Path)
    parser.add_argument("--payload-root", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--cc", action="append", help="C compiler with an MSVC-compatible CLI. Repeat for additional compilers.")
    parser.add_argument("--timeout", type=int, default=120)
    args = parser.parse_args()
    if os.name != "nt" or platform.machine().lower() not in ("amd64", "x86_64"):
        parser.error("This replay uses the saved native Windows x64 package assets")
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    try:
        passed = execute_replay(args.differential.resolve(strict=True), args.payload_root.resolve(strict=True),
                                args.out.resolve(), args.cc or ("cl.exe", "clang-cl.exe"), args.timeout)
    except (OSError, ValueError, KeyError) as error:
        parser.error(str(error))
    print(f"{'PASS' if passed else 'FAIL'} emitted C execution at {args.out / 'report.json'}")
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())

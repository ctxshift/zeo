#!/usr/bin/env python3
"""Compile and run the saved Windows x64 C artifacts from a strict differential."""

import argparse
import hashlib
import os
import platform
import shutil
import tomllib
from pathlib import Path

from compiler_differential import (
    CHECKED, capture, corpus, differences, file_inventory_sha256, inventory, observe, parse_json, program, save_report,
)


ARMS = ("rust", "candidate")
PROGRAMS = {
    "valid": ("valid",),
    "probe": ("fold", "missing-assembler", "missing-source", "unknown-symbol"),
}
PROBE_ABI = (
    ("argument-count", (), "checked", None, b"argument count"),
    ("environment-value", ("compile module",), "wrong", None, b"environment value"),
    ("environment-absent", ("compile module",), None, None, b"environment missing"),
    ("environment-present", ("compile module",), "checked", "present", b"unexpected environment entry"),
)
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


def producer(root, arm, expected):
    receipt = parse_json((root / f"{arm}-info" / "command.json").read_bytes())
    command = receipt["command"]
    if len(command) != 2 or command[1] != "--build-info" or receipt["exit"] != 0:
        raise ValueError(f"Missing producer identity receipt for {arm}")
    binary = Path(command[0])
    if not binary.is_absolute() or sha256(binary) != expected:
        raise ValueError(f"Producer executable identity changed for {arm}")
    return command[0]


def emission(root, lane, case, producer_path, step, expected_inventory):
    name = step.name
    artifact, units, files = present_artifact(root, lane, case)
    receipt = root / lane / "evidence" / name
    command = parse_json((receipt / "command.json").read_bytes())
    args = list(step.args)
    args[2:2] = ("-o", f"../outputs/{name}/unit.c")
    args.extend(("--cache-dir", f"../cache/{name}"))
    workspace = Path(command["cwd"])
    if (command["command"] != [producer_path, *args] or command["exit"] != 0
            or workspace.name != step.fixture or workspace.parent.name != "active"):
        raise ValueError(f"Producer invocation does not match the strict receipt for {lane}/{name}")
    stderr = (receipt / "stderr").read_bytes()
    stdout = (receipt / "stdout").read_bytes()
    active = workspace.parent
    paths = [(workspace, f"<fixture:{case}>"), (active / "packages", "<packages>"),
             (active / "outputs", "<outputs>")]
    observed = observe(command, stdout, stderr, files, paths, step.stream)
    if file_inventory_sha256(files) != expected_inventory:
        raise ValueError(f"Emitted inventory digest changed for {lane}/{name}")
    return artifact, units, observed


def verified_emissions(root, strict):
    steps = {step.name: step for step in corpus() if step.name in {f"{case}-emit" for case in PROGRAMS}}
    receipts = {}
    inventories = strict.get("c_inventory_sha256")
    if not isinstance(inventories, dict) or not inventories:
        raise ValueError("Re-run the strict comparison to record its emitted inventory digests")
    for arm in ARMS:
        repeat_lane = f"{arm}-repeat"
        first_hashes = inventories.get(arm)
        repeat_hashes = inventories.get(repeat_lane)
        if not (isinstance(first_hashes, dict) and isinstance(repeat_hashes, dict)):
            raise ValueError(f"Malformed emitted inventory receipt for {arm}")
        producer_path = producer(root, arm, strict["compiler_sha256"][arm])
        for case in PROGRAMS:
            name = f"{case}-emit"
            first = emission(root, arm, case, producer_path, steps[name], first_hashes.get(name))
            repeat = emission(root, repeat_lane, case, producer_path, steps[name], repeat_hashes.get(name))
            fields = differences(first[2], repeat[2])
            if fields or strict["comparisons"][f"{arm}-repeat"]["mismatches"].get(name):
                raise ValueError(f"Repeat emission receipt disagrees for {arm}/{name}")
            receipts[arm, case] = first
    comparison = strict["comparisons"]["candidate"]
    layouts = set(comparison["c_layout_differences"])
    for case in PROGRAMS:
        name = f"{case}-emit"
        fields = differences(receipts["rust", case][2], receipts["candidate", case][2])
        if fields != comparison["mismatches"].get(name, []) or ("files" in fields) != (name in layouts):
            raise ValueError(f"Retained {name} lanes disagree with the strict comparison")
    return receipts


def compile_environment():
    # cl and clang-cl accept environment switches before and after the explicit arguments.
    return {name: value for name, value in os.environ.items() if name.upper() not in {"CL", "_CL_"}}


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


def replay_probe_abi(binary, working, image, report, compiler, arm, timeout):
    for name, arguments, profile, extra, error in PROBE_ABI:
        env = dict(os.environ)
        for key, value in (("ZEO_PROBE_PROFILE", profile), ("ZEO_PROBE_MISSING", extra)):
            if value is None:
                env.pop(key, None)
            else:
                env[key] = value
        cwd = working / name
        cwd.mkdir()
        result, stdout, stderr = capture((binary, *arguments), cwd, working / f"{name}-receipt", timeout, env=env)
        passed = result["exit"] == 1 and not stdout and stderr.replace(b"\r\n", b"\n") == error + b"\n" and not inventory(cwd, directories=True)
        image["results"][name] = {"arguments": arguments,
                                  "environment": {"ZEO_PROBE_PROFILE": profile, "ZEO_PROBE_MISSING": extra},
                                  "exit": result["exit"], "oracle_passed": passed}
        if not passed:
            report["failures"].append(f"{compiler.name} {arm} probe/{name}: runtime ABI behavior differed")


def emit_debug_traps(root, strict, output, timeout):
    fixture = root / "fixtures" / "runtime"
    source = fixture / "trap.zeo"
    inputs = strict["inputs"]["runtime"]
    if inventory(fixture) != inputs:
        raise ValueError("The debug trap fixture changed since the strict comparison")
    controls = {}
    for arm in ARMS:
        binary = producer(root, arm, strict["compiler_sha256"][arm])
        lane = output / f"{arm}-debug-trap"
        lane.mkdir()
        first = lane / "trap.c"
        emitted = {}
        for name in ("emit", "emit-repeat"):
            target = first if name == "emit" else lane / "repeat.c"
            if os.path.lexists(target):
                raise ValueError(f"{arm} debug trap destination already exists")
            command = (binary, "emit-c", source, "-o", target, "--profile", "debug", *CHECKED)
            result, _, _ = capture(command, fixture, lane / name, timeout)
            if result["exit"] != 0 or not target.is_file() or target.is_symlink():
                raise ValueError(f"{arm} did not emit the checked debug trap")
            emitted[target] = sha256(target)
            if sha256(Path(binary)) != strict["compiler_sha256"][arm] or inventory(fixture) != inputs:
                raise ValueError(f"{arm} modified the producer or source during {name}")
        if first.is_symlink() or sha256(first) != emitted[first] or emitted[first] != emitted[lane / "repeat.c"]:
            raise ValueError(f"{arm} emitted different bytes for an unchanged debug trap")
        controls[arm] = first
    return fixture, controls


def replay_debug_trap(binary, working, fixture, timeout):
    cwd = working / "trap"
    observed, passed = program(binary, cwd, working / "trap-receipt", timeout, (), "trap",
                               trap=True, profile="debug")
    # Validate the original path before substituting a portable label in the summary.
    location = f"  at {fixture.as_posix()}/trap.zeo:2"
    passed = (passed and observed.stderr.splitlines() == ["Zeo panic: division by zero", location]
              and not inventory(cwd, directories=True))
    stderr = observed.stderr.replace(fixture.as_posix(), "<fixture:runtime>")
    return {"exit": observed.exit, "stderr": stderr, "oracle_passed": passed}


def execute_replay(root, payload, output, compilers, timeout):
    strict_path = root / "report.json"
    strict = parse_json(strict_path.read_bytes())
    if strict.get("mode") != "candidate-comparison" or strict.get("strict_c") is not True:
        raise ValueError("Expected a saved strict candidate comparison")
    emissions = verified_emissions(root, strict)
    headers = checkout_headers(payload)
    tools = [executable(name) for name in compilers]
    if len(set(tools)) != len(tools):
        raise ValueError("Supply each C compiler once")
    link = executable("link.exe")
    output.mkdir(parents=True, exist_ok=False)
    fixture, traps = emit_debug_traps(root, strict, output, timeout)
    report = {
        "strict_report_sha256": sha256(strict_path),
        "strict_passed": strict["passed"],
        "compiler_sha256": strict["compiler_sha256"],
        "headers": {path.relative_to(payload).as_posix(): inventory(path) for path in headers},
        "link": {"path": str(link), "sha256": sha256(link)},
        "runs": [],
        "failures": [],
        "debug_trap": {"source": strict["inputs"]["runtime"]["trap.zeo"],
                       "emissions": {arm: sha256(path) for arm, path in traps.items()}},
    }
    reference = {}
    build_env = compile_environment()
    for number, cc in enumerate(tools):
        record = {"cc": str(cc), "sha256": sha256(cc), "images": []}
        report["runs"].append(record)
        for arm in ARMS:
            assets = package_assets(root / arm / "packages", strict["package_inputs"])
            for case, names in PROGRAMS.items():
                artifact, units, observation = emissions[arm, case]
                files = observation.files
                working = output / f"{number}-{arm}-{case}"
                working.mkdir()
                binary = working / "app.exe"
                args = [cc, "/nologo", "/std:c17", "/utf-8", "/fp:strict", "/MT",
                        f"/Fe{binary}", *(f"/I{path}" for path in headers), *units]
                if case == "probe":
                    args.extend(assets)
                compilation, _, _ = capture(args, working, working / "compile", timeout, env=build_env)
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
                if case == "probe":
                    replay_probe_abi(binary, working, image, report, cc, arm, timeout)
                if inventory(artifact) != files:
                    report["failures"].append(f"{cc.name} {arm} {case}: emitted input files changed")

            trap = traps[arm]
            working = output / f"{number}-{arm}-debug-trap"
            working.mkdir()
            binary = working / "app.exe"
            args = [cc, "/nologo", "/std:c17", "/utf-8", "/fp:strict", "/MT",
                    f"/Fe{binary}", *(f"/I{path}" for path in headers), trap]
            compilation, _, _ = capture(args, working, working / "compile", timeout, env=build_env)
            image = {"arm": arm, "case": "debug-trap", "emitted_sha256": report["debug_trap"]["emissions"][arm]}
            record["images"].append(image)
            if compilation["exit"] != 0 or not binary.is_file():
                report["failures"].append(f"{cc.name} {arm}: debug trap compilation failed")
                continue
            image["sha256"] = sha256(binary)
            status = replay_debug_trap(binary, working, fixture, timeout)
            image["results"] = {"trap": status}
            passed = status["oracle_passed"]
            if not passed or sha256(trap) != image["emitted_sha256"]:
                report["failures"].append(f"{cc.name} {arm}: checked debug trap or source location differed")
    if any(inventory(path) != report["headers"][path.relative_to(payload).as_posix()] for path in headers):
        report["failures"].append("Runtime headers changed during C replay")
    report["passed"] = not report["failures"]
    save_report(output / "report.json", report)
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
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(str(error))
    print(f"{'PASS' if passed else 'FAIL'} emitted C execution at {args.out / 'report.json'}")
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())

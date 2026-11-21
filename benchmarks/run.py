"""Restarted-compiler measurements; Python standard library only."""
import argparse
import hashlib
import json
import report_paths
import os
from pathlib import Path
import platform
import shutil
import signal
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def command(args, timeout=300, env=None, origin=None):
    start = time.perf_counter()
    try:
        process = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   env=env, start_new_session=os.name != "nt")
    except OSError as error:
        return {"exit": None, "launch_error": str(error), "seconds": time.perf_counter() - start,
                "stdout": "", "stderr": str(error)}
    launched = time.perf_counter()
    try:
        out, err = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                           capture_output=True, check=False)
        else:
            os.killpg(process.pid, signal.SIGKILL)
        out, err = process.communicate()
        return {"exit": None, "timeout": True, "seconds": time.perf_counter() - start,
                "stdout": out.decode(errors="replace"), "stderr": err.decode(errors="replace")}
    return {"exit": process.returncode, "seconds": time.perf_counter() - start,
            "launch_seconds": launched - start,
            "origin_to_launch_seconds": launched - origin if origin is not None else None,
            "stdout": out.decode(errors="replace"), "stderr": err.decode(errors="replace")}


def environment(compiler, notes):
    result = {"platform": platform.platform(), "machine": platform.machine(),
              "logical_cpus": os.cpu_count(), "compiler": str(compiler),
              "compiler_sha256": digest(compiler), "notes": notes,
              "cc": os.environ.get("CC", "cl" if os.name == "nt" else "cc"),
              "environment": {key: os.environ.get(key) for key in
                              ["CL", "_CL_", "CFLAGS", "INCLUDE", "LIB"]}}
    if os.name == "nt":
        query = """@{cpu=(Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors); ram=(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory; disks=(Get-PhysicalDisk | Select-Object FriendlyName,MediaType,BusType,Size); volume=(Get-Volume -DriveLetter C | Select-Object FileSystemType,Size,SizeRemaining); power=(powercfg /getactivescheme)} | ConvertTo-Json -Depth 4"""
        result["host"] = command(["powershell", "-NoProfile", "-Command", query])
        result["native_version"] = command([result["cc"], "/Bv"])
    else:
        result["native_version"] = command([result["cc"], "--version"])
        result["host"] = {"cpu": command(["lscpu", "--json"]),
                          "disks": command(["lsblk", "--json", "-o", "NAME,MODEL,ROTA,SIZE,TRAN"]),
                          "filesystem": command(["df", "-T", str(Path.cwd())]),
                          "ram": Path("/proc/meminfo").read_text() if Path("/proc/meminfo").exists() else None,
                          "power": "unavailable; operator must describe in notes"}
    return result


def inventory(directory):
    return {str(path.relative_to(directory)).replace("\\", "/"): digest(path)
            for path in sorted(directory.rglob("*")) if path.is_file()
            and path.suffix in {".c", ".obj", ".o", ".exe", ".bin", ".json"}}


def build(compiler, source, output, cache, profile, timeout, link_inputs=(), timings=True):
    args = [str(compiler), "build", str(source), "-o", str(output),
            "--cache-dir", str(cache), "--profile", profile,
            "--runtime-checks", "on", "--explain"]
    if timings:
        args.append("--timings")
    for path in link_inputs:
        args.extend(["--link-input", str(path)])
    result = command(args, timeout)
    result["command"] = args
    for line in result["stderr"].splitlines():
        if line.startswith('{"'):
            value = json.loads(line)
            if value.get("kind") == "zeo.timings.v1":
                result["timings"] = value
    return result


def apply_edits(source, patches):
    for patch in patches:
        path = source / patch["file"]
        content = path.read_text(encoding="utf-8")
        if content.count(patch["before"]) != patch.get("count", 1):
            raise ValueError(f"edit match count differs: {patch}")
        path.write_text(content.replace(patch["before"], patch["after"]), encoding="utf-8")


def measure(compiler, fixture, work, profiles, samples, timeout, cases=None, variant=0, timings=True,
            prime_compiler=None):
    spec = json.loads((fixture / "fixture.json").read_text(encoding="utf-8"))
    if any(case not in {"cold", "unchanged", *spec["edits"]} for case in cases or []):
        raise ValueError("unknown edit case for this fixture")
    if str(variant) not in spec.get("variants", {"0": "default"}):
        raise ValueError("unknown runtime variant for this fixture")
    records = []
    for profile in profiles:
        for scenario in cases or ["cold", "unchanged", *spec["edits"]]:
            for sample in range(samples):
                directory = work / profile / scenario / str(sample)
                source = directory / "source"
                shutil.copytree(fixture, source)
                apply_edits(source, spec.get("baseline_edits", {}).get(scenario, []))
                cache, output = directory / "cache", directory / "app.exe"
                record = {"profile": profile, "scenario": scenario, "sample": sample}
                records.append(record)
                link_inputs, runtime_environment = [], None
                if spec.get("native"):
                    from runtime import native_object, oracle
                    native, record["native_build"] = native_object(directory, profile, timeout, source)
                    if record["native_build"]["exit"] != 0:
                        record["failure"] = "native helper build failed or timed out"
                        continue
                    link_inputs = native
                    runtime_environment = dict(os.environ, ZEO_BENCH_SEED="7", ZEO_BENCH_ROUNDS="1", ZEO_BENCH_VARIANT=str(variant),
                                               ZEO_BENCH_EXPECTED=str(oracle(spec, 7, 1, variant)))
                if scenario != "cold":
                    record["prime"] = build(prime_compiler or compiler, source, output, cache, profile,
                                            timeout, link_inputs, timings)
                    if record["prime"]["exit"] != 0:
                        record["failure"] = "baseline build failed"
                        continue
                before = inventory(cache) if cache.exists() else {}
                apply_edits(source, spec["edits"].get(scenario, []))
                started = time.perf_counter()
                record["build"] = build(compiler, source, output, cache, profile, timeout, link_inputs, timings)
                expected_error = spec.get("expected_errors", {}).get(scenario)
                if expected_error:
                    record["expected_error"] = expected_error
                    record["diagnostic_seconds"] = record["build"]["seconds"]
                    if record["build"]["exit"] in (None, 0) or expected_error not in record["build"]["stderr"]:
                        record["failure"] = "expected diagnostic missing"
                elif record["build"]["exit"] == 0:
                    record["run"] = command([str(output)], timeout, env=runtime_environment, origin=started)
                    record["edit_to_launch_seconds"] = record["run"].get("origin_to_launch_seconds")
                    if record["run"]["exit"] != spec["expected_exit"]:
                        record["failure"] = "output oracle failed"
                else:
                    record["failure"] = "build failed or timed out"
                after = inventory(cache)
                record["artifacts"] = {
                    "added": sorted(after.keys() - before.keys()),
                    "changed": sorted(key for key in before.keys() & after.keys() if before[key] != after[key]),
                    "removed": sorted(before.keys() - after.keys()),
                    "unchanged_count": sum(before[key] == after[key] for key in before.keys() & after.keys()),
                }
                print(f"{spec['name']} {profile} {scenario} {sample}: {record.get('failure', 'ok')}", flush=True)
    return records


def source_scale(fixture):
    paths = sorted(fixture.rglob("*.zeo"))
    return {"files": len(paths), "lines": sum(len(path.read_text(encoding="utf-8").splitlines()) for path in paths),
            "modules": len({path.parent for path in paths}),
            "sha256": {str(path.relative_to(fixture)).replace("\\", "/"): digest(path) for path in paths}}


def summarize(records):
    result = {}
    for profile, scenario in sorted({(r["profile"], r["scenario"]) for r in records}):
        selected = [r for r in records if (r["profile"], r["scenario"]) == (profile, scenario)]
        times = [r["edit_to_launch_seconds"] for r in selected if "failure" not in r and "edit_to_launch_seconds" in r]
        diagnostics = sum("expected_error" in r and "failure" not in r for r in selected)
        result[f"{profile}/{scenario}"] = {"successes": len(times), "diagnostics": diagnostics, "failures": len(selected) - len(times) - diagnostics,
                                           "median_seconds": statistics.median(times) if times else None,
                                           "max_seconds": max(times) if times else None}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--prime-compiler", type=Path,
                        help="compiler used only to prime warm caches (default: measured compiler)")
    parser.add_argument("--fixture", type=Path, default=ROOT / "fixtures/build")
    parser.add_argument("--output", type=Path, required=True, help="new output directory; never overwritten")
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--profiles", nargs="+", default=["debug", "iteration", "shipping"])
    parser.add_argument("--cases", nargs="+")
    parser.add_argument("--variant", type=int, default=0,
                        help="runtime variant used by native fixtures (default: 0)")
    parser.add_argument("--timings", choices=["on", "off"], default="on",
                        help="enable compiler timing records (default: on)")
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--notes", required=True, help="background load and measurement conditions")
    args = parser.parse_args()
    if args.samples < 1 or args.timeout < 1:
        parser.error("samples and timeout must be positive")
    args.output.mkdir(parents=True, exist_ok=False)
    compiler, fixture = args.compiler.resolve(), args.fixture.resolve()
    prime_compiler = args.prime_compiler.resolve() if args.prime_compiler else compiler
    report = {"schema": 1, "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
              "environment": environment(compiler, args.notes), "scale": source_scale(fixture),
              "method": "new compiler process per build; independently primed warm caches; cold means empty Zeo cache, not cold OS cache; implicit checks on",
              "prime_compiler": {"path": str(prime_compiler), "sha256": digest(prime_compiler)},
              "compiler_timings": args.timings, "variant": args.variant}
    report["records"] = measure(compiler, fixture, args.output.resolve() / "work", args.profiles,
                                args.samples, args.timeout, args.cases, args.variant,
                                args.timings == "on", prime_compiler)
    report["summary"] = summarize(report["records"])
    (args.output / "report.json").write_text(report_paths.dumps(report), encoding="utf-8")
    return int(any("failure" in record for record in report["records"]))


if __name__ == "__main__":
    raise SystemExit(main())

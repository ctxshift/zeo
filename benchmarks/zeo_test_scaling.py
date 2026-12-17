"""Measure restarted zeo test runs on 100 named tests using locked zeo-core."""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import statistics

from build_equivalence import cache_inventory, execute, sha256_file


FIXTURE = Path(__file__).resolve().parent / "fixtures" / "test-runner"
MODULES = 10
CASES_PER_MODULE = 10
TARGET_CASE = "mod_0_case_0"


def write_fixture(workspace):
    files = {name: (FIXTURE / name).read_text(encoding="utf-8") for name in (
        "package.toml", "package.lock",
    )}
    files["src/app/main.zeo"] = "fn main() -> i32 { return 0; }\n"
    labels = set()
    for module in range(MODULES):
        name = f"mod_{module}"
        cases = []
        for case in range(CASES_PER_MODULE):
            label = f"{name}_case_{case}"
            labels.add(f"{name}::{name}::{label}")
            cases.append(
                f'test "{label}" {{\n'
                f"    try core.testing.expect(val() + {case} == {module} + {case});\n"
                "}"
            )
        files[f"src/{name}/{name}.zeo"] = (
            f"use core;\n\npub fn val() -> i32 {{ return {module}; }}\n\n"
            + "\n\n".join(cases) + "\n"
        )
    hashes = {}
    for relative, contents in files.items():
        path = workspace / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        data = contents.encode("utf-8")
        path.write_bytes(data)
        hashes[relative] = hashlib.sha256(data).hexdigest()
    return hashes, labels


def record_command(name, command, workspace, output, timeout):
    result = execute(command, timeout, cwd=workspace)
    for stream in ("stdout", "stderr"):
        filename = f"{name}.{stream}.log"
        (output / filename).write_text(result.pop(stream), encoding="utf-8")
        result[stream] = filename
    return result


def verify_cases(sample, output, expected):
    lines = (output / sample["stdout"]).read_text(encoding="utf-8").splitlines()
    passed = [line.removeprefix("PASS ") for line in lines if line.startswith("PASS ")]
    sample["passed"] = len(passed)
    if (sample["exit"] != 0 or sample.get("interrupted") or len(passed) != len(expected)
            or set(passed) != expected or lines[-1:] != [f"{len(expected)} passed; 0 failed"]):
        raise RuntimeError(f"expected {len(expected)} passing cases; see {sample['stdout']} and {sample['stderr']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", required=True, type=Path, help="release Zeo binary")
    parser.add_argument("--output", required=True, type=Path, help="new results directory")
    parser.add_argument("--notes", required=True, help="background load and power conditions")
    parser.add_argument("--package-cache", type=Path, help="reuse a source store verified by zeo fetch")
    parser.add_argument("--timeout", type=float, default=300, help="per-process timeout in seconds")
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("timeout must be positive")
    compiler = args.compiler.resolve()
    if not compiler.is_file():
        parser.error(f"compiler does not exist: {compiler}")
    output = args.output.resolve()
    try:
        output.mkdir(parents=True)
    except FileExistsError:
        parser.error(f"output directory already exists: {output}")
    workspace = output / "workspace"
    packages = args.package_cache.resolve() if args.package_cache else output / "packages"
    report_path = output / "summary.json"
    report = {
        "schema": "zeo.test-scaling.v1",
        "compiler_sha256": sha256_file(compiler),
        "host": platform.platform(),
        "notes": args.notes,
        "timeout_seconds": args.timeout,
        "runs": {},
    }
    try:
        report["fixture_sha256"], all_cases = write_fixture(workspace)
        lock = workspace / "package.lock"
        pinned_lock = lock.read_bytes()
        fetch = [str(compiler), "fetch", "package.toml", "--package-cache", str(packages)]
        cached = (packages / "zeo" / "zeo-core" / "0.2.7").is_dir()
        report["dependency_setup"] = record_command("fetch", fetch, workspace, output, args.timeout)
        report["dependency_setup"]["cached_before_fetch"] = cached
        if report["dependency_setup"]["exit"] != 0 or report["dependency_setup"].get("interrupted"):
            raise RuntimeError("dependency setup failed; see fetch.stderr.log")
        if lock.read_bytes() != pinned_lock:
            raise RuntimeError("dependency setup changed the pinned package.lock")

        command = [str(compiler), "test", "package.toml", "--locked", "--profile", "debug",
                   "--jobs", "8", "--package-cache", str(packages)]
        filtered = command + ["--filter", TARGET_CASE]
        filter_cases = {f"mod_0::mod_0::{TARGET_CASE}"}

        def sample(name, argv, expected):
            record = record_command(name, argv, workspace, output, args.timeout)
            report["runs"][name] = record
            verify_cases(record, output, expected)
            if lock.read_bytes() != pinned_lock:
                raise RuntimeError(f"{name} changed the pinned package.lock")
            print(f"{name:10} {record['seconds']:7.3f} s  {record['passed']} passed", flush=True)

        sample("cold", command, all_cases)
        for index in range(1, 4):
            sample(f"warm-{index}", command, all_cases)
        for index in range(1, 4):
            sample(f"filter-{index}", filtered, filter_cases)
        edited = workspace / "src/mod_4/mod_4.zeo"
        edited.write_bytes(edited.read_bytes().replace(b"return 4;", b"return 2 + 2;", 1))
        report["edited_sha256"] = {"src/mod_4/mod_4.zeo": sha256_file(edited)}
        sample("edited", command, all_cases)
        report["warm_median_seconds"] = statistics.median(
            report["runs"][f"warm-{index}"]["seconds"] for index in range(1, 4)
        )
        report["build"] = cache_inventory(workspace / "build")
    except (OSError, RuntimeError) as error:
        report["error"] = str(error)
        print(f"Benchmark failed. See {report_path}")
        return 1
    finally:
        report_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Results saved to {report_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

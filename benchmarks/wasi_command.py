"""Measure equivalent Zeo and C WASI 0.3.0 commands on the current host."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import time


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "benchmarks/fixtures/wasi-command"
MESSAGE = "Hello from Zeo WASI!"
EDITED = "Hello from Zeo WASI?"


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(command: list[str], cwd: Path, expected: str | None = None) -> float:
    started = time.perf_counter()
    result = subprocess.run(command, cwd=cwd, capture_output=True, text=True,
                            encoding="utf-8", timeout=300, check=False)
    elapsed = time.perf_counter() - started
    if result.returncode or (expected is not None and result.stdout != expected):
        raise RuntimeError(f"{command!r}: exit {result.returncode}\n"
                           f"stdout: {result.stdout}\nstderr: {result.stderr}")
    return elapsed


def receipt_path() -> Path:
    override = os.environ.get("ZEO_WASM_TOOLCHAIN_DIR")
    if override:
        return Path(override) / "selection.json"
    if os.name == "nt":
        return Path(os.environ["LOCALAPPDATA"]) / "Zeo/toolchains/wasm32-wasip3/selection.json"
    return Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "zeo/toolchains/wasm32-wasip3/selection.json"


def source_project(directory: Path) -> None:
    source = directory / "src/app"
    source.mkdir(parents=True)
    shutil.copyfile(FIXTURE / "main.zeo", source / "main.zeo")
    (directory / "package.toml").write_text(
        'manifest-version = 1\n[package]\nname = "wasi-command-benchmark"\n'
        'version = "0.1.0"\nsource-root = "src"\n[dependencies]\n'
        'std = { registry = "zeo", package = "zeo-std", version = "0.2.2" }\n'
        '[targets.app]\nkind = "component"\nroot-module = "app"\n'
        'world = "wasi:cli/command@0.3.0"\n', encoding="utf-8")


def measure_sample(compiler: Path, tools: dict, seed: Path, work: Path,
                   profile: str, launches: int) -> dict:
    project = work / "zeo"
    shutil.copytree(seed, project)
    c_source = work / "main.c"
    shutil.copyfile(FIXTURE / "main.c", c_source)
    c_output = work / "c.wasm"
    zeo_output = project / "build/app.wasm"
    optimization = "-O1" if profile == "iteration" else "-Oz"
    zeo_build = [str(compiler), "build", "--locked", "--profile", profile]
    c_build = [tools["sdk"]["path"], "--target=wasm32-wasip3", "-std=c17",
               "-fno-fast-math", "-ffp-contract=off", optimization,
               str(c_source), "-o", str(c_output)]
    record = {"profile": profile, "commands": {"zeo_build": zeo_build,
              "c_build": c_build}}
    record["zeo_cold_seconds"] = run(zeo_build, project)
    record["c_cold_seconds"] = run(c_build, work)
    record["zeo_unchanged_seconds"] = run(zeo_build, project)
    record["c_rebuild_seconds"] = run(c_build, work)
    for path in (project / "src/app/main.zeo", c_source):
        original = path.read_text(encoding="utf-8")
        if original.count(MESSAGE) != 1:
            raise RuntimeError(f"fixture edit no longer matches {path}")
        path.write_text(original.replace(MESSAGE, EDITED), encoding="utf-8")
    record["zeo_edit_seconds"] = run(zeo_build, project)
    record["c_edit_seconds"] = run(c_build, work)
    record["artifacts"] = {}
    for name, artifact in (("zeo", zeo_output), ("c", c_output)):
        run([tools["validator"]["path"], "validate", str(artifact)], work)
        inspected = subprocess.run(
            [tools["validator"]["path"], "component", "wit", str(artifact)],
            cwd=work, capture_output=True, text=True, check=True)
        if "export wasi:cli/run@0.3.0;" not in inspected.stdout:
            raise RuntimeError(f"{name} output is not a WASI 0.3.0 command")
        runtime = [tools["runtime"]["path"], "run", "-S", "p3=y",
                   "-S", "inherit-env=n", str(artifact)]
        record["artifacts"][name] = {
            "bytes": artifact.stat().st_size, "sha256": digest(artifact),
            "startup_seconds": [run(runtime, work, EDITED + "\n")
                                for _ in range(launches)]}
    return record


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--notes", required=True)
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--launches", type=int, default=5)
    args = parser.parse_args()
    if args.samples < 1 or args.launches < 1:
        parser.error("samples and launches must be positive")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    compiler = args.compiler.resolve()
    receipt = receipt_path()
    tools = json.loads(receipt.read_text(encoding="utf-8"))
    report = {"schema": 1, "host": platform.platform(), "machine": platform.machine(),
              "notes": args.notes, "compiler": {"path": str(compiler),
              "sha256": digest(compiler)}, "toolchain": tools,
              "fixture_sha256": {name: digest(FIXTURE / name)
                                 for name in ("main.zeo", "main.c")},
              "method": "fetch before timing; independent cold project per sample;"
                        " unchanged Zeo build reuses front-end cache but recompiles and links;"
                        " C rebuild invokes clang again;"
                        " startup includes a new Wasmtime process and excludes compilation",
              "samples": []}
    try:
        run([str(compiler), "doctor", "wasm"], output)
        seed = output / "seed"
        source_project(seed)
        run([str(compiler), "fetch", "package.toml"], seed)
        report["lock_sha256"] = digest(seed / "package.lock")
        for profile in ("iteration", "shipping"):
            for index in range(args.samples):
                work = output / "work" / profile / str(index)
                work.mkdir(parents=True)
                sample = measure_sample(compiler, tools, seed, work, profile, args.launches)
                report["samples"].append(sample)
                print(f"{profile} sample {index}: Zeo cold {sample['zeo_cold_seconds']:.3f}s, "
                      f"C cold {sample['c_cold_seconds']:.3f}s", flush=True)
        report["summary"] = {}
        for profile in ("iteration", "shipping"):
            selected = [row for row in report["samples"] if row["profile"] == profile]
            report["summary"][profile] = {
                key: statistics.median(row[key] for row in selected)
                for key in ("zeo_cold_seconds", "c_cold_seconds",
                            "zeo_unchanged_seconds", "c_rebuild_seconds",
                            "zeo_edit_seconds", "c_edit_seconds")}
            for name in ("zeo", "c"):
                report["summary"][profile][f"{name}_bytes"] = statistics.median(
                    row["artifacts"][name]["bytes"] for row in selected)
                report["summary"][profile][f"{name}_startup_seconds"] = statistics.median(
                    seconds for row in selected
                    for seconds in row["artifacts"][name]["startup_seconds"])
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        report["failure"] = str(error)
    (output / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    return int("failure" in report)


if __name__ == "__main__":
    raise SystemExit(main())

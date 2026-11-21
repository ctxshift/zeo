"""Compare equivalent Zeo and C components for one custom WIT world."""

import argparse
import json
import report_paths
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import time

from wasi_command import digest, peak_kib, receipt_path, run


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "benchmarks/fixtures/wasi-custom"


def source_project(directory: Path) -> None:
    (directory / "src/app").mkdir(parents=True)
    (directory / "wit").mkdir()
    shutil.copyfile(FIXTURE / "main.zeo", directory / "src/app/main.zeo")
    shutil.copyfile(FIXTURE / "api.wit", directory / "wit/api.wit")
    (directory / "package.toml").write_text(
        'manifest-version = 1\n[package]\nname = "custom-wit-benchmark"\n'
        'version = "0.1.0"\nsource-root = "src"\n[targets.app]\n'
        'kind = "component"\nroot-module = "app"\n'
        'world = "demo:answer/app@0.1.0"\n', encoding="utf-8")


def sample(compiler: Path, tools: dict, seed: Path, work: Path,
           profile: str, launches: int) -> dict:
    project = work / "zeo"
    shutil.copytree(seed, project)
    c = work / "c"
    c.mkdir()
    shutil.copyfile(FIXTURE / "main.c", c / "main.c")
    generated = c / "generated"
    generated.mkdir()
    zeo_output = project / "build/app.wasm"
    c_output = c / "app.wasm"
    zeo_build = [str(compiler), "build", "--locked", "--profile", profile]
    generate = [tools["bindgen"]["path"], "c", str(FIXTURE), "--world",
                "demo:answer/app@0.1.0", "--out-dir", str(generated)]
    c_build = [tools["sdk"]["path"], "--target=wasm32-wasip3",
               "-mexec-model=reactor", "-std=c17",
               "-O1" if profile == "iteration" else "-Oz", "-I", str(generated),
               str(c / "main.c"), str(generated / "app.c"),
               str(generated / "app_component_type.o"), "-o", str(c_output)]
    record = {"profile": profile, "commands": {"zeo_build": zeo_build,
              "c_generate": generate, "c_build": c_build}}
    record["zeo_cold_seconds"] = run(zeo_build, project)
    record["c_generate_seconds"] = run(generate, c)
    record["c_cold_seconds"] = record["c_generate_seconds"] + run(c_build, c)
    record["zeo_unchanged_seconds"] = run(zeo_build, project)
    record["c_rebuild_seconds"] = run(c_build, c)
    for path in (project / "src/app/main.zeo", c / "main.c"):
        source = path.read_text(encoding="utf-8")
        if source.count("42") != 1:
            raise RuntimeError(f"fixture edit no longer matches {path}")
        path.write_text(source.replace("42", "43"), encoding="utf-8")
    record["zeo_edit_seconds"] = run(zeo_build, project)
    record["c_edit_seconds"] = run(c_build, c)
    record["artifacts"] = {}
    for name, artifact in (("zeo", zeo_output), ("c", c_output)):
        run([tools["validator"]["path"], "validate", str(artifact)], work)
        inspected = subprocess.run(
            [tools["validator"]["path"], "component", "wit", str(artifact)],
            cwd=work, capture_output=True, text=True, check=True)
        if "export run: func() -> u32;" not in inspected.stdout:
            raise RuntimeError(f"{name} lacks the custom WIT export")
        runtime = [tools["runtime"]["path"], "run", "--invoke", "run()",
                   str(artifact)]
        record["artifacts"][name] = {
            "bytes": artifact.stat().st_size, "sha256": digest(artifact),
            "startup_seconds": [run(runtime, work, "43\n") for _ in range(launches)],
            "peak_kib": peak_kib(runtime, work, "43\n")}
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
    tools = json.loads(receipt_path().read_text(encoding="utf-8"))
    report = {"schema": 1, "host": platform.platform(), "machine": platform.machine(),
              "notes": args.notes, "compiler": {"path": str(compiler),
              "sha256": digest(compiler)}, "toolchain": tools,
              "fixture_sha256": {name: digest(FIXTURE / name)
                                 for name in ("main.zeo", "main.c", "api.wit")},
              "method": "fresh project per sample; C cold includes WIT binding generation;"
                        " unchanged Zeo uses component cache; C rebuild invokes clang;"
                        " startup includes new Wasmtime process; peak includes Wasmtime",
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
                row = sample(compiler, tools, seed, work, profile, args.launches)
                report["samples"].append(row)
                print(f"{profile} sample {index}: Zeo cold "
                      f"{row['zeo_cold_seconds']:.3f}s, C cold "
                      f"{row['c_cold_seconds']:.3f}s", flush=True)
        report["summary"] = {}
        for profile in ("iteration", "shipping"):
            rows = [row for row in report["samples"] if row["profile"] == profile]
            summary = {key: statistics.median(row[key] for row in rows)
                       for key in ("zeo_cold_seconds", "c_cold_seconds",
                                   "c_generate_seconds", "zeo_unchanged_seconds",
                                   "c_rebuild_seconds", "zeo_edit_seconds",
                                   "c_edit_seconds")}
            for name in ("zeo", "c"):
                summary[f"{name}_bytes"] = statistics.median(
                    row["artifacts"][name]["bytes"] for row in rows)
                summary[f"{name}_startup_seconds"] = statistics.median(
                    value for row in rows
                    for value in row["artifacts"][name]["startup_seconds"])
                summary[f"{name}_peak_kib"] = statistics.median(
                    row["artifacts"][name]["peak_kib"] for row in rows)
            report["summary"][profile] = summary
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        report["failure"] = str(error)
    (output / "report.json").write_text(report_paths.dumps(report), encoding="utf-8")
    return int("failure" in report)


if __name__ == "__main__":
    raise SystemExit(main())

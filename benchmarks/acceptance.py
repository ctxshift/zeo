"""Measure a previously frozen corpus, preserving failures and unavailable data."""
import argparse
import json
import report_paths
import math
import os
from pathlib import Path
import shutil
import statistics
import time

import corpus
import run
import runtime


def save(path, value):
    path.write_text(report_paths.dumps(value) + "\n", encoding="utf-8")


def execute(executable, spec, seed, rounds, variant, timeout, origin=None, expected=None):
    if expected is None:
        expected = runtime.oracle(spec, seed, rounds, variant)
    environment = dict(os.environ, ZEO_BENCH_SEED=str(seed), ZEO_BENCH_ROUNDS=str(rounds),
                       ZEO_BENCH_VARIANT=str(variant), ZEO_BENCH_EXPECTED=str(expected))
    result = run.command([str(executable)], timeout, env=environment, origin=origin)
    result["expected"] = expected
    try:
        observation = json.loads(result["stdout"])
        if result["exit"] != 42 or observation["checksum"] != expected or not math.isfinite(observation["runtime_seconds"]) or observation["runtime_seconds"] < 0:
            raise ValueError("invalid runtime observation")
        result["observation"] = observation
    except (ValueError, KeyError, TypeError):
        result["failure"] = "runtime oracle or observation failed"
    return result


def reset_cache(cache, snapshot):
    # Only replace the runner's fixed cache child of this newly created work directory.
    if cache.name != "cache" or cache.parent.resolve() != snapshot.parent.resolve():
        raise ValueError("cache reset escaped its work directory")
    if cache.exists():
        shutil.rmtree(cache)
    shutil.copytree(snapshot, cache)


def warm_cases(compiler, source, directory, spec, baseline, method, checkpoint):
    snapshot = directory / "baseline-cache"
    cache = directory / "cache"
    shutil.copytree(cache, snapshot)
    original = {path: path.read_bytes() for path in source.rglob("*.zeo")}
    expected = runtime.oracle(spec, method["seed"], 1, baseline["variant"])
    records = []
    for scenario in ["unchanged", *spec["edits"]]:
        for sample in range(method["build_samples"]):
            for path, content in original.items():
                path.write_bytes(content)
            reset_cache(cache, snapshot)
            record = {"profile": "iteration", "scenario": scenario, "sample": sample}
            records.append(record)
            # A diagnostic case may have a distinct successful assertion-bearing baseline.
            if scenario in spec.get("baseline_edits", {}):
                run.apply_edits(source, spec["baseline_edits"][scenario])
                record["prime"] = run.build(compiler, source, directory / "app.exe", cache,
                                              "iteration", method["build_timeout_seconds"], baseline["objects"])
                if record["prime"]["exit"] != 0:
                    record["failure"] = "assertion-bearing baseline failed"
                    checkpoint(records)
                    continue
            before = run.inventory(cache)
            run.apply_edits(source, spec["edits"].get(scenario, []))
            started = time.perf_counter()
            record["build"] = run.build(compiler, source, directory / "app.exe", cache,
                                          "iteration", method["build_timeout_seconds"], baseline["objects"])
            expected_error = spec.get("expected_errors", {}).get(scenario)
            if expected_error:
                record["expected_error"] = expected_error
                record["diagnostic_seconds"] = record["build"]["seconds"]
                if record["build"]["exit"] in (None, 0) or expected_error not in record["build"]["stderr"]:
                    record["failure"] = "expected diagnostic missing"
            elif record["build"]["exit"] == 0:
                record["run"] = execute(directory / "app.exe", spec, method["seed"], 1,
                                         baseline["variant"], method["runtime_timeout_seconds"], started, expected)
                record["edit_to_launch_seconds"] = record["run"].get("origin_to_launch_seconds")
                if "failure" in record["run"]:
                    record["failure"] = record["run"]["failure"]
            else:
                record["failure"] = "build failed or timed out"
            after = run.inventory(cache)
            record["artifacts"] = {"added": sorted(after.keys() - before.keys()),
                                   "changed": sorted(k for k in before.keys() & after.keys() if before[k] != after[k]),
                                   "removed": sorted(before.keys() - after.keys()),
                                   "unchanged_count": sum(before[k] == after[k] for k in before.keys() & after.keys())}
            checkpoint(records)
            print(f"{spec['name']} {scenario} {sample}: {record.get('failure', 'ok')}", flush=True)
    for path, content in original.items():
        path.write_bytes(content)
    return records


def measure_workload(compiler, fixture, directory, parameters, method):
    directory.mkdir(parents=True)
    spec = json.loads((fixture / "fixture.json").read_text())
    report = {"fixture": spec, "cold": {}, "warm": [], "runtime": []}
    report_path = directory / "report.json"
    def checkpoint(records=None):
        if records is not None:
            report["warm"] = records
        save(report_path, report)
    binaries, baseline = {}, None
    expected = runtime.oracle(spec, method["seed"], 1, parameters["variant"])
    for profile in method["profiles"]:
        work = directory / profile
        work.mkdir()
        source = work / "source"
        shutil.copytree(fixture, source)
        objects, native = runtime.native_object(work, profile, method["build_timeout_seconds"], source)
        record = {"native": native}
        report["cold"][profile] = record
        if native["exit"] != 0:
            record["failure"] = "native helper failed"
            checkpoint()
            continue
        executable = work / "app.exe"
        started = time.perf_counter()
        record["build"] = run.build(compiler, source, executable, work / "cache", profile,
                                     method["build_timeout_seconds"], objects)
        if record["build"]["exit"] != 0:
            record["failure"] = "build failed or timed out"
        else:
            record["run"] = execute(executable, spec, method["seed"], 1, parameters["variant"],
                                     method["runtime_timeout_seconds"], started, expected)
            if "failure" in record["run"]:
                record["failure"] = record["run"]["failure"]
            else:
                record["executable_bytes"] = executable.stat().st_size
                # Keep this baseline binary intact while edit cases overwrite their output.
                binary = work / "baseline.exe"
                shutil.copy2(executable, binary)
                binaries[profile] = binary
                if profile == "iteration":
                    baseline = {"objects": objects, "variant": parameters["variant"]}
        checkpoint()
        print(f"{spec['name']} cold {profile}: {record.get('failure', 'ok')}", flush=True)
    if baseline:
        warm_cases(compiler, directory / "iteration/source", directory / "iteration", spec, baseline, method, checkpoint)
    else:
        report["warm_unavailable"] = "iteration baseline did not build and pass its oracle"
        checkpoint()
    variants = [(parameters["variant"], parameters["rounds"])]
    if "dispatch_rounds" in parameters:
        variants += [(variant, parameters["dispatch_rounds"]) for variant in range(4)]
    for sample in range(method["runtime_samples"]):
        profiles = ["iteration", "shipping"] if sample % 2 == 0 else ["shipping", "iteration"]
        for variant, rounds in variants:
            for profile in profiles:
                if profile not in binaries:
                    continue
                record = execute(binaries[profile], spec, method["seed"], rounds, variant, method["runtime_timeout_seconds"])
                record.update(profile=profile, variant=variant, sample=sample, rounds=rounds)
                report["runtime"].append(record)
                checkpoint()
    report["runtime_unavailable_profiles"] = [p for p in ["iteration", "shipping"] if p not in binaries]
    report["warm_summary"] = run.summarize(report["warm"])
    checkpoint()
    return report


def evaluate(frozen, reports):
    evaluation = {"workloads": {}}
    ratios = []
    for name, report in reports.items():
        selected = frozen["workloads"][name]
        private = [r for r in report["warm"] if r["scenario"] == "private"]
        build_pass = len(private) == frozen["method"]["build_samples"] and all(
            "failure" not in r and r["edit_to_launch_seconds"] < frozen["method"]["private_edit_budget_seconds"] for r in private)
        item = {"private_edit_pass": build_pass, "private_edit_available": bool(private), "runtime": {}}
        item["correctness_pass"] = all("failure" not in r for r in report["cold"].values()) and all(
            "failure" not in r for r in report["warm"] + report["runtime"])
        for variant in {selected["parameters"]["variant"], *([0, 1, 2, 3] if name == "containers" else [])}:
            values = {}
            for profile in ["iteration", "shipping"]:
                samples = [r for r in report["runtime"] if r["variant"] == variant and r["profile"] == profile]
                if len(samples) == frozen["method"]["runtime_samples"] and all("failure" not in r for r in samples):
                    times = [r["observation"]["runtime_seconds"] for r in samples]
                    values[profile] = {"median": statistics.median(times), "min": min(times), "max": max(times)}
            ratio = values["iteration"]["median"] / values["shipping"]["median"] if len(values) == 2 and values["shipping"]["median"] > 0 else None
            item["runtime"][str(variant)] = {"profiles": values, "ratio": ratio, "pass": ratio is not None and ratio <= frozen["method"]["runtime_ratio_budget"]}
            if variant == selected["parameters"]["variant"]:
                ratios.append((ratio, selected["weight"]))
        evaluation["workloads"][name] = item
    evaluation["aggregate_runtime_ratio"] = math.exp(sum(math.log(r) * w for r, w in ratios)) if len(ratios) == len(frozen["workloads"]) and all(r is not None and r > 0 for r, _ in ratios) else None
    evaluation["accepted"] = len(reports) == len(frozen["workloads"]) and all(
        item["correctness_pass"] and item["private_edit_pass"] and item["runtime"][str(frozen["workloads"][name]["parameters"]["variant"])]["pass"]
        for name, item in evaluation["workloads"].items())
    return evaluation


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--compiler", type=Path, required=True)
    cli.add_argument("--root", type=Path, required=True)
    cli.add_argument("--manifest", type=Path, required=True)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--notes", required=True)
    args = cli.parse_args()
    frozen = json.loads(args.manifest.read_text())
    compiler, root, output = args.compiler.resolve(), args.root.resolve(), args.output.resolve()
    corpus.verify(frozen, root, compiler)
    output.mkdir(parents=True, exist_ok=False)
    report = {"frozen": frozen, "manifest_sha256": run.digest(args.manifest),
              "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
              "environment": run.environment(compiler, args.notes), "workloads": {}}
    save(output / "report.json", report)
    for name, workload in frozen["workloads"].items():
        report["workloads"][name] = measure_workload(compiler, root / name, output / name, workload["parameters"], frozen["method"])
        report["evaluation"] = evaluate(frozen, report["workloads"])
        save(output / "report.json", report)
    raise SystemExit(int(not report["evaluation"]["accepted"]))

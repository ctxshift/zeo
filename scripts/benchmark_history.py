"""Keep immutable benchmark reports and append comparable timing observations."""
import argparse
from collections import defaultdict
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import statistics
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "benchmarks"))
import report_paths

DEFAULT_HISTORY = ROOT / "benchmarks/history.jsonl"


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def environment_key(environment):
    raw_host = environment.get("host", {})
    try:
        host = json.loads(raw_host["stdout"]) if "stdout" in raw_host else raw_host
    except (ValueError, TypeError):
        host = {}
    if not isinstance(host, dict):
        host = {}
    # Unix metadata commands include volatile duration fields; retain their output only.
    cpu = host.get("cpu")
    disks = host.get("disks")
    if isinstance(cpu, dict) and "stdout" in cpu:
        cpu = cpu["stdout"]
    if isinstance(disks, dict) and "stdout" in disks:
        disks = disks["stdout"]
    ram = host.get("ram")
    if isinstance(ram, str):
        ram = next((line for line in ram.splitlines() if line.startswith("MemTotal:")), None)
    version = environment.get("native_version", {})
    return {
        "platform": environment.get("platform"), "machine": environment.get("machine"),
        "logical_cpus": environment.get("logical_cpus"), "cpu": cpu,
        "ram": ram, "power": str(host.get("power", "unknown")).strip(),
        "disks": disks, "cc": environment.get("cc"),
        "native_version": [version.get("stdout", "").strip(), version.get("stderr", "").strip()],
        "native_environment": environment.get("environment"),
    }


def prime_compiler_relationship(report):
    prime = report.get("prime_compiler")
    measured_hash = report.get("environment", {}).get("compiler_sha256")
    if prime is None:
        return "same"
    if not isinstance(prime, dict) or not prime.get("sha256") or not measured_hash:
        return "unknown"
    return "same" if prime["sha256"] == measured_hash else "distinct"


def relationship_key(base, relationship):
    if relationship == "same":
        return base
    return digest({"comparison_key": base, "prime_compiler_relationship": relationship})


def observations(report, context=None):
    """Normalize acceptance.py and run.py reports without dropping failed samples."""
    environment = environment_key(report.get("environment", {}))
    prime_relationship = prime_compiler_relationship(report)
    rows = []

    def add(workload, identity, profile, scenario, metric, records):
        samples = []
        for seconds, failure, pointer in records:
            if seconds is not None and (not isinstance(seconds, (float, int)) or not math.isfinite(seconds) or seconds < 0):
                raise ValueError(f"invalid timing at {pointer}")
            samples.append({"seconds": seconds, "failure": failure, "pointer": pointer})
        if not samples:
            return
        comparable = {"environment": environment, "workload": identity,
                      "profile": profile, "scenario": scenario, "metric": metric}
        row = {"comparison_key": relationship_key(digest(comparable), prime_relationship),
               "workload": workload, "profile": profile, "scenario": scenario,
               "metric": metric, "samples": samples}
        if prime_relationship != "same":
            row["prime_compiler_relationship"] = prime_relationship
        rows.append(row)

    if "frozen" in report:
        frozen = report["frozen"]
        for name, data in report.get("workloads", {}).items():
            selected = frozen["workloads"][name]
            identity = {"source": selected["scale"]["sha256"],
                        "auxiliary": selected["auxiliary_sha256"],
                        "fixture": selected["fixture_sha256"],
                        "harness": frozen["input_sha256"],
                        "parameters": selected["parameters"],
                        "runtime_checks": frozen["method"]["runtime_checks"],
                        "seed": frozen["method"]["seed"],
                        "build_timeout": frozen["method"]["build_timeout_seconds"],
                        "runtime_timeout": frozen["method"]["runtime_timeout_seconds"]}
            for profile, cold in data.get("cold", {}).items():
                build = cold.get("build", {})
                failure = cold.get("failure") or ("build did not succeed" if build.get("exit") != 0 else None)
                add(name, identity, profile, "cold", "compiler_seconds", [
                    (build.get("seconds"), failure, f"/workloads/{name}/cold/{profile}")])
            warm = defaultdict(list)
            for index, sample in enumerate(data.get("warm", [])):
                metric = "diagnostic_seconds" if "expected_error" in sample else "edit_to_launch_seconds"
                failure = sample.get("failure")
                seconds = sample.get(metric)
                warm[(sample["profile"], sample["scenario"], metric)].append(
                    (seconds, failure or ("timing unavailable" if seconds is None else None), f"/workloads/{name}/warm/{index}"))
            for (profile, scenario, metric), samples in warm.items():
                add(name, identity, profile, scenario, metric, samples)
            runtime = defaultdict(list)
            for index, sample in enumerate(data.get("runtime", [])):
                seconds = sample.get("observation", {}).get("runtime_seconds")
                runtime[(sample["profile"], sample["variant"], sample["rounds"])].append(
                    (seconds, sample.get("failure") or ("timing unavailable" if seconds is None else None), f"/workloads/{name}/runtime/{index}"))
            for (profile, variant, rounds), samples in runtime.items():
                add(name, dict(identity, variant=variant, rounds=rounds), profile,
                    f"runtime variant {variant}", "runtime_seconds", samples)
    elif "records" in report and "scale" in report:
        identity = {"source": {k.replace("\\", "/"): v for k, v in report["scale"]["sha256"].items()},
                    "method": report.get("method"), "fixture": report.get("fixture"),
                    "compiler_timings": report.get("compiler_timings", "on"),
                    "variant": report.get("variant", 0),
                    "inputs": context or {"unverified_historical_inputs": digest(report)}}
        groups = defaultdict(list)
        for index, sample in enumerate(report["records"]):
            metric = "diagnostic_seconds" if "expected_error" in sample else "edit_to_launch_seconds"
            seconds = sample.get(metric)
            groups[(sample["profile"], sample["scenario"], metric)].append(
                (seconds, sample.get("failure") or ("timing unavailable" if seconds is None else None), f"/records/{index}"))
        for (profile, scenario, metric), samples in groups.items():
            name = (context or {}).get("name", f"build fixture ({report['scale'].get('files', '?')} files)")
            add(name, identity, profile, scenario, metric, samples)
    else:
        raise ValueError("expected an acceptance.py or run.py report")
    return rows


def load_history(history):
    if not history.exists():
        return []
    return [json.loads(line) for line in history.read_text(encoding="utf-8").splitlines() if line.strip()]


def rekey_observations(observations, relationship):
    result = []
    for observation in observations:
        if observation.get("prime_compiler_relationship") == relationship:
            result.append(observation)
            continue
        updated = dict(observation)
        updated["comparison_key"] = relationship_key(
            observation["comparison_key"], relationship)
        updated["prime_compiler_relationship"] = relationship
        result.append(updated)
    return result


def current_observations(run, history):
    """Reindex an immutable report with current comparison-identity rules."""
    try:
        data = (history.parent / run["report"]).read_bytes()
        if hashlib.sha256(data).hexdigest() != run["report_sha256"]:
            return rekey_observations(run["observations"], "unverified")
        relationship = prime_compiler_relationship(json.loads(data))
        if relationship == "same":
            return run["observations"]
        return rekey_observations(run["observations"], relationship)
    except (OSError, ValueError, KeyError, TypeError):
        return rekey_observations(run["observations"], "unverified")


@contextmanager
def locked(history):
    # The OS releases this lock on process death. Keep the lock inode to avoid races.
    path = history.with_suffix(history.suffix + ".lock")
    with path.open("a+b") as stream:
        if stream.tell() == 0:
            stream.write(b"\0")
            stream.flush()
        stream.seek(0)
        if os.name == "nt":
            import msvcrt
            msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            yield
        finally:
            stream.seek(0)
            if os.name == "nt":
                msvcrt.locking(stream.fileno(), msvcrt.LK_UNLCK, 1)
            else:
                fcntl.flock(stream.fileno(), fcntl.LOCK_UN)


def publish(path, data):
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".history-", suffix=".tmp", delete=False) as stream:
            temporary = Path(stream.name)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def record(report_path, history=DEFAULT_HISTORY, label=None, compiler_revision=None, checkout_revision=None, partial=False, context=None):
    data = report_path.read_bytes()
    report = json.loads(data)
    portable_report = report_paths.portable(report)
    if portable_report != report:
        data = (json.dumps(portable_report, indent=2) + "\n").encode()
        report = portable_report
    context = report_paths.portable(context)
    report_hash = hashlib.sha256(data).hexdigest()
    rows = observations(report, context)
    if "frozen" in report and not partial:
        if set(report.get("workloads", {})) != set(report["frozen"]["workloads"]):
            raise ValueError("incomplete corpus report: use --partial to preserve an interrupted run explicitly")
    history.parent.mkdir(parents=True, exist_ok=True)
    with locked(history):
        existing = load_history(history)
        if any(row["report_sha256"] == report_hash for row in existing):
            return False
        archive = history.parent / "reports" / f"{report_hash}.json"
        archive.parent.mkdir(parents=True, exist_ok=True)
        if archive.exists():
            if archive.read_bytes() != data:
                raise ValueError("archived report content does not match its hash")
        else:
            publish(archive, data)
        environment = report.get("environment", {})
        entry = {"schema": 1, "recorded_utc": datetime.now(timezone.utc).isoformat(),
                 "measured_utc": report.get("started_utc"), "label": label or report_path.stem,
                 "report": archive.relative_to(history.parent).as_posix(),
                 "report_sha256": report_hash, "partial": partial,
                 "compiler_sha256": environment.get("compiler_sha256", report.get("frozen", {}).get("compiler_sha256")),
                 "compiler_revision": compiler_revision, "checkout_revision": checkout_revision,
                 "notes": environment.get("notes"), "input_context": context, "observations": rows}
        previous = history.read_bytes() if history.exists() else b""
        appended = (json.dumps(report_paths.portable(entry), separators=(",", ":"), ensure_ascii=False) + "\n").encode()
        # Logical append, atomically published: an interrupted write cannot truncate old evidence.
        publish(history, previous + appended)
    return True


def render(history=DEFAULT_HISTORY, output=None):
    output = output or history.with_suffix(".md")
    groups = defaultdict(list)
    for run in load_history(history):
        for observation in current_observations(run, history):
            groups[observation["comparison_key"]].append((run, observation))
    lines = ["# Benchmark history", "", "Generated from the append-only [history](history.jsonl). Every report is retained by content hash.",
             "Samples with errors or missing results remain recorded; failed elapsed times are not successful-build timings.",
             "Series separate workload inputs, harness, native environment, profile and measurement type. Compiler revisions may change within a series.",
             "Deltas compare successful medians with the previous comparable run. These samples do not establish statistical confidence.", ""]
    for key, series in sorted(groups.items(), key=lambda item: (item[1][0][1]["workload"], item[1][0][1]["profile"], item[1][0][1]["scenario"], item[0])):
        series.sort(key=lambda row: row[0]["measured_utc"] or row[0]["recorded_utc"])
        first = series[0][1]
        lines += [f"## {first['workload']} / {first['profile']} / {first['scenario']}", "",
                  f"Metric: `{first['metric']}`. Comparable series: `{key[:12]}`.", "",
                  "| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |",
                  "| --- | --- | --- | ---: | ---: | ---: | ---: |"]
        previous = None
        for run, observation in series:
            values = [sample["seconds"] for sample in observation["samples"] if sample["failure"] is None and sample["seconds"] is not None]
            median = statistics.median(values) if values else None
            delta = f"{(median / previous - 1) * 100:+.1f}%" if median is not None and previous else "—"
            label = run["label"].replace("|", "\\|").replace("\n", " ").replace("[", "\\[").replace("]", "\\]")
            label += " (partial run)" if run["partial"] else ""
            revision = (run["compiler_revision"] or "unknown")[:12]
            measured = run["measured_utc"] or "unknown"
            report_path = history.parent / run["report"]
            run_cell = f"[{label}]({run['report']})" if report_path.exists() else f"{label} (`{run['report_sha256'][:12]}`)"
            lines.append(f"| {measured} | {run_cell} | {revision} | {len(values)} / {len(observation['samples'])} | "
                         + (f"{median:.4f} | {min(values):.4f}–{max(values):.4f}" if values else "unavailable | unavailable") + f" | {delta} |")
            if median is not None:
                previous = median
        lines.append("")
    output.write_text("\n".join(lines), encoding="utf-8")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--history", type=Path, default=DEFAULT_HISTORY)
    commands = cli.add_subparsers(dest="command", required=True)
    add = commands.add_parser("record")
    add.add_argument("report", type=Path)
    add.add_argument("--label")
    add.add_argument("--compiler-revision")
    add.add_argument("--partial", action="store_true")
    commands.add_parser("render")
    args = cli.parse_args()
    if args.command == "record":
        added = record(args.report, args.history, args.label, args.compiler_revision, partial=args.partial)
        print("Recorded benchmark report" if added else "Report already recorded")
    render(args.history)


if __name__ == "__main__":
    main()

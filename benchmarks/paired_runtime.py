"""Alternate already built workload binaries to expose runtime drift."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
import report_paths
import os
from pathlib import Path
import statistics
import subprocess

import runtime


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--iteration", type=Path, required=True)
    parser.add_argument("--shipping", type=Path, required=True)
    parser.add_argument("--rounds", type=int, required=True)
    parser.add_argument("--variant", type=int, default=0)
    parser.add_argument("--pairs", type=int, default=15)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--notes", required=True)
    args = parser.parse_args()
    if args.pairs < 1 or args.rounds < 1 or args.output.exists():
        parser.error("pairs and rounds must be positive and output must be new")
    fixture = args.fixture.resolve()
    binaries = {name: path.resolve() for name, path in
                (("iteration", args.iteration), ("shipping", args.shipping))}
    spec = json.loads((fixture / "fixture.json").read_text())
    expected = runtime.oracle(spec, 7, args.rounds, args.variant)
    sources = sorted(fixture.rglob("*.zeo"))
    source_bytes = "".join(
        f"{path.relative_to(fixture).as_posix()} {digest(path)}\n" for path in sources
    ).encode()
    environment = dict(os.environ, ZEO_BENCH_SEED="7",
                       ZEO_BENCH_ROUNDS=str(args.rounds),
                       ZEO_BENCH_VARIANT=str(args.variant),
                       ZEO_BENCH_EXPECTED=str(expected))
    report = {
        "measured_utc": datetime.now(timezone.utc).isoformat(),
        "notes": args.notes,
        "fixture": str(fixture),
        "source_tree_sha256": hashlib.sha256(source_bytes).hexdigest(),
        "source_files": len(sources),
        "binaries": {name: {"path": str(path), "sha256": digest(path)}
                     for name, path in binaries.items()},
        "rounds": args.rounds, "variant": args.variant, "seed": 7,
        "expected_checksum": expected, "pairs": [],
    }
    for index in range(args.pairs):
        order = ("iteration", "shipping") if index % 2 == 0 else ("shipping", "iteration")
        pair = {"order": list(order)}
        for name in order:
            result = subprocess.run([str(binaries[name])], env=environment,
                                    capture_output=True, text=True, check=False)
            if result.returncode != 42:
                raise SystemExit(f"{name} run {index} exited {result.returncode}: {result.stderr}")
            observation = json.loads(result.stdout)
            if observation["checksum"] != expected:
                raise SystemExit(f"{name} run {index} failed checksum oracle")
            pair[name] = observation["runtime_seconds"]
        report["pairs"].append(pair)
    report["median_seconds"] = {
        name: statistics.median(pair[name] for pair in report["pairs"])
        for name in binaries
    }
    report["ratio"] = (report["median_seconds"]["iteration"] /
                       report["median_seconds"]["shipping"])
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(report_paths.dumps(report) + "\n")
    print(spec["name"], report["median_seconds"], "ratio", round(report["ratio"], 4))


if __name__ == "__main__":
    main()

"""Freeze or verify the generated acceptance corpus before measuring it."""
import argparse
import json
from pathlib import Path
import time

import generate
import run

WORKLOADS = {
    "parser": {"modules": 254, "size": 16, "rounds": 10000, "variant": 0},
    "containers": {"modules": 80, "size": 16, "rounds": 1000, "variant": 4, "dispatch_rounds": 1000000},
    "services": {"modules": 100, "size": 1024, "rounds": 20, "variant": 0},
    "vm": {"modules": 150, "size": 48, "rounds": 1000, "variant": 0},
}


def auxiliary_inputs(fixture):
    return {path.relative_to(fixture).as_posix(): run.digest(path)
            for path in sorted(fixture.rglob("*")) if path.is_file() and path.suffix != ".zeo"}


def materialize(root):
    root.mkdir(parents=True, exist_ok=False)
    result = {}
    for name, parameters in WORKLOADS.items():
        fixture = root / name
        spec = generate.generate(name, fixture, parameters["modules"], parameters["size"])
        result[name] = {"parameters": parameters, "weight": 0.25, "scale": run.source_scale(fixture),
                        "fixture_sha256": run.digest(fixture / "fixture.json"),
                        "auxiliary_sha256": auxiliary_inputs(fixture),
                        "handwritten_template_lines": sum(len((run.ROOT / path).read_text().splitlines())
                                                          for path in spec["handwritten_templates"])}
    return result


def inputs():
    return {path.name if path.parent == run.ROOT else "templates/" + path.name: run.digest(path)
            for path in sorted([*run.ROOT.glob("*.py"), *run.ROOT.glob("*.c"), *run.ROOT.glob("*.h"),
                                *run.ROOT.glob("templates/*.zeo")])}


def freeze(root, compiler):
    workloads = materialize(root)
    return {"schema": 1, "frozen_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "compiler_sha256": run.digest(compiler), "input_sha256": inputs(), "workloads": workloads,
            "aggregate": {"files": sum(w["scale"]["files"] for w in workloads.values()),
                          "generated_zeo_lines": sum(w["scale"]["lines"] for w in workloads.values())},
            "method": {"seed": 7, "build_samples": 3, "runtime_samples": 5, "build_timeout_seconds": 120,
                       "runtime_timeout_seconds": 60, "profiles": ["debug", "iteration", "shipping"],
                       "runtime_checks": "on", "private_edit_budget_seconds": 2,
                       "runtime_ratio_budget": 1.05,
                       "private_acceptance": "every measured sample of every workload must launch in under 2 seconds",
                       "runtime_acceptance": "each workload median iteration/shipping ratio must be <=1.05; aggregate is weighted geometric mean, never substitutes for per-workload checks",
                       "missing_data": "unavailable, never imputed or treated as passing",
                       "statistics": "one cold build per profile; three independent baseline-cache edit samples; five runtime samples, median and min/max; no confidence or population claim"}}


def verify(frozen, root, compiler):
    if frozen["compiler_sha256"] != run.digest(compiler) or frozen["input_sha256"] != inputs():
        raise ValueError("compiler or benchmark implementation differs from frozen inputs")
    for name, workload in frozen["workloads"].items():
        fixture = root / name
        if run.source_scale(fixture) != workload["scale"] or run.digest(fixture / "fixture.json") != workload["fixture_sha256"]:
            raise ValueError(f"frozen source changed: {name}")
        if auxiliary_inputs(fixture) != workload["auxiliary_sha256"]:
            raise ValueError(f"frozen auxiliary source changed: {name}")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--root", type=Path, required=True)
    cli.add_argument("--compiler", type=Path, required=True)
    cli.add_argument("--manifest", type=Path, required=True)
    cli.add_argument("--verify", action="store_true")
    args = cli.parse_args()
    if args.verify:
        frozen = json.loads(args.manifest.read_text())
        verify(frozen, args.root, args.compiler)
    else:
        if args.manifest.exists():
            cli.error("manifest already exists")
        frozen = freeze(args.root, args.compiler)
        args.manifest.write_text(json.dumps(frozen, indent=2) + "\n", encoding="utf-8")
        print(frozen["aggregate"])

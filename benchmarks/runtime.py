"""Build workloads and verify timed checksums against independent Python oracles."""
import argparse
import json
import os
from pathlib import Path
import statistics

import run


def signed(value):
    return (value + 2**31) % 2**32 - 2**31


def oracle(spec, seed, rounds):
    if spec["name"] == "parser":
        base = sum((module * 17 + index * 13) % 65536
                   for module in range(spec["modules"]) for index in range(spec["size"]))
        digits = sum((seed + index) % 10 for index in range(rounds))
        return signed(base * rounds + spec["modules"] * digits)
    raise ValueError("unknown workload oracle")


def native_object(directory, profile, timeout=300):
    output = directory / "native.obj"
    compiler = os.environ.get("CC", "cl" if os.name == "nt" else "cc")
    if Path(compiler).stem.lower() in {"cl", "clang-cl"}:
        flags = ["/nologo", "/std:c11", "/O2", "/fp:strict", "/c"]
        if profile == "shipping":
            flags.append("/GL")
        args = [compiler, *flags, str(run.ROOT / "native.c"), f"/Fo{output}"]
    else:
        flags = ["-std=c11", "-O2", "-fno-fast-math", "-ffp-contract=off", "-c"]
        if profile == "shipping":
            flags.append("-flto")
        args = [compiler, *flags, str(run.ROOT / "native.c"), "-o", str(output)]
    result = run.command(args, timeout)
    result["command"] = args
    return output, result


def measure(compiler, fixture, output, profiles, samples, rounds, seed, timeout):
    spec = json.loads((fixture / "fixture.json").read_text(encoding="utf-8"))
    expected = oracle(spec, seed, rounds)
    report = {"fixture": spec, "scale": run.source_scale(fixture), "seed": seed,
              "rounds": rounds, "expected": expected, "native_sha256": run.digest(run.ROOT / "native.c"),
              "profiles": {}}
    for profile in profiles:
        directory = output / profile
        directory.mkdir(parents=True)
        native, native_build = native_object(directory, profile, timeout)
        if native_build["exit"] != 0:
            report["profiles"][profile] = {"native_build": native_build, "runs": [],
                                            "failure": "native helper build failed or timed out"}
            continue
        executable = directory / "app.exe"
        built = run.build(compiler, fixture, executable, directory / "cache", profile, timeout, [native])
        result = {"native_build": native_build, "build": built, "runs": []}
        report["profiles"][profile] = result
        if built["exit"] != 0:
            result["failure"] = "build failed or timed out"
            continue
        result["executable_bytes"] = executable.stat().st_size
        environment = dict(os.environ, ZEO_BENCH_SEED=str(seed), ZEO_BENCH_ROUNDS=str(rounds),
                           ZEO_BENCH_EXPECTED=str(expected))
        for sample in range(samples):
            record = run.command([str(executable)], timeout, env=environment)
            if record["exit"] != 42:
                result["failure"] = "runtime oracle failed"
            else:
                record["observation"] = json.loads(record["stdout"])
                if record["observation"]["checksum"] != expected:
                    result["failure"] = "checksum mismatch"
            result["runs"].append(record)
        times = [record["observation"]["runtime_seconds"] for record in result["runs"] if "observation" in record]
        result["median_seconds"] = statistics.median(times) if times else None
        print(f"{spec['name']} {profile}: {result.get('failure', result['median_seconds'])}", flush=True)
    return report


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--compiler", type=Path, required=True)
    cli.add_argument("--fixture", type=Path, required=True)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--rounds", type=int, default=10000)
    cli.add_argument("--seed", type=int, default=7)
    cli.add_argument("--samples", type=int, default=3)
    cli.add_argument("--profiles", nargs="+", default=["iteration", "shipping"])
    cli.add_argument("--timeout", type=int, default=300)
    cli.add_argument("--notes", required=True)
    args = cli.parse_args()
    if not 0 <= args.seed <= 1000 or not 1 <= args.rounds <= 100000000 or args.samples < 1:
        cli.error("invalid seed, rounds, or sample count")
    args.output.mkdir(parents=True, exist_ok=False)
    report = {"environment": run.environment(args.compiler.resolve(), args.notes)}
    report.update(measure(args.compiler.resolve(), args.fixture.resolve(), args.output.resolve(),
                          args.profiles, args.samples, args.rounds, args.seed, args.timeout))
    (args.output / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    return int(any("failure" in item for item in report["profiles"].values()))


if __name__ == "__main__":
    raise SystemExit(main())

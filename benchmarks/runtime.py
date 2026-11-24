"""Build workloads and verify timed checksums against independent Python oracles."""
import argparse
import json
import report_paths
import os
from pathlib import Path
import statistics

import run


def signed(value):
    return (value + 2**31) % 2**32 - 2**31


def oracle(spec, seed, rounds, variant=0):
    if spec["name"] == "vm":
        # Evaluate the specified programs algebraically, independently of bytecode dispatch.
        coefficients = []
        for module in range(spec["modules"]):
            multiplier, offset = 1, module % 127
            for step in range(spec["size"]):
                factor, constant = 3 + 2 * ((module + step) % 7), 1 + (module * 7 + step * 3) % 97
                multiplier = multiplier * factor % 2**32
                offset = (offset * factor + constant) % 2**32
            coefficients.append((multiplier, offset))
        cycle = [sum(a * value + b for a, b in coefficients) for value in range(1000)]
        return signed(sum(cycle) * (rounds // 1000) + sum(cycle[(seed + i) % 1000] for i in range(rounds % 1000)))
    if spec["name"] == "services":
        # Compose the affine generator independently instead of executing Zeo's loop.
        multiplier, offset = 1, 0
        for _ in range(spec["size"]):
            multiplier = multiplier * 1664525 % 2**32
            offset = (offset * 1664525 + 1013904223) % 2**32
        def request(value, module):
            cpu = sum((multiplier * (value + module + worker) + offset) % 2**32 for worker in range(2))
            return value + module + value % 2 + 181 + value % 10 + cpu
        cycle = [sum(request(value, module) for module in range(spec["modules"])) for value in range(1000)]
        return signed(sum(cycle) * (rounds // 1000) + sum(cycle[(seed + i) % 1000] for i in range(rounds % 1000)))
    if spec["name"] == "parser":
        base = sum((module * 17 + index * 13) % 65536
                   for module in range(spec["modules"]) for index in range(spec["size"]))
        digits = sum((seed + index) % 10 for index in range(rounds))
        return signed(base * rounds + spec["modules"] * digits)
    if spec["name"] == "containers":
        if variant != 4:
            cycle = [sum(value + module + value % 2 for module in range(spec["modules"])) for value in range(1000)]
        else:
            def packet(value, module):
                result = 0
                for field in range(spec["size"]):
                    for byte in (value % 1000 + module + field).to_bytes(4, "little"):
                        result = signed(result * 31 + byte)
                return result
            cycle = [sum(packet(value, module) + packet(value + 1, module) for module in range(spec["modules"])) for value in range(1000)]
        return signed(sum(cycle) * (rounds // 1000) + sum(cycle[(seed + i) % 1000] for i in range(rounds % 1000)))
    raise ValueError("unknown workload oracle")


def native_object(directory, profile, timeout=300, fixture=None):
    compiler = os.environ.get("CC", "cl" if os.name == "nt" else "cc")
    compiler_stem = Path(compiler).stem.lower()
    if compiler_stem in {"cl", "clang-cl"}:
        flags = ["/nologo", "/std:c11", "/O2", "/fp:strict", "/c"]
        ext = "obj"
        if profile == "shipping":
            flags.append("/GL")
    else:
        flags = ["-std=c11", "-O2", "-fno-fast-math", "-ffp-contract=off", "-c"]
        ext = "o"
        if profile == "shipping":
            flags.append("-flto")
    sources = [run.ROOT / "native.c", run.ROOT / "manual.c"]
    if fixture and (fixture / "baseline.c").exists():
        sources.append(fixture / "baseline.c")
    objects, commands = [], []
    for index, source in enumerate(sources):
        output = directory / f"native{index}.{ext}"
        if compiler_stem in {"cl", "clang-cl"}:
            args = [compiler, *flags, f"/I{run.ROOT}", str(source), f"/Fo{output}"]
        else:
            args = [compiler, *flags, "-I", str(run.ROOT), str(source), "-o", str(output)]
        result = run.command(args, timeout)
        result["command"] = args
        result["source_sha256"] = run.digest(source)
        commands.append(result)
        if result["exit"] != 0:
            return objects, {"exit": result["exit"], "commands": commands}
        objects.append(output)
    return objects, {"exit": 0, "commands": commands}


def measure(compiler, fixture, output, profiles, samples, rounds, seed, timeout, variants=None):
    spec = json.loads((fixture / "fixture.json").read_text(encoding="utf-8"))
    variants = variants or [0]
    expected = {str(variant): oracle(spec, seed, rounds, variant) for variant in variants}
    report = {"fixture": spec, "scale": run.source_scale(fixture), "seed": seed,
              "rounds": rounds, "expected": expected,
              "native_sha256": {name: run.digest(run.ROOT / name) for name in ["native.c", "manual.c", "manual.h"]},
              "profiles": {}}
    for profile in profiles:
        directory = output / profile
        directory.mkdir(parents=True)
        native, native_build = native_object(directory, profile, timeout, fixture)
        if native_build["exit"] != 0:
            report["profiles"][profile] = {"native_build": native_build, "runs": [],
                                            "failure": "native helper build failed or timed out"}
            continue
        executable = directory / "app.exe"
        built = run.build(compiler, fixture, executable, directory / "cache", profile, timeout, native)
        result = {"native_build": native_build, "build": built, "runs": []}
        report["profiles"][profile] = result
        if built["exit"] != 0:
            result["failure"] = "build failed or timed out"
            continue
        result["executable_bytes"] = executable.stat().st_size
        for sample in range(samples):
            for variant in variants:
                environment = dict(os.environ, ZEO_BENCH_SEED=str(seed), ZEO_BENCH_ROUNDS=str(rounds),
                                   ZEO_BENCH_VARIANT=str(variant), ZEO_BENCH_EXPECTED=str(expected[str(variant)]))
                record = run.command([str(executable)], timeout, env=environment)
                record["variant"] = variant
                if record["exit"] != 42:
                    result["failure"] = "runtime oracle failed"
                else:
                    record["observation"] = json.loads(record["stdout"])
                    if record["observation"]["checksum"] != expected[str(variant)]:
                        result["failure"] = "checksum mismatch"
                result["runs"].append(record)
        result["variant_medians"] = {}
        for variant in variants:
            times = [record["observation"]["runtime_seconds"] for record in result["runs"] if "observation" in record and record["variant"] == variant]
            result["variant_medians"][str(variant)] = statistics.median(times) if times else None
        result["median_seconds"] = result["variant_medians"][str(variants[0])]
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
    cli.add_argument("--variants", nargs="+", type=int, default=[0])
    cli.add_argument("--timeout", type=int, default=300)
    cli.add_argument("--notes", required=True)
    args = cli.parse_args()
    if not 0 <= args.seed <= 1000 or not 1 <= args.rounds <= 100000000 or args.samples < 1:
        cli.error("invalid seed, rounds, or sample count")
    args.output.mkdir(parents=True, exist_ok=False)
    report = {"environment": run.environment(args.compiler.resolve(), args.notes)}
    report.update(measure(args.compiler.resolve(), args.fixture.resolve(), args.output.resolve(),
                          args.profiles, args.samples, args.rounds, args.seed, args.timeout, args.variants))
    (args.output / "report.json").write_text(report_paths.dumps(report), encoding="utf-8")
    return int(any("failure" in item for item in report["profiles"].values()))


if __name__ == "__main__":
    raise SystemExit(main())

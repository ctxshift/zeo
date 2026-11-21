"""Compare clean builds and warmed Wasm calls for the two direct-emitter fixtures."""
import argparse
import json
import os
from pathlib import Path
import statistics

from run import command, digest

ROOT = Path(__file__).resolve().parents[1]
RUNNER = """
const fs = require("node:fs");
const [file, fixture] = process.argv.slice(1);
const moduleBytes = fs.readFileSync(file);
const compiled = new WebAssembly.Module(moduleBytes);
const {exports: api} = new WebAssembly.Instance(compiled, {env: {host_step: x => x ^ 42}});
const rounds = 1000000;
function run() {
    let sum = 0;
    if (fixture === "scalar") {
        for (let i = 0; i < rounds; ++i) sum += api.step(i & 1);
        if (sum !== rounds * 42.5) throw Error("scalar oracle failed");
    } else {
        for (let i = 0; i < rounds; ++i) sum += api.search(0, 6, i % 5);
        // First offsets of a, NUL, 0x80, b and missing z (returned as signed -1).
        if (sum !== (0 + 1 + 2 + 4 - 1) * rounds / 5) throw Error("scan oracle failed");
    }
}
run();
const start = process.hrtime.bigint();
run();
console.log(Number(process.hrtime.bigint() - start) / rounds);
"""


def checked(args, env=None):
    result = command(args, env=env)
    if result["exit"] != 0:
        raise RuntimeError(result["stderr"])
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--notes", required=True)
    parser.add_argument("--samples", type=int, default=5)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    args.output.mkdir(parents=True)
    records = []
    report = {"compiler_sha256": digest(args.compiler), "notes": args.notes,
              "node": checked(["node", "--version"])["stdout"].strip(), "samples": records}
    for fixture in ("scalar", "scan"):
        source = ROOT / "tests/fixtures" / f"direct_wasm_{fixture}.zeo"
        for sample in range(args.samples):
            order = ("c", "direct-wasm") if sample % 2 == 0 else ("direct-wasm", "c")
            for backend in order:
                work = args.output / fixture / str(sample) / backend
                work.mkdir(parents=True)
                artifact = work / "probe.wasm"
                env = os.environ.copy()
                if backend == "direct-wasm":
                    env["ZEO_WASM_TOOLCHAIN_DIR"] = str(work / "absent-sdk")
                    env["CC"] = str(work / "absent-compiler")
                build = checked([str(args.compiler), "build", str(source), "-o", str(artifact),
                                 "--kind", "shared-library", "--platform", "wasm32-freestanding",
                                 "--backend", backend, "--profile", "shipping", "--runtime-checks", "on"], env)
                runtime = checked(["node", "-e", RUNNER, str(artifact), fixture])
                records.append({"fixture": fixture, "backend": backend, "sample": sample,
                                "source_sha256": digest(source), "bytes": artifact.stat().st_size,
                                "build_ms": build["seconds"] * 1000, "ns_per_call": float(runtime["stdout"])})
                (args.output / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
        for backend in ("c", "direct-wasm"):
            rows = [r for r in records if r["fixture"] == fixture and r["backend"] == backend]
            medians = [statistics.median(r[k] for r in rows) for k in ("build_ms", "bytes", "ns_per_call")]
            print(f"{fixture} {backend}: {medians[0]:.2f} ms, {medians[1]:g} bytes, {medians[2]:.2f} ns/call")


if __name__ == "__main__":
    main()

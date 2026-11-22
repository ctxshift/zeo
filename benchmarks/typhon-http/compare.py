"""Measure matched WASI socket hosts against the same compiled Typhon module."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import platform
import re
import statistics
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("module", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=4)
    parser.add_argument(
        "--in-process", choices=["wasi", "wasi-dynamic"], default="wasi"
    )
    args = parser.parse_args()
    if args.pairs < 1 or args.output.exists():
        parser.error("choose a positive pair count and a fresh output directory")
    module = args.module.resolve(strict=True)
    driver = Path(__file__).with_name("driver.py")
    version = subprocess.check_output(["wasmtime", "--version"], text=True).strip()
    python_version = re.search(
        r"wasmtime==([0-9.]+)", driver.read_text(encoding="utf-8")
    )[1]
    if version.split()[:2] != ["wasmtime", python_version]:
        parser.error(
            f"put Wasmtime CLI {python_version} on PATH to match the embedded runtime"
        )
    args.output.mkdir(parents=True)
    samples = []
    backends = ["wasi-pipe", args.in_process]
    expected = {
        (path, mode, requests)
        for path in ("/plaintext", "/json")
        for mode, requests in (("serial", 8000), ("pipe-16", 32000))
    }
    for pair in range(args.pairs):
        order = backends if pair % 2 == 0 else reversed(backends)
        for backend in order:
            result = subprocess.check_output(
                ["uv", "run", "--script", driver, backend, module],
                text=True,
                timeout=300,
            )
            rows = [json.loads(line) for line in result.splitlines() if line.strip()]
            if (
                len(rows) != 4
                or {(r["path"], r["mode"], r["requests"]) for r in rows} != expected
            ):
                raise ValueError(f"incomplete HTTP benchmark for {backend}")
            samples.extend(dict(row, backend=backend, pair=pair + 1) for row in rows)
            (args.output / f"{pair + 1}-{backend}.json").write_text(
                json.dumps(rows, indent=2) + "\n", encoding="utf-8"
            )
    medians = []
    for path, mode, _ in sorted(expected):
        row = {"path": path, "mode": mode}
        for backend in backends:
            row[backend] = statistics.median(
                sample["rps"]
                for sample in samples
                if (sample["backend"], sample["path"], sample["mode"])
                == (backend, path, mode)
            )
        medians.append(row)
    report = dict(
        utc=datetime.now(timezone.utc).isoformat(),
        platform=platform.platform(),
        wasmtime_cli=version,
        module_sha256=hashlib.sha256(module.read_bytes()).hexdigest(),
        pairs=args.pairs,
        median_requests_per_second=medians,
    )
    (args.output / "summary.json").write_text(
        json.dumps(report, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(medians, indent=2))


if __name__ == "__main__":
    main()

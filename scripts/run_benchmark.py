"""Run a benchmark and preserve its report even when acceptance fails."""
from pathlib import Path
import argparse
import hashlib
import json
import subprocess
import sys

import benchmark_history


def input_context(args):
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--fixture", type=Path, default=benchmark_history.ROOT / "benchmarks/fixtures/build")
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--variant", type=int, default=0)
    parser.add_argument("--timings", choices=("on", "off"), default="on")
    options, _ = parser.parse_known_args(args)
    fixture = options.fixture
    benchmark = benchmark_history.ROOT / "benchmarks"
    def hashes(paths, root):
        return {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(paths) if p.is_file()}
    harness = [*benchmark.glob("*.py"), *benchmark.glob("*.c"), *benchmark.glob("*.h"), *benchmark.glob("templates/*.zeo")]
    return {"name": json.loads((fixture / "fixture.json").read_text(encoding="utf-8"))["name"],
            "fixture": hashes(fixture.rglob("*"), fixture), "harness": hashes(harness, benchmark),
            "timeout_seconds": options.timeout, "variant": options.variant,
            "compiler_timings": options.timings}


def main():
    args = sys.argv[1:]
    if "--direct-wasm" in args:
        args.remove("--direct-wasm")
        runner = benchmark_history.ROOT / "benchmarks/direct_wasm.py"
        return subprocess.run([sys.executable, str(runner), *args]).returncode
    if "--cpp-interop" in args:
        args.remove("--cpp-interop")
        runner = benchmark_history.ROOT / "benchmarks/cpp_interop.py"
        return subprocess.run([sys.executable, str(runner), *args]).returncode
    if "--game-loop" in args:
        args.remove("--game-loop")
        runner = benchmark_history.ROOT / "benchmarks/game_loop.py"
        return subprocess.run([sys.executable, str(runner), *args]).returncode
    if "--wasi-http-service" in args:
        args.remove("--wasi-http-service")
        runner = benchmark_history.ROOT / "benchmarks/wasi_http_service.py"
        return subprocess.run([sys.executable, str(runner), *args]).returncode
    if "--wasi-custom" in args:
        args.remove("--wasi-custom")
        runner = benchmark_history.ROOT / "benchmarks/wasi_custom.py"
        return subprocess.run([sys.executable, str(runner), *args]).returncode
    if "--wasi-command" in args:
        args.remove("--wasi-command")
        runner = benchmark_history.ROOT / "benchmarks/wasi_command.py"
        return subprocess.run([sys.executable, str(runner), *args]).returncode
    acceptance = bool(args and args[0] == "--acceptance")
    if acceptance:
        args = args[1:]
    output = None
    for index, argument in enumerate(args):
        if argument == "--output" and index + 1 < len(args):
            output = Path(args[index + 1])
        elif argument.startswith("--output="):
            output = Path(argument.split("=", 1)[1])
    revision = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True)
    revision = revision.stdout.strip() if revision.returncode == 0 else None
    runner = benchmark_history.ROOT / "benchmarks" / ("acceptance.py" if acceptance else "run.py")
    report = output / "report.json" if output else None
    existed = report is not None and report.exists()
    context = input_context(args) if not acceptance and report is not None and not existed else None
    interrupted = False
    try:
        result = subprocess.run([sys.executable, str(runner), *args])
        code = result.returncode
    except KeyboardInterrupt:
        interrupted = True
        code = 130
    if report is not None and report.exists() and not existed:
        data = json.loads(report.read_text(encoding="utf-8"))
        partial = interrupted or (acceptance and set(data.get("workloads", {})) != set(data["frozen"]["workloads"]))
        if context is not None:
            try:
                if context != input_context(args):
                    context = None
            except (OSError, ValueError, KeyError):
                context = None
            # Preserve the report, but do not compare changed or unavailable inputs.
        benchmark_history.record(report, label=output.name, checkout_revision=revision,
                                 partial=partial, context=context)
        benchmark_history.render()
        print("Benchmark report preserved in benchmarks/history.jsonl", flush=True)
    return code


if __name__ == "__main__":
    raise SystemExit(main())

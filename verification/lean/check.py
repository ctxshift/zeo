"""Compare the Lean semantics with checked native Zeo programs."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile


PACKAGE = Path(__file__).resolve().parent
ROOT = PACKAGE.parents[1]
FAILURES = {
    "integer overflow",
    "division by zero",
    "invalid shift count",
    "numeric conversion failed",
}
CHECKED = ["--profile", "iteration", "--runtime-checks", "on"]


def run(command, cwd, log, env=None):
    result = subprocess.run(
        command, cwd=cwd, env=env, capture_output=True, encoding="utf-8", errors="replace", timeout=120
    )
    log.write_text(
        f"{subprocess.list2cmdline(command)}\nexit {result.returncode}\n"
        f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}",
        encoding="utf-8",
    )
    return result


def require(result, exit_code, log):
    if result.returncode != exit_code:
        raise SystemExit(f"Expected exit {exit_code}, got {result.returncode}. See {log}")


def run_checked(zeo, scratch, fixture, name, body):
    source = scratch / f"{name}.zeo"
    text = fixture if body is None else f"{fixture}\nfn main() -> i32 {{\n{body}\n}}\n"
    source.write_text(text, encoding="utf-8")
    c = source.with_suffix(".c")
    log = scratch / f"{name}-emit.log"
    require(run([zeo, "emit-c", source, "-o", c, *CHECKED], scratch, log), 0, log)
    executable = source.with_suffix(".exe" if os.name == "nt" else ".bin")
    log = scratch / f"{name}-build.log"
    require(run([zeo, "build", source, "-o", executable, "--no-cache", *CHECKED], scratch, log), 0, log)
    log = scratch / f"{name}-run.log"
    return run([executable], scratch, log), log


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--zeo", required=True, type=Path)
    parser.add_argument("--exported", type=Path, help="directory containing generated comparison models")
    args = parser.parse_args()
    zeo = args.zeo.resolve(strict=True)
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    scratch = Path(tempfile.mkdtemp(prefix="lean-witnesses-", dir=target))
    print(f"Evidence directory {scratch}", flush=True)

    log = scratch / "lean-version.log"
    version = run(["lean", "--version"], PACKAGE, log)
    require(version, 0, log)
    pin = (PACKAGE / "lean-toolchain").read_text(encoding="utf-8").strip().split(":v")[1]
    if not version.stdout.startswith(f"Lean (version {pin},"):
        raise SystemExit(f"Expected Lean {pin}. See {log}")

    log = scratch / "lake-build.log"
    require(run(["lake", "build"], PACKAGE, log), 0, log)
    log = scratch / "laws.log"
    require(run(["lake", "env", "lean", "tests/Laws.lean"], PACKAGE, log), 0, log)
    log = scratch / "lean-witnesses.log"
    witnesses = PACKAGE / "tests/Witnesses.lean"
    if args.exported:
        exported = args.exported.resolve(strict=True)
        witnesses = exported / "Witnesses.lean"
        control_log = scratch / "lean-control.log"
        require(run(["lake", "env", "lean", exported / "Control.lean"], PACKAGE, control_log), 0, control_log)
        result, control_log = run_checked(
            zeo, scratch, (PACKAGE / "tests/export-control.zeo").read_text(encoding="utf-8"),
            "control", None,
        )
        require(result, 0, control_log)
        stress_log = scratch / "lean-stress.log"
        require(run(["lake", "env", "lean", exported / "Stress.lean"], PACKAGE, stress_log), 0, stress_log)
        result, stress_log = run_checked(
            zeo, scratch, (exported / "Stress.zeo").read_text(encoding="utf-8"), "stress", None,
        )
        require(result, 0, stress_log)
    lean = run(["lake", "env", "lean", "--run", witnesses], PACKAGE, log)
    require(lean, 0, log)
    cases = {}
    for line in lean.stdout.splitlines():
        name, output = line.split("\t")
        if name in cases or not (re.fullmatch(r"-?[0-9]+", output) or output in FAILURES):
            raise SystemExit(f"Malformed or duplicated Lean witness {line!r}. See {log}")
        cases[name] = output

    fixture = (PACKAGE / "tests/witnesses.zeo").read_text(encoding="utf-8")
    native_names = re.findall(r"^fn ([a-z0-9_]+)\(\) -> i128 \{", fixture, re.MULTILINE)
    if len(native_names) != len(cases) or cases.keys() != set(native_names):
        raise SystemExit("Native and Lean witness names differ")

    successes = [(name, value) for name, value in cases.items() if value not in FAILURES]
    if not 0 < len(successes) < 101:
        raise SystemExit("Success witnesses must fit in exit statuses 1 through 100")
    checks = "\n".join(
        f"    if {name}() != {value} {{ return {index}; }}"
        for index, (name, value) in enumerate(successes, start=1)
    )
    result, log = run_checked(zeo, scratch, fixture, "successes", checks + "\n    return 0;")
    if 1 <= result.returncode <= len(successes):
        name, expected = successes[result.returncode - 1]
        raise SystemExit(f"{name}: native value disagrees with Lean value {expected}. See {log}")
    require(result, 0, log)

    for name, reason in cases.items():
        if reason in FAILURES:
            result, log = run_checked(zeo, scratch, fixture, name, f"    _ = {name}();\n    return 0;")
            require(result, 101, log)
            if result.stderr.splitlines()[:1] != [f"Zeo panic: {reason}"]:
                raise SystemExit(f"{name}: expected native failure {reason!r}. See {log}")

    print(f"{len(cases)} witnesses agree ({len(successes)} values, {len(cases) - len(successes)} failures)")


if __name__ == "__main__":
    main()

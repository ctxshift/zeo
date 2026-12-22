#!/usr/bin/env python3
"""Compare emitted native C with a pinned Rust seed using native C toolchains."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess


ROOT = Path(__file__).resolve().parents[1]
IR = ROOT / "benchmarks/fixtures/checked-ir"
FIXTURES = ROOT / "benchmarks/fixtures/c-emission"


def run(out, label, argv, status=0, *, cwd=None, env=None, timeout=180):
    argv = [str(arg) for arg in argv]
    cwd = out if cwd is None else cwd
    result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, timeout=timeout, check=False)
    (out / f"{label}.stdout").write_bytes(result.stdout)
    (out / f"{label}.stderr").write_bytes(result.stderr)
    (out / f"{label}.json").write_text(
        json.dumps({
            "argv": argv, "cwd": str(cwd), "exit": result.returncode,
            "empty_path": env is not None and env.get("PATH") == "",
        }, indent=2),
        encoding="utf-8",
    )
    if (status is None and result.returncode == 0) or (status is not None and result.returncode != status):
        raise SystemExit(f"{label} exited {result.returncode}, expected {status}. See {out}")
    return result.stdout, result.stderr


def hashes(directory):
    return {
        path.name: hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(directory.iterdir())
    }


def payload_package(out, source, compiler, package_cache):
    for name in ("package.toml", "package.lock"):
        shutil.copy2(compiler / name, out / name)
    shutil.copytree(package_cache, out / ".zeo-packages")
    shutil.copytree(compiler / "src/native", out / "src/native")
    module = out / "src/driver"
    module.mkdir()
    shutil.copy2(source, module / "main.zeo")
    return ["package.toml", "--target", "zeo-dev", "--locked"]


def native_driver(cc, float_mode):
    includes = [ROOT / "compiler/src/native", ROOT / "src/codegen/runtime"]
    if os.name == "nt":
        fp = "/fp:fast" if float_mode == "fast" else "/fp:strict"
        return [cc, "/nologo", "/std:c17", fp, *(f"/I{path}" for path in includes)]
    if float_mode == "fast":
        fp = ["-ffast-math", "-fno-finite-math-only", "-ffp-contract=fast"]
    else:
        fp = ["-ffp-contract=off", "-frounding-math", "-fexcess-precision=standard"]
    return [cc, "-std=c17", *fp, *(f"-I{path}" for path in includes)]


def native_link_arguments(sources, executable):
    if os.name == "nt":
        return ["/O2", *sources, f"/Fo{executable.parent}/", f"/Fe{executable}"]
    return ["-O2", *sources, "-o", executable, "-lm"]


def compare(args, source, status=0, *, profile="debug", checks="on", float_mode="strict",
            package=False, abi=False, guard_probe=False, trap=None, seed_bad_initializer=False,
            divergent_operands=False, compact_statics=False, float_boundary=False):
    out = args.out / f"{source.stem}-{profile}-{checks}-{float_mode}"
    out.mkdir()
    if source.is_dir():
        shutil.copytree(source, out, dirs_exist_ok=True)
        compiler_args = ["package.toml", "--target", "app"]
    elif package:
        compiler_args = payload_package(out, source, args.compiler, args.package_cache)
    else:
        copied = out / source.name
        shutil.copy2(source, copied)
        compiler_args = [copied]
    native = [Path("src/native.c")] if (out / "src/native.c").is_file() else []

    flags = ["--profile", profile, "--runtime-checks", checks, "--float-mode", float_mode]
    for name in ("generated", "repeat"):
        (out / name).mkdir()
        run(out, f"emit-{name}", [
            args.candidate, "emit-c", compiler_args[0], name, *flags, *compiler_args[1:],
        ])
    first = hashes(out / "generated")
    if first != hashes(out / "repeat") or not {"zeo_entry.c", "zeo_program.h", "zeo_unit_0.c"} <= first.keys():
        raise SystemExit(f"Missing or nondeterministic generated files in {out}")
    (out / "generated.sha256.json").write_text(json.dumps(first, indent=2), encoding="utf-8")
    header = (out / "generated/zeo_program.h").read_text(encoding="utf-8")
    if f"#define ZDEV_CHECKS {int(checks == 'on')}\n" not in header:
        raise SystemExit(f"Wrong runtime check policy in {out}")
    if f"#define ZDEV_FLOAT_FAST {int(float_mode == 'fast')}\n" not in header:
        raise SystemExit(f"Wrong float policy in {out}")
    if compact_statics:
        entry = out / "generated/zeo_entry.c"
        if entry.stat().st_size > 4096 or " = {0};" not in entry.read_text(encoding="utf-8"):
            raise SystemExit(f"Unbounded zero static initializer in {entry}")

    seed_build = [args.seed, "build", *compiler_args, *flags, "--linker", "system", "-o", "seed.exe"]
    if seed_bad_initializer:
        # The pinned seed emits an empty C initializer after both branches return.
        run(out, "seed-emit", [args.seed, "emit-c", compiler_args[0], "-o", "seed.c", *flags])
        emitted = (out / "seed.c").read_text(encoding="utf-8")
        if not re.search(r"(?m)^int32_t zeo_v\d+ = ;$", emitted):
            raise SystemExit(f"Missing pinned seed initializer defect in {out}")
        _, stderr = run(out, "seed-build", seed_build, status=1)
        syntax_error = any(marker in stderr for marker in (
            b"error C2059", b"error: expected expression", b"error: expected primary-expression",
        ))
        if b"E9000" not in stderr or not syntax_error or (out / "seed.exe").exists():
            raise SystemExit(f"Wrong reference failure for diverging initializer in {out}")
        expected = (b"", b"")
    elif divergent_operands:
        run(out, "seed-emit", [args.seed, "emit-c", compiler_args[0], "-o", "seed-c",
                              *flags, *compiler_args[1:]])
        missing = any(re.search(r"(?m)^if \(\) \{$", unit.read_text(encoding="utf-8"))
                      for unit in (out / "seed-c").glob("*.c"))
        _, stderr = run(out, "seed-build", seed_build, status=1)
        syntax_error = b"error C2059" in stderr or b"error: expected expression" in stderr
        if not missing or not syntax_error or b"E9000" not in stderr or (out / "seed.exe").exists():
            raise SystemExit(f"Wrong reference failure for diverging operands in {out}")
        for name in first:
            if name.endswith(".c") and re.search(r"\bz[vp]0\b", (out / "generated" / name).read_text()):
                raise SystemExit(f"Absent temporary in {out / 'generated' / name}")
        expected = (b"", b"")
    else:
        run(out, "seed-build", seed_build)
        expected = run(out, "seed-run", [out / "seed.exe"], status)
    if trap and f"Zeo panic: {trap}".encode() not in expected[1]:
        raise SystemExit(f"Wrong reference trap in {out}")
    for index, cc in enumerate(args.cc):
        objects = out / f"native-{index}"
        objects.mkdir()
        sources = sorted(Path("generated") / name for name in first if name.endswith(".c"))
        executable = objects / "probe.exe"
        driver = native_driver(cc, float_mode)
        build = native_link_arguments([*sources, *native], executable)
        if guard_probe:
            preprocess = ["/EP"] if os.name == "nt" else ["-E", "-P"]
            preprocessed, _ = run(out, f"guards-{index}", [*driver, *preprocess, "generated/zeo_unit_0.c"])
            observed = (
                b"array index out of bounds" in preprocessed,
                b"zdev_number_check(zc" in preprocessed,
                b"= zdev_calculate(" in preprocessed,
            )
            if observed != (checks == "on", checks == "on", checks == "off"):
                raise SystemExit(f"Wrong implicit guard selection in {out}")
        run(out, f"compile-{index}", [*driver, *build])
        actual = run(out, f"run-{index}", [executable], status)
        if actual != expected:
            raise SystemExit(f"Unexpected native output in {out}")
        if float_boundary:
            assert_float_boundary(out, cc, index, sources, native)
        if abi:
            assert_alignment_oracle(out, driver, header, index, sources)
        if divergent_operands and profile == "debug" and checks == "on":
            assert_missing_temporary_oracle(out, driver, index)
    reference = " (pinned seed rejects generated C)" if seed_bad_initializer or divergent_operands else ""
    print(f"{source.name} {profile} {checks} {float_mode}: {status}{reference}", flush=True)


def assert_float_boundary(out, cc, index, sources, native):
    entry = Path("generated/zeo_entry.c")
    obj = out / f"incompatible-{index}.obj"
    compile_args = ["/c", entry, f"/Fo{obj}"] if os.name == "nt" else ["-c", entry, "-o", obj]
    fast_driver = native_driver(cc, "fast")
    if os.name != "nt":
        # The ordinary fast build still permits nonfinite values.
        fast_driver.append("-ffinite-math-only")
    stdout, stderr = run(out, f"incompatible-float-{index}", [*fast_driver, *compile_args], status=None)
    message = b"strict floating-point support requires fast-math, finite-math-only, and implicit contraction to be disabled"
    if message not in stdout + stderr or obj.exists():
        raise SystemExit(f"Strict C generated the wrong diagnostic under incompatible floating-point flags in {out}")

    # Remove one reset at a time. C changes the rounding direction across
    # both boundaries, so each missing reset must change the observed result.
    cases = (
        ("import", r"(^double zv\d+ = change_rounding\(zv\d+\);\n)", 2),
        ("export", r"(^double round_sum\([^\n]*\) \{\n)", 4),
    )
    for boundary, pattern, status in cases:
        directory = out / f"missing-float-{boundary}-{index}"
        shutil.copytree(out / "generated", directory)
        unit = directory / "zeo_unit_0.c"
        corrupted, count = re.subn(pattern + r"zeo_float_environment\(\);\n", r"\1",
                                   unit.read_text(encoding="utf-8"), flags=re.MULTILINE)
        if count != 1:
            raise SystemExit(f"Expected one floating-point environment reset at {boundary} in {unit}")
        unit.write_text(corrupted, encoding="utf-8")
        executable = directory / "probe.exe"
        inputs = [directory / source.name for source in sources] + native
        run(out, f"compile-float-{boundary}-{index}",
            [*native_driver(cc, "strict"), *native_link_arguments(inputs, executable)])
        run(out, f"run-float-{boundary}-{index}", [executable], status)


def assert_alignment_oracle(out, driver, header, index, sources):
    # Only remove the aligned member declaration. The generated assertion
    # must diagnose the resulting ABI change before any C call executes.
    corrupted, count = re.subn(r"(?m)^_Alignas\([^\n]+? : 8\) ", "", header)
    if count != 1:
        raise SystemExit(f"Expected one explicitly aligned record in {out}, found {count}")
    directory = out / f"abi-corrupt-{index}"
    shutil.copytree(out / "generated", directory)
    (directory / "zeo_program.h").write_text(corrupted, encoding="utf-8")
    source = directory / sources[0].name
    output = directory / "corrupt.obj"
    compile_args = ["/c", source, f"/Fo{output}"] if os.name == "nt" else ["-c", source, "-o", output]
    stdout, stderr = run(out, f"abi-corrupt-{index}", [*driver, *compile_args], status=None)
    if b"Zeo explicit record alignment mismatch" not in stdout + stderr:
        raise SystemExit(f"Alignment corruption failed for the wrong reason in {out}")


def assert_missing_temporary_oracle(out, driver, index):
    directory = out / f"missing-temporary-{index}"
    shutil.copytree(out / "generated", directory)
    unit = directory / "zeo_unit_0.c"
    corrupted, count = re.subn(r"\breturn zv[1-9][0-9]*;", "return zv0;", unit.read_text(), count=1)
    if count != 1:
        raise SystemExit(f"No emitted return temporary to corrupt in {unit}")
    unit.write_text(corrupted, encoding="utf-8")
    output = directory / "corrupt.obj"
    compile_args = ["/c", unit, f"/Fo{output}"] if os.name == "nt" else ["-c", unit, "-o", output]
    stdout, stderr = run(out, f"missing-temporary-{index}", [*driver, *compile_args], status=None)
    if not any(b"zv0" in line and b"undeclared" in line for line in (stdout + stderr).splitlines()):
        raise SystemExit(f"Missing temporary failed for the wrong reason in {out}")


def reject_input(args, name, code, message):
    out = args.out / name
    out.mkdir()
    source = FIXTURES / f"{name}.zeo"
    shutil.copy2(source, out / source.name)
    json_format = "--diagnostic-format=json"
    _, reference = run(out, "seed-check", [args.seed, "check", source.name, json_format], status=1)
    errors = json.loads(reference)["diagnostics"]
    if [(item["code"], item["message"]) for item in errors] != [(code, message)]:
        raise SystemExit(f"Wrong reference rejection in {out}")
    for cmd, options in (("check", []), ("types", ["--partial"])):
        stdout, stderr = run(out, f"candidate-{cmd}", [
            args.candidate, cmd, source.name, *options, json_format,
        ], status=1)
        if stdout or json.loads(stderr) != json.loads(reference):
            raise SystemExit(f"Wrong {cmd} rejection in {out}")
    for profile in ("debug", "iteration", "shipping"):
        for checks in ("on", "off"):
            directory = out / f"{profile}-{checks}"
            directory.mkdir()
            _, stderr = run(out, f"emit-{directory.name}", [
                args.candidate, "emit-c", source.name, directory, "--profile", profile,
                "--runtime-checks", checks, json_format,
            ], status=1)
            if json.loads(stderr) != json.loads(reference) or any(directory.iterdir()):
                raise SystemExit(f"Wrong emit-c rejection or published output in {directory}")
    print(f"{source.name}: {code} {message}", flush=True)


def float_surface(args):
    for checks in ("on", "off"):
        for mode in ("strict", "fast"):
            compare(args, FIXTURES / "float.zeo", checks=checks, float_mode=mode)
        compare(args, FIXTURES / "float-strict.zeo", checks=checks)
    compare(args, FIXTURES / "float-static-zero.zeo", compact_statics=True)
    compare(args, FIXTURES / "float-derived-equality.zeo")
    compare(args, FIXTURES / "float-boundary", float_boundary=True)

    out = args.out / "float-surface"
    out.mkdir()
    source = out / "float.zeo"
    shutil.copy2(FIXTURES / source.name, source)
    bad = out / "bad-mode"
    bad.mkdir()
    _, stderr = run(out, "reject-invalid-mode", [
        args.candidate, "emit-c", source, bad, "--float-mode", "approximate",
    ], status=1)
    if b"--float-mode expects strict or fast" not in stderr or any(bad.iterdir()):
        raise SystemExit(f"Wrong invalid float-mode rejection in {out}")
    _, stderr = run(out, "seed-reject-invalid-mode", [
        args.seed, "emit-c", source, "-o", out / "invalid.c", "--float-mode", "approximate",
    ], status=1)
    if b"expected strict or fast" not in stderr or (out / "invalid.c").exists():
        raise SystemExit(f"Wrong reference float-mode rejection in {out}")
    print("float mode acceptance and rejection", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--candidate", required=True, type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--compiler", default=ROOT / "compiler", type=lambda value: Path(value).resolve(strict=True))
    parser.add_argument("--package-cache", type=lambda value: Path(value).resolve(strict=True),
                        help="hydrated locked cache (defaults to COMPILER/.zeo-packages)")
    parser.add_argument("--cc", required=True, action="append",
                        help="MSVC-compatible driver on Windows or a C17 driver on Unix")
    parser.add_argument("--out", required=True, type=lambda value: Path(value).resolve())
    args = parser.parse_args()
    if args.package_cache is None:
        args.package_cache = args.compiler / ".zeo-packages"
    args.out.mkdir(parents=True)
    for source in (IR / "array-return.zeo", IR / "cleanup.zeo", IR / "cleanup-scope.zeo", IR / "matching.zeo"):
        compare(args, source)
    compare(args, ROOT / "tests/fixtures/control_flow.zeo", status=42)
    compare(args, IR / "heap.zeo", package=True)
    compare(args, FIXTURES / "abi", abi=True)
    compare(args, FIXTURES / "nested-cleanup.zeo")
    compare(args, FIXTURES / "match-index.zeo")
    compare(args, FIXTURES / "bounds.zeo", status=101)
    compare(args, FIXTURES / "overflow.zeo", status=101)
    compare(args, FIXTURES / "overflow.zeo", status=101, profile="iteration")
    for checks in ("on", "off"):
        for mode in ("strict", "fast"):
            compare(args, IR / "numeric.zeo", checks=checks, float_mode=mode, package=True)
        compare(args, FIXTURES / "guards.zeo", status=42, checks=checks, guard_probe=True)
        for source, trap in (
            (FIXTURES / "subslice.zeo", "subslice out of bounds"),
            (FIXTURES / "copy.zeo", "copy destination too small"),
            (FIXTURES / "allocate.zeo", "allocation failed"),
            (IR / "vector.zeo", "vector storage still owns values"),
        ):
            compare(args, source, status=101, profile="iteration", checks=checks, package=True, trap=trap)
    for profile in ("debug", "iteration", "shipping"):
        for checks in ("on", "off"):
            compare(args, FIXTURES / "byte-index.zeo", profile=profile, checks=checks)
            compare(args, FIXTURES / "wide-index.zeo", profile=profile, checks=checks, guard_probe=True)
            compare(args, FIXTURES / "record-vector.zeo", profile=profile, checks=checks, package=True)
            compare(args, FIXTURES / "diverging-call", profile=profile, checks=checks)
            compare(args, FIXTURES / "loop-condition-jumps", profile=profile, checks=checks)
            compare(args, FIXTURES / "diverging-operands", profile=profile, checks=checks,
                    divergent_operands=True)
            compare(args, FIXTURES / "diverging-local.zeo", profile=profile, checks=checks,
                    seed_bad_initializer=True)
        for source in ("bounds-wide.zeo", "bounds-high.zeo"):
            compare(args, FIXTURES / source, status=101, profile=profile, trap="array index out of bounds")
    for name in ("wide-slice", "wide-slice-high"):
        reject_input(args, name, "E0301", "expected usize, found u128")
    reject_input(args, "comptime-index", "E0302", "array index is out of bounds")
    reject_input(args, "slice-match-index", "E0301", "expected usize, found u8")
    float_surface(args)


if __name__ == "__main__":
    main()

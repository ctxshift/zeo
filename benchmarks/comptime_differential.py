"""Compare standalone comptime checking with the pinned Rust seed."""

import argparse
import json
import os
import shutil
import subprocess
from collections import Counter
from pathlib import Path

from type_check_differential import diagnostics, fingerprint, records, require

MAIN = "fn main() -> i32 { return 0; }\n"
INTRINSIC = "use intrinsic;\n"


class Proof:
    def __init__(self, args):
        self.out = args.out.resolve()
        self.out.mkdir(parents=True)
        self.seed = args.seed.resolve(strict=True)
        self.compiler = args.compiler.resolve(strict=True)
        self.package_cache = (args.package_cache or self.compiler / ".zeo-packages").resolve(strict=True)
        self.driver = self.out / args.driver.name
        require(fingerprint(self.seed) == args.seed_sha256.lower(), "seed digest differs")
        shutil.copy2(args.driver, self.driver)
        self.logs = self.out / "commands"
        self.logs.mkdir()
        self.source = self.out / "probe.zeo"
        self.count = 0

    def run(self, label, binary, *arguments, status=0):
        argv = [str(binary), *map(str, arguments)]
        env = {**os.environ, "PATH": ""} if binary == self.driver else None
        result = subprocess.run(argv, cwd=self.out, env=env, capture_output=True, timeout=90)
        log = self.logs / label
        log.with_suffix(".stdout").write_bytes(result.stdout)
        log.with_suffix(".stderr").write_bytes(result.stderr)
        log.with_suffix(".json").write_text(json.dumps({"argv": argv, "status": result.returncode, "expected_status": status}) + "\n")
        self.count += 1
        require(result.returncode == status, f"{label}: expected status {status}, see {log}.stderr")
        if binary == self.driver and status != 0:
            require(not result.stdout, f"{label}: a failed check published output")
        return result.stdout if status == 0 else result.stderr

    def write(self, label, text):
        content = text.encode()
        self.source.write_bytes(content)
        (self.logs / f"{label}.zeo").write_bytes(content)

    def seed_build(self, label, *flags, status=0, output=None):
        suffix = ".exe" if os.name == "nt" else ""
        if output is None:
            output = self.out / (label + "-native" + suffix)
        stream = self.run(label + "-seed", self.seed, "build", self.source.name, "--linker", "system",
                          "--diagnostic-format=json", "-o", output, *flags, status=status)
        require(output.exists() == (status == 0), f"{label}: unexpected native output state")
        return stream, output

    def candidate(self, label, *flags, status=0, mode="--folds"):
        return self.run(label + "-driver", self.driver, "types", self.source.name, mode,
                        *flags, "--diagnostic-format=json", status=status)

    def expect_folds(self, label, output, expected):
        source = self.source.read_bytes()
        wanted = Counter()
        for kind, anchor, ty, value in expected:
            spelling = anchor.encode()
            require(source.count(spelling) == 1, f"{label}: ambiguous fold anchor {anchor!r}")
            wanted[kind, source.index(spelling), ty, value] += 1
        actual = Counter((kind, int(site), ty, value) for kind, site, ty, value in (
            line.split("\t") for line in output.decode().splitlines()
        ))
        require(actual == wanted, f"{label}: expected {wanted}, saw {actual}")

    def folds(self, label, expected, *flags):
        self.expect_folds(label, self.candidate(label, *flags), expected)

    def rejected(self, label, text, message, *flags):
        self.write(label, text)
        before, _ = self.seed_build(label, *flags, status=1)
        after = self.candidate(label, *flags, status=1)
        seed = diagnostics(before, self.out)
        dev = diagnostics(after, self.out)
        require([item["message"] for item in seed] == [message], f"{label}: unexpected seed diagnostic {seed}")
        require(seed == dev, f"{label}: seed {seed}, driver {dev}")


def arithmetic(proof):
    text = INTRINSIC + """const UMAX: u128 = 340282366920938463463374607431768211455;
const SMIN: i128 = -170141183460469231731687303715884105728;
const UEDGE: u8 = 250 + 5;
const SEDGE: i8 = -127 - 1;
const ZERO: i8 = SEDGE % -1;
static SUM: i8 = -127 - 1;
fn rec(value: i32) -> i32 {
    if value == 0 { return 0; }
    return rec(value - 1) + 1;
}
fn main() -> i32 {
    const shifted: i8 = intrinsic.comptime.eval(-127 >> 1);
    const wrapped: u8 = intrinsic.comptime.eval(intrinsic.num.wrapping_add(255, 1));
    const saturated: u8 = intrinsic.comptime.eval(intrinsic.num.saturating_sub(0, 1));
    const checked: Option<u8> = intrinsic.num.checked_add(250, 5);
    const recursive: i32 = intrinsic.comptime.eval(rec(4));
    if UEDGE != 255 || SEDGE != -128 || ZERO != 0 || SUM != -128 { return 1; }
    if shifted != -64 || wrapped != 0 || saturated != 0 || recursive != 4 { return 2; }
    return match checked {
        Option.Some(value) => if value == 255 { 0 } else { 3 },
        Option.None => 4,
    };
}
"""
    expected = [
        ("constant", "UMAX:", "u128", "340282366920938463463374607431768211455"),
        ("constant", "SMIN:", "i128", "-170141183460469231731687303715884105728"),
        ("constant", "UEDGE:", "u8", "255"),
        ("constant", "SEDGE:", "i8", "-128"),
        ("constant", "ZERO:", "i8", "0"),
        ("static", "SUM:", "i8", "-128"),
        ("eval", "intrinsic.comptime.eval(-127", "i8", "-64"),
        ("eval", "intrinsic.comptime.eval(intrinsic.num.wrapping_add", "u8", "0"),
        ("eval", "intrinsic.comptime.eval(intrinsic.num.saturating_sub", "u8", "0"),
        ("eval", "intrinsic.comptime.eval(rec", "i32", "4"),
    ]
    proof.write("boundaries", text)
    for profile, runtime in (("debug", "on"), ("iteration", "on"), ("shipping", "on"), ("shipping", "off")):
        label = f"{profile}-{runtime}"
        _, native = proof.seed_build(label, "--profile", profile, "--runtime-checks", runtime)
        proof.run(label + "-run", native)
        proof.folds(label, expected, "--runtime-checks", runtime)

    cases = {
        "aggregate-static": ("struct W(u8);\nstatic X: [W; 1] = [W(255 + 1)];\n", "static initializer: comptime integer overflow for u8"),
        "signed-static": ("static X: i8 = 127 + 1;\n", "static initializer: comptime integer overflow for i8"),
        "signed-underflow": ("const X: i8 = -128 - 1;\n", "integer literal is outside i8 range"),
        "signed-division": ("const X: i8 = -128 / -1;\n", "integer literal is outside i8 range"),
        "unsigned-underflow": ("const X: u8 = 0 - 1;\n", "integer literal is outside u8 range"),
        "unsigned-overflow": ("const X: u8 = 255 + 1;\n", "integer literal is outside u8 range"),
        "u128-overflow": ("const X: u128 = 340282366920938463463374607431768211455 + 1;\n", "integer literal is outside u128 range"),
        "unsigned-multiply": ("const X: u8 = 16 * 16;\n", "integer literal is outside u8 range"),
        "byte-mismatch": ("const X: u8 = true;\nfn later() -> Unknown {}\n", "constant type mismatch"),
        "first-constant": ("const X: u8 = true;\nconst Y: u8 = 0;\nconst Y: u8 = 0;\n", "constant type mismatch"),
        "constant-cycle": ("const X: u8 = Y;\nconst Y: u8 = X;\n", "invalid referenced constant: invalid referenced constant: compile-time constant cycle or nesting limit"),
    }
    for label, (text, message) in cases.items():
        proof.rejected(label, text + MAIN, message)
    for label, expr, message in (
        ("eval-overflow", "255 + 1", "comptime integer overflow for u8"),
        ("eval-divide", "11 / 0", "comptime division by zero"),
        ("eval-shift", "5 << 8", "invalid comptime shift count"),
    ):
        text = INTRINSIC + f"fn f() -> u8 {{ return intrinsic.comptime.eval({expr}); }}\n" + MAIN
        for runtime in ("on", "off"):
            proof.rejected(label + "-" + runtime, text, message, "--runtime-checks", runtime)


def reviewed_arithmetic(proof):
    text = """const NARROW: i8 = -(128);
const WIDE: i128 = -(170141183460469231731687303715884105728);
const HEX: i128 = -(0x80000000000000000000000000000000);
const LIMIT: u8 = 255;
const LEFT: bool = 255 == LIMIT;
const RIGHT: bool = LIMIT == 255;
const MASK: bool = (3 & 1) == 1;
fn main() -> i32 {
    if NARROW != -128 || WIDE != HEX || !LEFT || !RIGHT || !MASK { return 1; }
    return 0;
}
"""
    proof.write("comparison-widths-and-signed-minima", text)
    _, native = proof.seed_build("comparison-widths-and-signed-minima")
    proof.run("comparison-widths-and-signed-minima-run", native)
    proof.folds("comparison-widths-and-signed-minima", [
        ("constant", "NARROW:", "i8", "-128"),
        ("constant", "WIDE:", "i128", "-170141183460469231731687303715884105728"),
        ("constant", "HEX:", "i128", "-170141183460469231731687303715884105728"),
        ("constant", "LIMIT:", "u8", "255"),
        ("constant", "LEFT:", "bool", "true"),
        ("constant", "RIGHT:", "bool", "true"),
        ("constant", "MASK:", "bool", "true"),
    ])
    proof.rejected("eval-grouped-signed-minimum", INTRINSIC
                   + "fn f() -> i8 { return intrinsic.comptime.eval(-(128)); }\n" + MAIN,
                   "integer literal is outside i8 range")
    proof.rejected("standalone-module-bitwise", "const B: u8 = 3 & 1;\n" + MAIN,
                   "nonconstant compile-time expression")
    proof.rejected("comparison-contextual-overflow",
                   "const X: u8 = 255;\nconst B: bool = (255 + 1) == X;\n" + MAIN,
                   "nonconstant compile-time expression")


def selection(proof):
    text = INTRINSIC + """const CHAIN: u8 = comptime if false { 0 } else if true { 1 } else { 1 / 0 };
fn selected() -> i32 {
    comptime if false { return 0; }
    else if true { return 4; }
    else { return intrinsic.comptime.eval(1 / 0); }
}
fn main() -> i32 {
    const n: u8 = 1;
    const sum = (comptime if false { n } else { 256 }) + 1;
    const ran = intrinsic.comptime.eval(selected());
    if CHAIN == 1 && sum == 257 && ran == 4 { return 0; }
    return 1;
}
"""
    proof.write("selected-chain", text)
    _, native = proof.seed_build("selected-chain")
    proof.run("selected-chain-run", native)
    proof.folds("selected-chain", [
        ("constant", "CHAIN:", "u8", "1"),
        ("eval", "intrinsic.comptime.eval(selected", "i32", "4"),
    ])
    proof.rejected("second-runtime-condition", "fn f(x: bool) -> i32 { comptime if false "
                   "{ return 0; } else if x { return 1; } else { return 2; } }\n" + MAIN,
                   "comptime if requires a compile-time boolean condition")
    proof.rejected("active-chain-divide", INTRINSIC + "fn f() -> i32 { comptime if false "
                   "{ return 0; } else if true { return intrinsic.comptime.eval(1 / 0); } "
                   "else { return 1; } }\n" + MAIN,
                   "comptime division by zero")

    width = INTRINSIC + """const WIDTH: u8 = intrinsic.comptime.pointer_bits();
fn main() -> i32 { comptime if WIDTH != 16 { return absent(); } return 0; }
"""
    proof.write("host-width-override", width)
    flags = ("--platform", "host", "--target-pointer-bits", "16")
    proof.run("host-width-override-seed", proof.seed, "check", proof.source.name, *flags, "--diagnostic-format=json")
    proof.folds("host-width-override", [("constant", "WIDTH:", "u8", "16")], *flags)


def settings(proof):
    code = INTRINSIC + """const FLAG: bool = intrinsic.comptime.input.FLAG();
const WIDTH: u8 = intrinsic.comptime.pointer_bits();
const VALUE: i32 = comptime if FLAG { 9 } else { 12 };
fn main() -> i32 { return VALUE; }
"""
    proof.write("declared-input", code)
    input_file = proof.out / "flag.txt"
    suffix = ".exe" if os.name == "nt" else ""
    native = proof.out / ("declared-input" + suffix)
    stale = proof.out / ("declared-input-stale" + suffix)
    for index, (spelling, value) in enumerate((("true", 9), ("false", 12), ("true", 9))):
        label = f"input-{index}-{spelling}"
        input_file.write_bytes(f"  {spelling}\n".encode())
        (proof.logs / f"{label}.txt").write_bytes(input_file.read_bytes())
        flags = ("--comptime-input", "FLAG=flag.txt")
        proof.seed_build(label, *flags, output=native)
        proof.run(label + "-run", native, status=value)
        if index == 0:
            shutil.copy2(native, stale)
        elif index == 1:
            # Run the stale executable against the new input's expected status.
            label_stale = "input-stale-negative-control"
            try:
                proof.run(label_stale, stale, status=value)
            except AssertionError:
                receipt = json.loads((proof.logs / f"{label_stale}.json").read_text())
                require(receipt["status"] == 9, "stale executable did not return the original value")
            else:
                raise AssertionError("the changed-input oracle accepted a stale executable")
        proof.folds(label, [("constant", "FLAG:", "bool", spelling),
                            ("constant", "WIDTH:", "u8", "64"),
                            ("constant", "VALUE:", "i32", str(value))], *flags)
    proof.rejected("undeclared-input", code, "undeclared comptime input 'FLAG'; declare it with --comptime-input NAME=FILE")

    input_code = INTRINSIC + "const X: i32 = intrinsic.comptime.input.X();\n" + MAIN
    flags = ("--comptime-input", "X=flag.txt")
    for label, contents in (
        ("input-tail-operator", b"-7+1"),
        ("input-tail-token", b"-7 9"),
        ("input-nul", b"-7\0"),
        ("input-empty", b" \r\n"),
    ):
        input_file.write_bytes(contents)
        (proof.logs / f"{label}.txt").write_bytes(contents)
        proof.rejected(label, input_code, "malformed compile-time integer", *flags)
    input_file.write_bytes("\u00a0\t-0x7\u2003\n".encode())
    proof.write("input-signed-hex", input_code)
    proof.seed_build("input-signed-hex", *flags)
    proof.folds("input-signed-hex", [("constant", "X:", "i32", "-7")], *flags)
    suffix_code = input_code.replace("input.X()", "input.extra.X()")
    proof.rejected("input-full-suffix", suffix_code,
                   "undeclared comptime input 'extra.X'; declare it with --comptime-input NAME=FILE", *flags)

    target_code = INTRINSIC + """const WIDTH: u8 = intrinsic.comptime.pointer_bits();
const VALUE: u8 = comptime if intrinsic.comptime.is_windows() { 23 } else { 42 };
fn selected() -> i32 {
    const active = WIDTH == EXPECTED_WIDTH && VALUE == EXPECTED_VALUE;
    comptime if active { return 0; } else { return missing(); }
}
fn main() -> i32 { return selected(); }
"""
    for label, width, value, flags in (
        ("windows", 64, 23, ("--native-target", "x86_64-windows")),
        ("linux", 64, 42, ("--native-target", "x86_64-linux")),
        ("wasm32", 32, 42, ("--platform", "wasm32-freestanding")),
        ("wasm64", 64, 42, ("--platform", "wasm64-freestanding")),
    ):
        source = target_code.replace("EXPECTED_WIDTH", str(width)).replace("EXPECTED_VALUE", str(value))
        proof.write(label, source)
        proof.run(label + "-seed", proof.seed, "check", proof.source.name, *flags, "--diagnostic-format=json")
        proof.folds(label, [("constant", "WIDTH:", "u8", str(width)), ("constant", "VALUE:", "u8", str(value))], *flags)

    proof.rejected("runtime-shadow", INTRINSIC + "const X: i32 = 7;\n"
                   + "fn f() -> i32 { const X = 8; return intrinsic.comptime.eval(X); }\n" + MAIN,
                   "comptime cannot read runtime locals")
    proof.rejected("call-depth", INTRINSIC
                   + "fn rec(n: i32) -> i32 { return rec(n); }\n"
                   + "fn f() -> i32 { return intrinsic.comptime.eval(rec(3)); }\n" + MAIN,
                   "comptime call depth limit exceeded (128)")

    interpreter = INTRINSIC + """fn f() -> i32 {
    return intrinsic.comptime.eval(1 + 2);
}
""" + MAIN
    for flag, message in (
        ("steps", "comptime step limit exceeded"),
        ("memory", "comptime memory limit exceeded"),
        ("ms", "comptime time limit exceeded"),
    ):
        for run in range(2):
            proof.rejected(f"limit-{flag}-{run}", interpreter, message, f"--comptime-{flag}", "0")


def bootstrap(proof):
    # Read the exact tracked declarations used by the compiler during bootstrap.
    digest = (proof.compiler / "src/resolver/digest.zeo").read_text(encoding="utf-8")
    directory = (proof.compiler / "src/resolver/directory.zeo").read_text(encoding="utf-8")
    windows = (proof.compiler / "src/source/windows_path.zeo").read_text(encoding="utf-8")
    storage = (proof.compiler / "src/resolver/storage.zeo").read_text(encoding="utf-8")
    constants = digest[digest.index("const BLOCK:"):digest.index("const HEX_DIGITS:")]
    schedule_declarations = digest[digest.index("static "):digest.index("const BLOCK:")]
    require("build_text::<comptime 5>(" in digest and "parts: [Text; N]" in storage,
            "resolver bootstrap value-argument source changed")
    require("comptime if core.comptime.is_windows()" in directory and windows.count("comptime if std.comptime.is_windows()") == 3,
            "platform selection source changed")
    # Keep the resolver's arity and dependent array type. The isolated witness
    # uses argument indexing as its observable result.
    text = INTRINSIC + constants + schedule_declarations + """
fn build_text<comptime N: usize>(parts: [Text; N]) -> Text { return parts[N - 1]; }
fn main() -> i32 {
    const last = build_text::<comptime 5>(["a", "b", "c", "d", "end"]);
    if LENGTH_OFFSET != 56 { return 1; }
    return 0;
}
"""
    proof.write("resolver-value-argument", text)
    _, native = proof.seed_build("resolver-value-argument")
    proof.run("resolver-value-run", native)
    inventory, rows = records(proof.candidate("resolver-value-argument", mode="--partial"))
    require(not any(status == "unsupported" for status, _, _ in inventory),
            "resolver constant, static or value argument was deferred")
    require(any(row[0] == "signature" and row[-1] == "fn([Text; 5]) -> Text" for row in rows),
            "resolver array length did not specialize to five")
    proof.folds("resolver-folds", [("constant", "BLOCK:", "usize", "64"), ("constant", "LENGTH_OFFSET:", "usize", "56"),
                                        ("constant", "SHA256_HEX:", "usize", "64")])


def bootstrap_paths(proof):
    package = proof.out / "locked"
    module = package / "src" / "driver"
    module.mkdir(parents=True)
    for name in ("package.toml", "package.lock"):
        shutil.copyfile(proof.compiler / name, package / name)
    shutil.copytree(proof.compiler / "src" / "native", package / "src" / "native")
    base = ("locked/package.toml", "--target", "zeo-dev", "--locked", "--package-cache",
            proof.package_cache, "--diagnostic-format=json")
    proof.source = module / "main.zeo"
    rel = proof.source.relative_to(proof.out)
    digest = (proof.compiler / "src/resolver/digest.zeo").read_text(encoding="utf-8")
    start = digest.index("fn add(left:")
    end = digest.index("// The single-source type checker", start)
    scalar = "use core;\n" + digest[start:end] + """
fn main() -> i32 {
    const sum: u32 = core.comptime.eval(add(0xffffffff, 2));
    const rotated: u32 = core.comptime.eval(rotate_right(1, 1));
    if sum != 1 || rotated != 0x80000000 { return 1; }
    return 0;
}
"""
    proof.write("digest-integer-kernels", scalar)
    suffix = ".exe" if os.name == "nt" else ""
    native = proof.out / ("digest-native" + suffix)
    proof.run("digest-kernel-seed", proof.seed, "build", *base, "--linker", "system", "-o", native)
    proof.run("digest-kernel-run", native)
    result = proof.run("digest-kernel-driver", proof.driver, "types", rel, "--folds")
    proof.expect_folds("digest-integer-kernels", result, [
        ("eval", "core.comptime.eval(add", "u32", "1"),
        ("eval", "core.comptime.eval(rotate_right", "u32", "2147483648"),
    ])

    host_file = proof.compiler / "src/checker/comptime_settings.zeo"
    content = host_file.read_bytes()
    start = content.index(b"pub fn host_target(")
    end = content.index(b"pub struct Limits", start)
    for label, target, platform, arch in (
        ("windows", "x86_64-windows", "Windows", "X64"),
        ("linux", "x86_64-linux", "Linux", "X64"),
        ("macos", "aarch64-macos", "Macos", "Arm64"),
    ):
        flags = ("--native-target", target)
        proof.write("host-target-" + label, "use core;\n"
                    + content[content.index(b"pub derive(Eq) enum Platform"):end].decode() + MAIN)
        proof.run("host-target-" + label + "-seed", proof.seed, "check", *base, *flags)
        output = proof.run("host-target-" + label + "-inventory", proof.driver, "types", host_file, "--partial", *flags)
        inventory, rows = records(output)
        require(inventory["checked", "Function", start] == 1, f"{label}: host_target was deferred")
        wanted = Counter([
            (content.index(f"Platform.{platform}".encode(), start, end), platform, "Platform"),
            (content.index(f"Architecture.{arch}".encode(), start, end), arch, "Architecture"),
        ])
        observed = Counter((site, name, ty) for kind, site, name, _, ty in rows
                           if kind == "call" and start <= site < end and ty in ("Platform", "Architecture"))
        require(observed == wanted, f"{label}: host_target constructor sites differ {observed}")

    directory = (proof.compiler / "src/resolver/directory.zeo").read_text(encoding="utf-8")
    windows = (proof.compiler / "src/source/windows_path.zeo").read_text(encoding="utf-8")
    path_conditions = []
    for label, text in (("directory", directory), ("source", windows)):
        line = next(line.strip() for line in text.splitlines() if line.strip().startswith("comptime if "))
        path_conditions.append((label, line.removeprefix("comptime if ").removesuffix(" {")))
    for label, condition in path_conditions:
        for os_name, expected in (("windows", 31), ("linux", 47)):
            tag = f"{label}-path-{os_name}"
            text = ("use core;\nuse std;\n"
                    f"const SELECTED: u8 = comptime if {condition} {{ 31 }} else {{ 47 }};\n"
                    f"fn main() -> i32 {{ comptime if SELECTED != {expected} {{ return absent(); }} return 0; }}\n")
            proof.write(tag, text)
            flags = ("--native-target", f"x86_64-{os_name}")
            proof.run(tag + "-seed", proof.seed, "check", *base, *flags)
            result = proof.run(tag + "-driver", proof.driver, "types", rel, "--folds", *flags)
            proof.expect_folds(tag, result, [("constant", "SELECTED:", "u8", str(expected))])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("seed", "driver", "compiler", "out"):
        parser.add_argument("--" + flag, required=True, type=Path)
    parser.add_argument("--seed-sha256", required=True)
    parser.add_argument("--package-cache", type=Path)
    proof = Proof(parser.parse_args())
    arithmetic(proof)
    reviewed_arithmetic(proof)
    selection(proof)
    settings(proof)
    bootstrap(proof)
    bootstrap_paths(proof)
    report = {"commands": proof.count, "seed_sha256": fingerprint(proof.seed),
              "driver_sha256": fingerprint(proof.driver)}
    (proof.out / "report.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report))


if __name__ == "__main__":
    main()

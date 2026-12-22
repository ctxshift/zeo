"""Compare the compiled Zeo target CLI against the pinned Rust seed."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


SOURCE = """extern C fn host_step(x: i32) -> i32;
extern C fn unused(x: i32) -> i32;
fn plus_one(x: i32) -> i32 { return x + 1; }
export C fn probe(x: i32) -> i32 {
    if x < 0 { return 0; }
    return plus_one(x);
}
export C fn target_word(x: usize) -> usize { return x; }
export C fn boundary(x: i32) -> i32 { unsafe { return host_step(x); } }
"""

JAVASCRIPT = """
const fs = require("node:fs");
const width = Number(process.argv[2]);
const binary = fs.readFileSync(process.argv[1]);
const imports = { env: { host_step: x => x + 1 } };
const module = new WebAssembly.Module(binary);
const dependencies = WebAssembly.Module.imports(module);
if (dependencies.length !== 1 || dependencies[0].module !== "env" ||
    dependencies[0].name !== "host_step" || dependencies[0].kind !== "function") process.exit(5);
const { exports } = new WebAssembly.Instance(module, imports);
if (exports.boundary(49) !== 50) process.exit(4);
if (exports.probe(41) !== 42 || exports.probe(-1) !== 0) process.exit(1);
const word = width === 64 ? 0x100000001n : 123;
if (exports.target_word(word) !== word) process.exit(2);
if (process.argv[3] === "unchecked") {
    process.exit(exports.probe(2147483647) === -2147483648 ? 0 : 6);
}
try {
    exports.probe(2147483647);
} catch (e) {
    if (e instanceof WebAssembly.RuntimeError) process.exit(0);
    throw e;
}
process.exit(3);
"""


ABI_SOURCE = """extern C fn host_bool() -> bool;
extern C fn host_word() -> i16;
export C fn signed_byte(x: i8) -> i8 { return x; }
export C fn unsigned_byte(x: u8) -> u8 { return x; }
export C fn byte_plus(x: u8) -> u8 { return x + 1; }
export C fn imported_bool() -> bool { unsafe { return host_bool(); } }
export C fn imported_word() -> i16 { unsafe { return host_word(); } }
export C fn product(x: i64, y: i64) -> i64 { return x * y; }
export C fn delta(x: i64, y: i64) -> i64 { return x - y; }
export C fn sum(x: i64, y: i64) -> i64 { return x + y; }
export C fn opposite(x: i64) -> i64 { return -x; }
"""

ABI_EXPORTS = ("signed_byte", "unsigned_byte", "byte_plus", "imported_bool",
               "imported_word", "product", "delta", "sum", "opposite")

ABI_JAVASCRIPT = """
const fs = require("node:fs");
const assert = require("node:assert/strict");
const module = new WebAssembly.Module(fs.readFileSync(process.argv[1]));
const env = { host_bool: () => 7, host_word: () => 65535 };
const e = new WebAssembly.Instance(module, {env}).exports;
assert.equal(e.signed_byte(255), -1);
assert.equal(e.unsigned_byte(-1), 255);
assert.equal(e.byte_plus(256), 1);
assert.equal(e.imported_bool(), 1);
assert.equal(e.imported_word(), -1);
const min = -(1n << 63n);
const max = (1n << 63n) - 1n;
assert.equal(e.product(min, 0n), 0n);
assert.equal(e.product(min, 1n), min);
assert.equal(e.delta(min, min), 0n);
assert.equal(e.sum(max, -1n), max - 1n);
assert.equal(e.opposite(-42n), 42n);
const checked = process.argv[2] === "on";
const overflow = [
    [() => e.product(min, -1n), min],
    [() => e.delta(0n, min), min],
    [() => e.sum(max, 1n), min],
    [() => e.opposite(min), min],
];
for (const [operation, wrapped] of overflow) {
    if (checked) assert.throws(operation, WebAssembly.RuntimeError);
    else assert.equal(operation(), wrapped);
}
"""


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("seed", "candidate", "runtime-root", "wasm-kit", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--node", default="node")
    return parser.parse_args()


def invoke(command, *, cwd, env, status=0, diagnose=None):
    command = [str(value) for value in command]
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, timeout=120)
    stdout = result.stdout.decode(errors="replace")
    stderr = result.stderr.decode(errors="replace")
    observation = {
        "command": command, "exit": result.returncode, "stdout": stdout, "stderr": stderr,
    }
    with (cwd / "observations.jsonl").open("a", encoding="utf-8") as log:
        log.write(json.dumps(observation) + "\n")
    if result.returncode != status or (diagnose is not None and diagnose not in stderr):
        raise AssertionError(f"{command}: expected status {status} and {diagnose!r}\n{stdout}{stderr}")


def test_compiler(compiler, suite, cwd, env, runtime, kit, node):
    no_sdk = dict(env, ZEO_WASM_TOOLCHAIN_DIR=str(cwd / "no-sdk"))

    def invoke_compiler(*args, command_env=env, **options):
        invoke([compiler, *args], cwd=cwd, env=command_env, **options)

    host = cwd / (f"{suite}.exe" if os.name == "nt" else suite)
    host_runtime = ["--runtime-root", runtime] if suite == "candidate" else []
    invoke_compiler("build", "app.zeo", "--platform", "host", "-o", host, *host_runtime)
    invoke([host], cwd=cwd, env=env, status=42)
    validator = kit["validator"]["path"]
    linker = Path(kit["sdk"]["path"]).with_name("wasm-ld.exe" if os.name == "nt" else "wasm-ld")
    for width in (32, 64):
        target = ["--platform", f"wasm{width}-freestanding", "--kind", "shared-library"]
        for backend in ("c", "direct-wasm"):
            module = cwd / f"{suite}-{width}-{backend}.wasm"
            runtime_options = host_runtime if backend == "c" else []
            invoke_compiler("build", "mod.zeo", *target, "--backend", backend, "-o", module,
                            "--runtime-checks", "on", *runtime_options,
                            command_env=no_sdk if backend == "direct-wasm" else env)
            invoke([validator, "validate", module], cwd=cwd, env=env)
            invoke([node, "-e", JAVASCRIPT, module, width], cwd=cwd, env=env)
            unchecked = cwd / f"{suite}-{width}-{backend}-unchecked.wasm"
            invoke_compiler("build", "mod.zeo", *target, "--backend", backend, "-o", unchecked,
                            "--runtime-checks", "off", *runtime_options,
                            command_env=no_sdk if backend == "direct-wasm" else env)
            invoke([validator, "validate", unchecked], cwd=cwd, env=env)
            invoke([node, "-e", JAVASCRIPT, unchecked, width, "unchecked"], cwd=cwd, env=env)

        obj = cwd / f"{suite}-{width}.o"
        linked = cwd / f"{suite}-{width}-linked.wasm"
        invoke_compiler("build", "mod.zeo", *target, "--backend", "direct-wasm",
                        "--emit-object", "--runtime-checks", "on", "-o", obj, command_env=no_sdk)
        invoke([validator, "validate", obj], cwd=cwd, env=env)
        invoke([linker, f"-mwasm{width}", "--no-entry", "--export=probe", "--export=target_word",
                "--export=boundary", "--allow-undefined", "--export-memory", obj, "-o", linked], cwd=cwd, env=env)
        invoke([validator, "validate", linked], cwd=cwd, env=env)
        invoke([node, "-e", JAVASCRIPT, linked, width], cwd=cwd, env=env)

        emitted = cwd / f"{suite}-{width}.c"
        invoke_compiler("emit-c", "mod.zeo", "-o", emitted, *target)
        if "visibility" not in emitted.read_text(encoding="utf-8"):
            raise AssertionError(f"{emitted} is missing the C export annotation")

    manifest = cwd / "library/package.toml"
    packaged = cwd / f"{suite}-manifest.wasm"
    invoke_compiler("build", manifest, "--target", "lib", "-o", packaged, *host_runtime)
    invoke([validator, "validate", packaged], cwd=cwd, env=env)
    invoke([node, "-e", JAVASCRIPT, packaged, 64], cwd=cwd, env=env)

    invalid = cwd / f"{suite}-invalid.wasm"
    invoke_compiler("build", "invalid-abi.zeo", "--platform", "wasm32-freestanding",
                    "--kind", "shared-library", "--backend", "direct-wasm", "-o", invalid,
                    status=1, diagnose="unsafe block", command_env=no_sdk)
    if invalid.exists():
        raise AssertionError(f"{invalid} was created after an unchecked C call")
    for arguments, diagnose in (
        (["--platform", "host", "--backend", "direct-wasm"], "freestanding shared-library"),
        (["--emit-object"], "requires zeo build --backend direct-wasm"),
        (["--platform", "wasm32-freestanding", "--kind", "static-library"], "must use kind"),
        (["--platform", "wasm64-freestanding", "--target-pointer-bits", "32"], "requires 64-bit pointers"),
        (["--platform", "wasm32-wasip3"], "pinned WIT world"),
    ):
        invoke_compiler("build", "mod.zeo", "-o", invalid, *arguments, status=1, diagnose=diagnose)
        if invalid.exists():
            raise AssertionError(f"{invalid} was created after rejection")


def test_abi(compiler, suite, cwd, env, kit, node):
    validator = kit["validator"]["path"]
    linker = Path(kit["sdk"]["path"]).with_name("wasm-ld.exe" if os.name == "nt" else "wasm-ld")
    no_sdk = dict(env, ZEO_WASM_TOOLCHAIN_DIR=str(cwd / "no-sdk"))

    for width in (32, 64):
        platform = ["--platform", f"wasm{width}-freestanding", "--kind", "shared-library"]
        for checks in ("on", "off"):
            options = [*platform, "--backend", "direct-wasm", "--runtime-checks", checks]
            module = cwd / f"{suite}-abi-{width}-{checks}.wasm"
            obj = cwd / f"{suite}-abi-{width}-{checks}.o"
            linked = module.with_suffix(".linked.wasm")
            for output in (module, obj):
                flags = ["--emit-object"] if output == obj else []
                invoke([compiler, "build", "abi.zeo", *options, *flags, "-o", output],
                       cwd=cwd, env=no_sdk)
                invoke([validator, "validate", output], cwd=cwd, env=env)
            invoke([linker, f"-mwasm{width}", "--no-entry", "--allow-undefined", "--export-memory",
                    *(f"--export={name}" for name in ABI_EXPORTS), obj, "-o", linked],
                   cwd=cwd, env=env)
            invoke([validator, "validate", linked], cwd=cwd, env=env)
            for image in (module, linked):
                invoke([node, "-e", ABI_JAVASCRIPT, image, checks], cwd=cwd, env=env)

        for flags, extension in (([], ".wasm"), (["--emit-object"], ".o")):
            for source, diagnosis in (("reserved.zeo", "reserves the memory export"),
                                      ("hidden.zeo", "requires at least one export C function")):
                output = cwd / f"{suite}-{width}-{source}{extension}"
                previous = b"existing output"
                output.write_bytes(previous)
                invoke([compiler, "build", source, *platform, "--backend", "direct-wasm",
                        *flags, "-o", output], cwd=cwd, env=no_sdk, status=1, diagnose=diagnosis)
                if output.read_bytes() != previous:
                    raise AssertionError(f"{output} was changed by a rejected build")

        hidden = cwd / f"{suite}-{width}-hidden-c.wasm"
        invoke([compiler, "build", "hidden.zeo", *platform, "-o", hidden], cwd=cwd, env=env,
               status=1, diagnose="requires at least one export C function")
        if hidden.exists():
            raise AssertionError(f"{hidden} was created for a library without exports")


def prepare_fixtures(cwd):
    (cwd / "app.zeo").write_text("fn main() -> i32 { return 42; }\n", encoding="utf-8")
    (cwd / "mod.zeo").write_text(SOURCE, encoding="utf-8")
    (cwd / "abi.zeo").write_text(ABI_SOURCE, encoding="utf-8")
    (cwd / "reserved.zeo").write_text("export C fn memory() -> i32 { return 1; }\n", encoding="utf-8")
    (cwd / "hidden.zeo").write_text("fn hidden() -> i32 { return 1; }\n", encoding="utf-8")
    (cwd / "invalid-abi.zeo").write_text(
        "extern C fn step(x: i32) -> i32;\nexport C fn probe() -> i32 { return step(1); }\n",
        encoding="utf-8",
    )
    library = cwd / "library"
    (library / "src/lib").mkdir(parents=True)
    (library / "src/lib/main.zeo").write_text(SOURCE, encoding="utf-8")
    (library / "package.toml").write_text("""manifest-version = 1
[package]
name = "target-probe"
version = "0.1.0"
source-root = "src"
[targets.lib]
kind = "shared-library"
root-module = "lib"
platform = "wasm64-freestanding"
""", encoding="utf-8")


def main():
    args = arguments()
    cwd = args.out.resolve()
    cwd.mkdir(parents=True, exist_ok=False)
    prepare_fixtures(cwd)
    kit = json.loads((args.wasm_kit / "selection.json").read_text(encoding="utf-8"))
    env = os.environ.copy()
    env["ZEO_WASM_TOOLCHAIN_DIR"] = str(args.wasm_kit.resolve())
    for suite, compiler in (("seed", args.seed), ("candidate", args.candidate)):
        test_compiler(compiler.resolve(), suite, cwd, env, args.runtime_root.resolve(), kit, args.node)
        test_abi(compiler.resolve(), suite, cwd, env, kit, args.node)
    artifacts = {path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                 for path in sorted(cwd.iterdir()) if path.suffix in {".exe", ".wasm", ".o", ".c"}}
    (cwd / "artifacts.json").write_text(json.dumps(artifacts, indent=2) + "\n", encoding="utf-8")
    print(f"Target probes passed. Evidence in {cwd}")


if __name__ == "__main__":
    main()

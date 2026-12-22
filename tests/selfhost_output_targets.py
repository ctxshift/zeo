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
extern C fn host_unsigned(x: i32) -> u16;
extern C fn host_forward(x: u16, flag: bool) -> i32;
export C fn signed_byte(x: i8) -> i8 { return x; }
export C fn unsigned_byte(x: u8) -> u8 { return x; }
export C fn byte_plus(x: u8) -> u8 { return x + 1; }
export C fn imported_bool() -> bool { unsafe { return host_bool(); } }
export C fn imported_word() -> i16 { unsafe { return host_word(); } }
export C fn echoed_bool(flag: bool) -> bool { return flag; }
export C fn imported_unsigned(x: i32) -> u16 { unsafe { return host_unsigned(x); } }
export C fn relay(x: i32) -> i32 { unsafe { return host_forward(host_unsigned(x), host_bool()); } }
export C fn send(x: u16, flag: bool) -> i32 { unsafe { return host_forward(x, flag); } }
export C fn product(x: i64, y: i64) -> i64 { return x * y; }
export C fn delta(x: i64, y: i64) -> i64 { return x - y; }
export C fn sum(x: i64, y: i64) -> i64 { return x + y; }
export C fn opposite(x: i64) -> i64 { return -x; }
"""

ABI_EXPORTS = ("signed_byte", "unsigned_byte", "byte_plus", "imported_bool",
               "imported_word", "echoed_bool", "imported_unsigned", "relay", "send",
               "product", "delta", "sum", "opposite")

ABI_JAVASCRIPT = """
const fs = require("node:fs");
const assert = require("node:assert/strict");
const module = new WebAssembly.Module(fs.readFileSync(process.argv[1]));
const forwarded = [];
const env = {
    host_bool: () => 7,
    host_word: () => 65535,
    host_unsigned: x => x,
    host_forward: (x, flag) => { forwarded.push([x, flag]); return 42; },
};
const e = new WebAssembly.Instance(module, {env}).exports;
assert.equal(e.signed_byte(255), -1);
assert.equal(e.unsigned_byte(-1), 255);
assert.equal(e.byte_plus(256), 1);
assert.equal(e.imported_bool(), 1);
assert.equal(e.imported_word(), -1);
assert.equal(e.echoed_bool(-2), 1);
assert.equal(e.echoed_bool(0), 0);
assert.equal(e.imported_unsigned(-1), 65535);
assert.equal(e.relay(-1), 42);
assert.equal(e.send(65536, -2), 42);
assert.deepEqual(forwarded, [[65535, 1], [0, 1]]);
const min = -(1n << 63n);
const max = (1n << 63n) - 1n;
assert.equal(e.product(min, 0n), 0n);
assert.equal(e.product(min, 1n), min);
assert.equal(e.delta(min, min), 0n);
assert.equal(e.sum(max, -1n), max - 1n);
assert.equal(e.opposite(-42n), 42n);
const checked = process.argv[2] === "on";
if (checked) assert.throws(() => e.byte_plus(-1), WebAssembly.RuntimeError);
else assert.equal(e.byte_plus(-1), 0);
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
    return observation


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


def test_routing(compiler, suite, cwd, env, runtime, kit, node):
    root = cwd / f"routing-{suite}"
    source = root / "src/lib/main.zeo"
    source.parent.mkdir(parents=True)
    exported_probe = (
        "extern C fn answer() -> i32;\nextern C fn increment() -> i32;\n"
        "export C fn probe() -> i32 { unsafe { return answer() + increment(); } }\n"
    )
    source.write_text(exported_probe, encoding="utf-8")
    manifest = root / "package.toml"
    base = (cwd / "library/package.toml").read_text(encoding="utf-8")
    helper = root / "src/helper.c"
    helper.write_text("int answer(void) { return 41; }\n", encoding="utf-8")
    (root / "outside.c").write_bytes(helper.read_bytes())
    def write_manifest(entries, width=32):
        platform = base.replace("wasm64", f"wasm{width}")
        manifest.write_text(platform.replace("[package]", f"{entries}\n[package]"), encoding="utf-8")

    output = root / "program.wasm"
    previous = b"existing output"
    runtime_options = ["--runtime-root", runtime] if suite == "candidate" else []
    build = [compiler, "build", manifest, "-o", output, *runtime_options]
    emit = [compiler, "emit-c", manifest, "-o", output]

    cpp = 'consteval int step() { return 41; }\nextern "C" int answer() { return step(); }\n'
    (root / "src/helper.cpp").write_text(cpp, encoding="utf-8")
    for entries, diagnosis in (
        ('wasi-sources = ["outside.c"]', "must be within source-root"),
        ('common-sources = ["src/helper.cpp"]', "common-sources must use .c filenames"),
        ('common-sources = ["src/helper.c"]\nwasi-sources = ["src/helper.c"]', "duplicate source"),
    ):
        write_manifest(entries)
        output.write_bytes(previous)
        invoke(build, cwd=root, env=env, status=1, diagnose=diagnosis)
        if output.read_bytes() != previous:
            raise AssertionError(f"{output} was changed after rejecting {entries}")

    write_manifest('wasi-sources = ["src/helper.c"]')
    for command, options, diagnosis in (
        (emit, ["--kind", "executable"], "--kind conflicts with the selected manifest target"),
        (emit, ["--backend", "c"], "--backend is only supported by build"),
        (build, ["--backend", "direct-wasm", "--emit-object"], "--emit-object does not support native sources"),
    ):
        output.write_bytes(previous)
        invoke([*command, *options], cwd=root, env=env, status=1, diagnose=diagnosis)
        if output.read_bytes() != previous:
            raise AssertionError(f"{output} was changed after rejecting {options}")

    original_helper = helper.read_bytes()
    invoke([compiler, "emit-c", manifest, "-o", helper], cwd=root, env=env, status=1,
           diagnose="output must differ from native source files")
    if helper.read_bytes() != original_helper:
        raise AssertionError(f"{helper} was changed by emit-c")

    write_manifest("")
    for source_text in ("", "// comment only\r\n"):
        source.write_bytes(source_text.encode("utf-8"))
        for artifact in (output, output.with_suffix(".o")):
            flags = ["--emit-object"] if artifact.suffix == ".o" else []
            artifact.write_bytes(previous)
            result = invoke([compiler, "build", manifest, "-o", artifact, *runtime_options,
                             "--backend", "direct-wasm", "--diagnostic-format=json", *flags],
                            cwd=root, env=env, status=1, diagnose="requires at least one export C function")
            diagnostic = json.loads(result["stderr"])["diagnostics"][0]
            span = diagnostic["primary"]
            if diagnostic["code"] != "E0001" or span is None or span["line"] != 1:
                raise AssertionError(f"expected a line 1 no-exports diagnostic, got {diagnostic}")
            end = 1 if suite == "seed" and source_text else 0
            if span["byte_start"] != 0 or span["byte_end"] != end:
                raise AssertionError(f"expected a diagnostic at byte 0..{end}, got {span}")
            if artifact.read_bytes() != previous:
                raise AssertionError(f"{artifact} was changed after rejecting a module without declarations")
    source.write_text(exported_probe, encoding="utf-8")

    js = """
const module = new WebAssembly.Module(require("node:fs").readFileSync(process.argv[1]));
const imports = WebAssembly.Module.imports(module);
if (imports.length !== 1 || imports[0].name !== "increment" || imports[0].module !== "env") process.exit(1);
const { exports } = new WebAssembly.Instance(module, {env: {increment: () => 1}});
if (exports.probe() !== 42) process.exit(1);
"""
    for width in (32, 64):
        for backend, filename in (("c", "helper.cpp"), ("direct-wasm", "helper.c")):
            write_manifest(f'wasi-sources = ["src/{filename}"]', width)
            invoke([*build, "--backend", backend], cwd=root, env=env)
            invoke([kit["validator"]["path"], "validate", output], cwd=root, env=env)
            invoke([node, "-e", js, output], cwd=root, env=env)

    valid_image = output.read_bytes()
    for c_source, reason in (
        ("extern int missing(void); int answer(void) { return missing(); }", "undefined symbol: missing"),
        ("int answer(int value) { return value; }", "function signature mismatch: answer"),
    ):
        helper.write_text(c_source, encoding="utf-8")
        invoke([*build, "--backend", "direct-wasm"], cwd=root, env=env, status=1, diagnose=reason)
        if output.read_bytes() != valid_image:
            raise AssertionError(f"{output} was changed after a failed native link")

    app = cwd / "app.zeo"
    for width in (16, 32):
        generated = root / f"host-{width}.c"
        executable = root / f"host-{width}.exe"
        target = ["--platform", "host", "--target-pointer-bits", str(width)]
        invoke([compiler, "emit-c", app, "-o", generated, *target], cwd=root, env=env)
        invoke([compiler, "build", app, "-o", executable, *target, *runtime_options], cwd=root, env=env)
        invoke([executable], cwd=root, env=env, status=42)


def test_native_dependency_selection(seed, candidate, cwd, env, runtime, kit, node):
    root = cwd / "native-dependencies"
    app = root / "src/lib/main.zeo"
    app.parent.mkdir(parents=True)
    app.write_text("export C fn probe() -> i32 { return 42; }\n", encoding="utf-8")
    dependency = root / "other/src/helper.c"
    dependency.parent.mkdir(parents=True)
    dependency.write_text("#error excluded dependency must not compile\n", encoding="utf-8")
    (root / "other/package.toml").write_text("""manifest-version = 1
common-sources = ["src/helper.c"]
[package]
name = "other"
version = "0.1.0"
source-root = "src"
""", encoding="utf-8")
    base = (cwd / "library/package.toml").read_text(encoding="utf-8")
    manifest = root / "package.toml"
    manifest.write_text(base + """native-dependencies = []
[dependencies]
other = { path = "other" }
""", encoding="utf-8")
    store = root / "store"
    invoke([seed, "lock", manifest, "--package-cache", store], cwd=root, env=env)
    for label, compiler in (("seed", seed), ("candidate", candidate)):
        output = root / f"{label}.wasm"
        runtime_options = ["--runtime-root", runtime] if label == "candidate" else []
        invoke([compiler, "build", manifest, "-o", output, "--package-cache", store, *runtime_options],
               cwd=root, env=env)
        invoke([kit["validator"]["path"], "validate", output], cwd=root, env=env)
        invoke([node, "-e", """const bytes = require("node:fs").readFileSync(process.argv[1]);
if (new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports.probe() !== 42) process.exit(1);""",
                output], cwd=root, env=env)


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
        test_routing(compiler.resolve(), suite, cwd, env, args.runtime_root.resolve(), kit, args.node)
    test_native_dependency_selection(args.seed.resolve(), args.candidate.resolve(), cwd, env,
                                     args.runtime_root.resolve(), kit, args.node)
    artifacts = {path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                 for path in sorted(cwd.iterdir()) if path.suffix in {".exe", ".wasm", ".o", ".c"}}
    (cwd / "artifacts.json").write_text(json.dumps(artifacts, indent=2) + "\n", encoding="utf-8")
    print(f"Target probes passed. Evidence in {cwd}")


if __name__ == "__main__":
    main()

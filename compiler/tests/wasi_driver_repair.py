"""Verify WASI output paths, WIT protection, and named integration tests offline."""

import argparse
import hashlib
import json
import os
from pathlib import Path

from wasi_driver import fixture, run


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("driver", "toolchain", "runtime-root", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--reference", type=Path)
    args = parser.parse_args()
    driver, kit, runtime, root = (
        path.resolve() for path in (args.driver, args.toolchain, args.runtime_root, args.output)
    )
    logs = root / "evidence"
    logs.mkdir(parents=True)
    env = dict(os.environ, ZEO_WASM_TOOLCHAIN_DIR=str(kit))
    tools = json.loads((kit / "selection.json").read_bytes())

    command = root / "command"
    fixture(command, "0.3.1")
    manifest = command / "package.toml"
    manifest.write_text(
        manifest.read_text(encoding="utf-8")
        + '\n[targets.host]\nkind = "executable"\nroot-module = "app"\n',
        encoding="utf-8",
    )
    run(logs, "build-nested", [driver, "build", "command/package.toml", "--platform",
                              "wasm32-wasip3", "--runtime-root", runtime], root, env)
    image = command / "build/app.wasm"
    digest = hashlib.sha256(image.read_bytes()).hexdigest()
    (root / "build").mkdir()
    (root / "build/app.wasm").write_bytes(b"wrong project")
    run(logs, "inspect-nested", [driver, "component", "inspect", "command/package.toml"],
        root, env, contains=digest)
    (command / "src/app/host.c").write_text("int host_only(void) { return 1; }", encoding="utf-8")
    manifest.write_text("native-sources = ['src/app/host.c']\n"
                        + manifest.read_text(encoding="utf-8"), encoding="utf-8")
    run(logs, "inspect-stale-backend", [driver, "component", "inspect", "command/package.toml"],
        root, env, 1, "no wasi-sources backend")

    local = root / "local"
    fixture(local, "0.3.0")
    manifest = local / "package.toml"
    manifest.write_text(
        "wasi-sources = ['src/app/shim.c']\n"
        + manifest.read_text(encoding="utf-8").replace("wasi:cli/command@0.3.0", "demo:tasks/app@0.1.0")
        + "wit-bindings = 'native'\n",
        encoding="utf-8",
    )
    (local / "src/app/main.zeo").write_text("export C fn answer() -> i32 { return 42; }\n", encoding="utf-8")
    (local / "src/app/shim.c").write_text(
        '#include "app.h"\nextern int32_t answer(void);\n'
        "int32_t exports_app_run(void) { return answer(); }\n", encoding="utf-8",
    )
    (local / "wit").mkdir()
    wit = local / "wit/app.wit"
    wit.write_text("package demo:tasks@0.1.0; world app { export run: func() -> s32; }\n", encoding="utf-8")
    before = wit.read_bytes()
    build = [driver, "build", "--runtime-root", runtime]
    run(logs, "protect-wit", [*build, "-o", "wit/app.wit"], local, env, 1, "output must differ")
    assert wit.read_bytes() == before
    run(logs, "build-custom", build, local, env)
    run(logs, "inspect-custom", [driver, "component", "inspect", "local/package.toml"],
        root, env, contains="run: func() -> s32")

    checks = root / "checks"
    fixture(checks, "0.3.0")
    manifest = checks / "package.toml"
    manifest.write_text(manifest.read_text(encoding="utf-8") + "integration-test = true\n", encoding="utf-8")
    (checks / "src/app/main.zeo").write_text(
        'fn main() -> i32 { return 0; }\ntest "named failure" { return Result.Err(42); }\n',
        encoding="utf-8",
    )
    test = [driver, "test", "--target", "app", "--runtime-root", runtime]
    run(logs, "list-named", [*test, "--list"], checks, env, contains="app::named failure")
    run(logs, "fail-named", [*test, "--filter", "named failure", "--allow-env", "CHECK=yes",
                            "--allow-dir", f"{checks}::/fixture"], checks, env, None, "FAIL app::named failure")
    run(logs, "invalid-test-network", [*test, "--filter", "named failure", "--allow-net", "example.test"],
        checks, env, 1, "--allow-net all")

    installed = root / "system-toolchain"
    override = dict(env, ZEO_WASM_TOOLCHAIN_DIR=str(installed))
    run(logs, "setup", [driver, "setup", "wasm", "--sdk-dir", Path(tools["sdk"]["path"]).parent.parent,
                        "--runtime", tools["runtime"]["path"], "--validator", tools["validator"]["path"],
                        "--bindgen", tools["bindgen"]["path"]], root, override, contains="system override")
    run(logs, "doctor", [driver, "doctor", "wasm"], root, override, contains="system override")
    if args.reference is not None:
        run(logs, "reference-doctor", [args.reference.resolve(), "doctor", "wasm"], root, override)
    print(f"{len(list(logs.glob('*.json')))} focused offline WASI controls passed")


if __name__ == "__main__":
    main()

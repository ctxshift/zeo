"""Replay WASI workflows through an installed, self-hosted Zeo compiler."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile


def run(log, name, argv, cwd, env, exit_status=0, contains=None):
    result = subprocess.run(
        [str(arg) for arg in argv],
        cwd=cwd,
        env=env,
        text=True,
        encoding="utf-8",
        errors="replace",
        capture_output=True,
        timeout=180,
        check=False,
    )
    (log / f"{name}.json").write_text(
        json.dumps(
            dict(
                argv=[str(arg) for arg in argv],
                exit=result.returncode,
                stdout=result.stdout,
                stderr=result.stderr,
            ),
            indent=2,
        ),
        encoding="utf-8",
    )
    if exit_status is None:
        assert result.returncode != 0, name
    else:
        assert result.returncode == exit_status, (name, result.stderr)
    if contains is not None:
        assert contains in result.stdout + result.stderr, (name, contains, result)
    return result


def fixture(root, version):
    (root / "src/app").mkdir(parents=True)
    (root / "package.toml").write_text(
        f"""manifest-version = 1
[package]
name = "guest"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "component"
root-module = "app"
world = "wasi:cli/command@{version}"
""",
        encoding="utf-8",
    )
    (root / "src/app/main.zeo").write_text(
        "fn main() -> i32 { return 0; }\n",
        encoding="utf-8",
    )


def selected_paths(driver, kit, root, log):
    receipt = json.loads((kit / "selection.json").read_bytes())
    env = dict(os.environ, ZEO_WASM_TOOLCHAIN_DIR=str(kit))
    run(log, "doctor", [driver, "doctor", "wasm"], root, env, contains="WASI component tools")
    keys = ("sdk", "linker", "runtime", "validator", "bindgen")
    return env, {key: Path(receipt[key]["path"]) for key in keys}


def build_controls(driver, runtime_root, root, log, env, paths):
    for version in ("0.3.0", "0.3.1"):
        case = root / f"command-{version}"
        fixture(case, version)
        artifact = case / "guest.wasm"
        build = [driver, "build", "--runtime-root", runtime_root, "-o", artifact]
        if version == "0.3.1":
            build += ["--platform", "wasm32-wasip3"]
        run(log, f"build-{version}", build, case, env)
        assert artifact.read_bytes().startswith(b"\0asm\x0d\0\x01\0")
        run(log, f"validate-{version}", [paths["validator"], "validate", artifact], case, env)
        run(
            log,
            f"wit-{version}",
            [paths["validator"], "component", "wit", artifact],
            case,
            env,
            contains=f"export wasi:cli/run@{version};",
        )
        run(log, f"runtime-{version}", [paths["runtime"], "run", "-S", "p3=y", artifact], case, env)
        run(log, f"run-{version}", [driver, "run", "--runtime-root", runtime_root], case, env)
        run(log, f"inspect-{version}", [driver, "component", "inspect", artifact, "--world",
                                       f"wasi:cli/command@{version}"], case, env,
            contains=f"wasi:cli/run@{version}")
        other = "0.3.0" if version == "0.3.1" else "0.3.1"
        run(log, f"inspect-wrong-world-{version}", [driver, "component", "inspect", artifact, "--world",
                                                   f"wasi:cli/command@{other}"], case, env, 1,
            "missing expected export")
        before = hashlib.sha256(artifact.read_bytes()).digest()
        (case / "src/app/main.zeo").write_text("fn main() -> i32 { return false; }\n", encoding="utf-8")
        run(log, f"build-invalid-{version}", build, case, env, 1)
        assert hashlib.sha256(artifact.read_bytes()).digest() == before


WASI_WIT_PINS = {
    "assets/wasi-wit-0.3.0.tar.gz": "596182ecd79311c8d010389b78b0253d54bee596254002df504ea5cf0124b894",
    "assets/wasi-wit-0.3.1.tar.gz": "319d0eacc2d7abb8d5ccc44ac0e5c0d1ea0ebd8098ec83569aced46dbf9eb3e8",
}


def verify_payload(bundle, installed):
    with tarfile.open(bundle) as archive:
        inventory = json.load(archive.extractfile("distribution.json"))["payload"]
        assert {name for name in inventory if name.startswith("assets/")} == set(WASI_WIT_PINS)
        for name, digest in WASI_WIT_PINS.items():
            assert inventory[name] == digest
            data = archive.extractfile(name).read()
            assert hashlib.sha256(data).hexdigest() == digest
            if installed is not None:
                assert (installed / name).read_bytes() == data


def http_controls(driver, root, log, env, paths, adapter):
    for version in ("0.3.0", "0.3.1"):
        case = root / f"http-{version}"
        fixture(case, version)
        manifest = case / "package.toml"
        content = manifest.read_text(encoding="utf-8")
        manifest.write_text(
            content.replace("manifest-version = 1", "manifest-version = 1\nwasi-sources = ['src/native/http.c']")
            .replace("wasi:cli/command", "wasi:http/service")
            + "wit-bindings = 'native'\n",
            encoding="utf-8",
        )
        source = case / "src/app/main.zeo"
        source.write_text(
            "export C fn http_probe_status() -> u16 { return 200; } "
            "export C fn http_probe_outbound_enabled() -> i32 { return 0; }",
            encoding="utf-8",
        )
        native = case / "src/native"
        native.mkdir()
        (native / "http.c").write_bytes(adapter.read_bytes())
        # Resolve pins through the executable's installed resource directory.
        run(log, f"http-build-{version}", [driver, "build"], case, env)
        image = case / "build/app.wasm"
        run(log, f"http-validate-{version}", [paths["validator"], "validate", image], case, env)
        run(
            log, f"http-inspect-{version}", [driver, "component", "inspect"],
            case, env, contains=f"wasi:http/handler@{version}",
        )
        run(
            log, f"http-denied-{version}", [driver, "serve", "--addr", "127.0.0.1:0"],
            case, env, 1, "pass --allow-net all to grant outbound HTTP",
        )



def additional_controls(driver, runtime_root, root, log, env, tools):
    run(log, "setup-help", [driver, "setup", "wasm", "--help"], root, env, contains="zeo setup wasm")
    run(log, "setup-existing", [driver, "setup", "wasm"], root, env, contains="WASI component tools")
    override = dict(env, ZEO_WASM_TOOLCHAIN_DIR=str(root / "system-toolchain"))
    run(
        log, "setup-system",
        [driver, "setup", "wasm", "--sdk-dir", tools["sdk"].parent.parent,
         "--runtime", tools["runtime"], "--validator", tools["validator"], "--bindgen", tools["bindgen"]],
        root, override, contains="system override",
    )
    run(log, "doctor-system", [driver, "doctor", "wasm"], root, override, contains="system override")

    test = root / "test"
    fixture(test, "0.3.0")
    (test / "src/app/main.zeo").write_text(
        'fn main() -> i32 { return 0; }\ntest "guest pass" { return Result.Ok; }\n',
        encoding="utf-8",
    )
    run(log, "test-list", [driver, "test", "--list"], test, env, contains="guest pass")
    run(log, "test-guest", [driver, "test", "--runtime-root", runtime_root],
        test, env, contains="1 passed; 0 failed")

    forbidden = root / "forbidden-host-ffi"
    fixture(forbidden, "0.3.0")
    (forbidden / "src/app/main.zeo").write_text(
        "extern C fn answer() -> i32; fn main() -> i32 { return 0; }\n", encoding="utf-8",
    )
    run(log, "check-missing-guest-backend", [driver, "check", "package.toml"], forbidden, env, 1,
        "require package-local common-sources or wasi-sources")

    grant = root / "grants"
    fixture(grant, "0.3.0")
    (grant / "data").mkdir()
    (grant / "data/hello.txt").write_text("hello", encoding="utf-8")
    (grant / "program.c").write_text(
        """#include <stdio.h>
#include <stdlib.h>
int main(void) {
    FILE *file = fopen("/input/hello.txt", "rb");
    if (!file) return 7;
    fclose(file);
    const char *value = getenv("ZEO_WASI_PROBE");
    return value && value[0] == 'y' ? 0 : 8;
}
""",
        encoding="utf-8",
    )
    image = grant / "grants.wasm"
    run(log, "grants-build", [tools["sdk"], "--target=wasm32-wasip3", grant / "program.c", "-o", image],
        grant, env)
    run(log, "prebuilt-build-option", [driver, "run", image, "--runtime-checks", "on"],
        grant, env, 1, "accept runtime grants and program arguments only")
    env_with_secret = dict(env, ZEO_WASI_PROBE="yes")
    run(log, "grants-no-directory", [driver, "run", image, "--allow-env", "ZEO_WASI_PROBE=yes"],
        grant, env, None)
    run(log, "grants-no-environment", [driver, "run", image, "--allow-dir", "data::/input"],
        grant, env_with_secret, None)
    run(log, "grants-allowed", [driver, "run", image, "--allow-dir", "data::/input", "--allow-env",
                               "ZEO_WASI_PROBE=yes"], grant, env)
    run(log, "grants-network-restriction", [driver, "run", image, "--allow-net", "localhost"],
        grant, env, 1, "use --allow-net all")

    asynchronous = root / "async-native"
    fixture(asynchronous, "0.3.0")
    manifest = asynchronous / "package.toml"
    manifest.write_text(
        manifest.read_text(encoding="utf-8")
        .replace("manifest-version = 1", "manifest-version = 1\nwasi-sources = ['src/app/shim.c']")
        .replace("wasi:cli/command@0.3.0", "demo:tasks/app@0.1.0")
        + "wit-bindings = 'native'\n",
        encoding="utf-8",
    )
    (asynchronous / "src/app/main.zeo").write_text("export C fn answer() -> i32 { return 42; }\n",
                                                    encoding="utf-8")
    wit = asynchronous / "wit"
    wit.mkdir()
    (wit / "app.wit").write_text("package demo:tasks@0.1.0; world app { export run: async func() -> s32; }",
                                 encoding="utf-8")
    (asynchronous / "src/app/shim.c").write_text(
        """#include "app.h"
#include <stdlib.h>
extern int32_t answer(void);
app_callback_code_t exports_app_run(void) {
    exports_app_run_return(answer());
    return APP_CALLBACK_CODE_EXIT;
}
app_callback_code_t exports_app_run_callback(app_event_t *event) {
    (void)event;
    abort();
}
""",
        encoding="utf-8",
    )
    async_artifact = asynchronous / "build/app.wasm"
    run(log, "async-build", [driver, "build", "--runtime-root", runtime_root], asynchronous, env)
    run(log, "async-validate", [tools["validator"], "validate", async_artifact], asynchronous, env)
    observed = run(log, "async-invoke", [tools["runtime"], "run", "-S", "p3=y", "--invoke", "run()",
                                        async_artifact], asynchronous, env)
    assert observed.stdout.strip() == "42", observed.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("driver", "toolchain", "runtime-root", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--doctor-only", action="store_true")
    parser.add_argument("--bundle", type=Path)
    parser.add_argument("--http-adapter", type=Path)
    parser.add_argument("--extra", action="store_true")
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True)
    log = root / "evidence"
    log.mkdir()
    driver = args.driver.resolve(strict=True)
    if args.bundle:
        installed = driver.parent.parent / "share/zeo/source" if args.http_adapter else None
        verify_payload(args.bundle, installed)
    env, paths = selected_paths(driver, args.toolchain.resolve(strict=True), root, log)
    if not args.doctor_only:
        build_controls(driver, args.runtime_root.resolve(strict=True), root, log, env, paths)
    if args.extra:
        additional_controls(driver, args.runtime_root.resolve(strict=True), root, log, env, paths)
    if args.http_adapter:
        http_controls(driver, root, log, env, paths, args.http_adapter.resolve(strict=True))
    print(f"WASI controls passed. Evidence is in {log}")


if __name__ == "__main__":
    main()

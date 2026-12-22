"""Verify the pinned WASI receipt through an installed, self-hosted Zeo compiler."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess


def run(log, name, argv, cwd, env, exit_status=0, contains=None, timeout=180):
    result = subprocess.run(
        [str(arg) for arg in argv],
        cwd=cwd,
        env=env,
        text=True,
        encoding="utf-8",
        errors="replace",
        capture_output=True,
        timeout=timeout,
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
    assert result.returncode == exit_status, (name, result.stderr)
    if contains is not None:
        assert contains in result.stdout + result.stderr, (name, contains, result)
    return result


def version_tool(root, log, env, name, version):
    source = root / f"{name}.c"
    source.write_text(
        '#include <stdio.h>\n#include <string.h>\n'
        'int main(int argc, char **argv) {\n'
        '    if (argc == 3 && strcmp(argv[2], "-print-target-triple") == 0)\n'
        '        return puts("wasm32-unknown-wasip3") < 0;\n'
        f'    return puts("{version}") < 0;\n}}\n',
        encoding="ascii",
    )
    tool = root / (f"{name}.exe" if os.name == "nt" else name)
    if os.name == "nt":
        command = ["cl.exe", "/nologo", source, f"/Fe{tool}"]
    else:
        command = [*shlex.split(env.get("CC") or "cc"), source, "-o", tool]
    run(log, f"compile-{name}", command, root, env)
    return dict(path=str(tool), version=version, sha256=hashlib.sha256(tool.read_bytes()).hexdigest())


def linked_sysroot(root, log, env, override):
    sdk = root / "linked-sdk"
    sysroot = sdk / "share/wasi-sysroot"
    lib = sysroot / "lib/wasm32-wasip3"
    lib.mkdir(parents=True)
    runtime = lib / "runtime.a"
    runtime.write_bytes(b"test libc")
    try:
        (lib / "libc.a").symlink_to(runtime.name)
    except OSError as error:
        if getattr(error, "winerror", None) != 1314:
            raise
        print("Skipping linked sysroot control because Windows denied symlink creation")
        return None
    startup = lib / "crt1-command.o"
    startup.write_bytes(b"test startup")
    files = [dict(path=str(path), sha256=hashlib.sha256(path.read_bytes()).hexdigest())
             for path in (runtime, startup)]
    tools = sdk / "bin"
    tools.mkdir()
    (sdk / "VERSION").write_text("34.0\n", encoding="ascii")
    return dict(override, sysroot=str(sysroot), sysroot_files=files,
                sdk=version_tool(tools, log, env, "clang", "clang version 22.0.0"),
                linker=version_tool(tools, log, env, "wasm-component-ld", "wasm-component-ld"))


def doctor_controls(driver, kit, root, log):
    receipt_path = kit / "selection.json"
    installed = hashlib.sha256(receipt_path.read_bytes()).hexdigest()
    receipt = json.loads(receipt_path.read_bytes())
    env = dict(os.environ, ZEO_WASM_TOOLCHAIN_DIR=str(kit))
    run(log, "doctor", [driver, "doctor", "wasm"], root, env, contains="WASI component tools")
    broken = root / "invalid-toolchain"
    broken.mkdir()
    broken_env = dict(env, ZEO_WASM_TOOLCHAIN_DIR=str(broken))
    run(log, "doctor-missing", [driver, "doctor", "wasm"], root, broken_env, 1, "missing")
    bad_receipt = broken / "selection.json"
    for name, invocation in [
        ("doctor-help", ["doctor", "--help"]),
        ("wasm-help", ["doctor", "wasm", "-h"]),
    ]:
        run(log, name, [driver, *invocation], root, broken_env, contains="doctor wasm")
    run(log, "doctor-usage", [driver, "doctor"], root, broken_env, 1, "usage: zeo doctor wasm")

    def verify(name, value, status, message, timeout=180):
        bad_receipt.write_text(json.dumps(value), encoding="utf-8")
        run(log, name, [driver, "doctor", "wasm"], root, broken_env, status, message, timeout)

    override = dict(receipt, source="system override")
    keys = ("sdk", "linker", "runtime", "validator", "bindgen")
    for index, key in enumerate(keys):
        tool = dict(override[key])
        tool.pop("archive_sha256", None)
        if index % 2 == 0:
            tool["archive_sha256"] = None
        override[key] = tool
    files = receipt["sysroot_files"]
    verify("override", override, 0, "system override")
    verify("reordered-sysroot", dict(override, sysroot_files=list(reversed(files))), 0, "system override")
    if os.name == "nt":
        uppercase = [dict(row, path=str(Path(row["path"]).with_name(Path(row["path"]).name.upper())))
                     for row in reversed(files)]
        verify("sysroot-case", dict(override, sysroot_files=uppercase), 0, "system override")
    # The executable and receipt agree, so only the pinned version check can reject it.
    adjacent = version_tool(root, log, env, "version", "wasmtime 49.0.10")
    verify("adjacent-version", dict(override, runtime=adjacent), 1, "version differs")
    linked = linked_sysroot(root, log, env, override)
    if linked is not None:
        verify("linked-sysroot", linked, 0, "system override")
        verify("linked-duplicate", dict(linked, sysroot_files=linked["sysroot_files"][:1] * 2),
               1, "identity differs")
    verify("bad-schema", dict(override, schema=2), 1, "different schema or host platform")
    verify("bad-archive-type", dict(override, runtime=dict(override["runtime"], archive_sha256=123)), 1,
           "invalid WASI toolchain receipt")
    verify("bad-runtime-digest", dict(override, runtime=dict(override["runtime"], sha256="0" * 64)), 1,
           "identity differs")
    verify("bad-runtime-version", dict(override, runtime=dict(override["runtime"], version="wasmtime 49.0.10")), 1,
           "version differs")
    verify("bad-sysroot", dict(override, sysroot_files=[files[0], dict(files[1], sha256="0" * 64)]), 1,
           "identity differs")
    verify("duplicate-sysroot", dict(override, sysroot_files=[files[0], files[0]]), 1, "identity differs")
    verify("directory-sdk", dict(override, sdk=dict(override["sdk"], path=str(broken))), 1, "identity differs", 10)
    if receipt["source"] == "managed":
        verify("bad-managed-archive", dict(receipt, runtime=dict(receipt["runtime"], archive_sha256="0" * 64)),
               1, "identity differs")
    if hasattr(os, "mkfifo"):
        fifo = root / "tool-fifo"
        os.mkfifo(fifo)
        verify("fifo-sdk", dict(override, sdk=dict(override["sdk"], path=str(fifo))), 1, "identity differs", 10)
    assert hashlib.sha256(receipt_path.read_bytes()).hexdigest() == installed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("driver", "toolchain", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True)
    log = root / "evidence"
    log.mkdir()
    doctor_controls(args.driver.resolve(strict=True), args.toolchain.resolve(strict=True), root, log)
    print(f"WASI doctor controls passed. Evidence is in {log}")


if __name__ == "__main__":
    main()

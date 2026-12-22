"""Verify the pinned WASI receipt through an installed, self-hosted Zeo compiler."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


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
    mutations = {
        "schema": {"schema": 2},
        "archive": {"runtime": dict(receipt["runtime"], archive_sha256="0" * 64)},
        "digest": {"runtime": dict(receipt["runtime"], sha256="0" * 64)},
        "sysroot": {
            "sysroot_files": [
                receipt["sysroot_files"][0],
                dict(receipt["sysroot_files"][1], sha256="0" * 64),
            ]
        },
    }
    for name, change in mutations.items():
        bad_receipt.write_text(json.dumps(dict(receipt, **change)), encoding="utf-8")
        run(log, f"doctor-bad-{name}", [driver, "doctor", "wasm"], root, broken_env, 1)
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

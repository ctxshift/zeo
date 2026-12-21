#!/usr/bin/env python3
"""Rebuild and regenerate a clean Windows x64 bootstrap closure."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import shutil
import tarfile
import tomllib

from c_emission_differential import ROOT, hashes, run


SEED_REVISION = "b5e698e39a356f5495461ce2b74c758d22140e81"
FLAGS = ["--profile", "iteration", "--runtime-checks", "on", "--target", "zeo-dev", "--locked"]
PACKAGE = Path("compiler/package.toml")
RETURNING_ARRAY = Path("benchmarks/fixtures/checked-ir/array-return.zeo")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def unpack(archive, checkout, cache):
    checkout.mkdir()
    with tarfile.open(archive) as contents:
        contents.extractall(checkout, filter="data")
    shutil.copytree(cache, checkout / "compiler/.zeo-packages")


def native_inputs(checkout):
    compiler = checkout / "compiler"
    lock = tomllib.loads((compiler / "package.lock").read_text(encoding="utf-8"))
    packages = [compiler]
    for package in lock["packages"]:
        if package["source"] == "registry:zeo":
            packages.append(compiler / ".zeo-packages/zeo" / package["name"] / package["version"])
    sources = []
    inputs = []
    for directory in packages:
        data = tomllib.loads((directory / "package.toml").read_text(encoding="utf-8"))
        host = data.get("c", {}).get("windows-x64", {})
        for name in data.get("common-sources", []) + data.get("native-sources", []) + host.get("sources", []):
            sources.append(directory / name)
        assets = data.get("native-assets", {}).get("windows-x64", {})
        for name in assets.get("link-inputs", []) + host.get("link-inputs", []):
            inputs.append(directory / name)
    return sources, inputs


def includes(checkout):
    return [f"/I{checkout / part}" for part in ("compiler/src/native", "src/codegen/runtime")]


def build_stage(out, cc, checkout, emitted, sources, input_libraries):
    out.mkdir()
    if Path(cc).stem.lower() == "cl":
        run(out, "c-driver", [cc, "/Bv"], status=None)
    else:
        run(out, "c-driver", [cc, "--version"])
    c_sources = sorted(emitted.glob("*.c")) + sources
    if len({path.stem for path in c_sources}) != len(c_sources):
        raise SystemExit("The closure contains colliding native object basenames")
    run(out, "compile", [cc, "/nologo", "/std:c17", "/O2", "/utf-8", "/c",
                         *includes(checkout), *c_sources], timeout=600)
    objects = [out / (path.stem + ".obj") for path in c_sources]
    if not all(path.is_file() for path in objects):
        raise SystemExit(f"Native compilation left a missing object in {out}")
    executable = out / "zeo-dev.exe"
    run(out, "link", [cc, "/nologo", *objects, *input_libraries, f"/Fe{executable}"])
    return executable, len(objects)


def regenerate(out, cc, executable, archive, cache, expected, env):
    checkout = out / "clean"
    unpack(archive, checkout, cache)
    emitted = checkout / "emitted"
    emitted.mkdir()
    help_text, _ = run(out, "help", [executable, "--help"], cwd=checkout, env=env)
    if b"Zeo compiler development driver" not in help_text:
        raise SystemExit(f"Unexpected stage executable help in {out}")
    run(out, "parse", [executable, "parse", RETURNING_ARRAY], cwd=checkout, env=env)
    run(out, "regenerate", [executable, "emit-c", PACKAGE, "emitted", *FLAGS],
        cwd=checkout, env=env, timeout=600)
    regenerated = hashes(emitted)
    (out / "regenerated.sha256.json").write_text(json.dumps(regenerated, indent=2), encoding="utf-8")
    if regenerated != expected:
        different = sorted(name for name in expected.keys() | regenerated.keys()
                           if expected.get(name) != regenerated.get(name))
        raise SystemExit(f"Regeneration differs in {out}: {', '.join(different)}")
    array_c = checkout / "array-c"
    array_c.mkdir()
    run(out, "emit-array", [executable, "emit-c", RETURNING_ARRAY, "array-c", "--profile",
                           "iteration", "--runtime-checks", "on"], cwd=checkout, env=env)
    array_exe = out / "array.exe"
    array_objects = out / "array-objects"
    array_objects.mkdir()
    run(out, "compile-array", [cc, "/nologo", "/std:c17", "/O2", *includes(checkout),
                              *sorted(array_c.glob("*.c")), f"/Fe{array_exe}"], cwd=array_objects)
    result = run(out, "run-array", [array_exe], env=env)
    if result != (b"", b""):
        raise SystemExit(f"Unexpected returning-array output in {out}")
    return {
        "array_sha256": digest(array_exe),
        "array_c": hashes(array_c),
        "regenerated": str((out / "regenerated.sha256.json").name),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", default="HEAD")
    parser.add_argument("--seed", required=True, type=Path)
    parser.add_argument("--seed-sha256", required=True)
    parser.add_argument("--package-cache", required=True, type=Path)
    parser.add_argument("--cc", required=True, action="append", help="MSVC or clang-cl command")
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    seed = args.seed.resolve(strict=True)
    if digest(seed) != args.seed_sha256.lower():
        raise SystemExit("Rust seed SHA-256 mismatch")
    cache = args.package_cache.resolve(strict=True)
    compilers = [shutil.which(command) for command in args.cc]
    if not all(compilers):
        raise SystemExit("Run with the requested C drivers available in the native toolchain environment")

    commit, _ = run(out, "revision", ["git", "rev-parse", "--verify", args.revision + "^{commit}"], cwd=ROOT)
    revision = commit.decode().strip()
    archive = out / "source.tar"
    run(out, "archive", ["git", "archive", "--format=tar", f"--output={archive}", revision], cwd=ROOT)
    checkout = out / "clean-seed"
    unpack(archive, checkout, cache)
    emitted = checkout / "emitted"
    emitted.mkdir()
    driver = checkout / "zeo-dev.exe"
    run(out, "seed-identity", [seed, "--build-info"])
    run(out, "seed-build", [seed, "build", PACKAGE, *FLAGS, "--linker", "system", "-o", driver],
        cwd=checkout, timeout=600)
    env = {**os.environ, "PATH": ""}
    run(out, "seed-emission", [driver, "emit-c", PACKAGE, "emitted", *FLAGS],
        cwd=checkout, env=env, timeout=600)
    expected = hashes(emitted)
    if not expected or not {"zeo_entry.c", "zeo_program.h", "zeo_unit_0.c"} <= expected.keys():
        raise SystemExit("Seed-built emission is incomplete")
    (out / "seed-emitted.sha256.json").write_text(json.dumps(expected, indent=2), encoding="utf-8")
    sources, libraries = native_inputs(checkout)
    locked_cache = checkout / "compiler/.zeo-packages"
    dependency_digests = {
        path.relative_to(locked_cache).as_posix(): digest(path)
        for path in sorted(locked_cache.rglob("*")) if path.is_file()
    }

    def replay(item):
        index, cc = item
        stage = out / f"native-{index}"
        executable, objects = build_stage(stage, cc, checkout, emitted, sources, libraries)
        result = regenerate(stage, cc, executable, archive, locked_cache, expected, env)
        return {
            "directory": stage.name, "c_driver": cc, "c_driver_sha256": digest(Path(cc)),
            "executable_sha256": digest(executable), "objects": objects, **result,
        }

    with ThreadPoolExecutor(max_workers=len(compilers)) as pool:
        stages = list(pool.map(replay, enumerate(compilers)))
    receipt = {
        "revision": revision, "archive_sha256": digest(archive), "seed_revision": SEED_REVISION,
        "seed_sha256": digest(seed), "seed_built_driver_sha256": digest(driver),
        "lock_sha256": digest(checkout / "compiler/package.lock"), "flags": FLAGS,
        "generated": expected, "linked_stages": stages, "locked_payload": dependency_digests,
    }
    (out / "replay.json").write_text(json.dumps(receipt, indent=2), encoding="utf-8")
    print(f"{len(expected)} matching artifacts from the seed-built driver and {len(stages)} linked stages")


if __name__ == "__main__":
    main()

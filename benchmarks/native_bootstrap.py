#!/usr/bin/env python3
"""Qualify a Windows x64 Zeo compiler from independent archived checkouts."""

import argparse
import json
import os
from pathlib import Path
import shutil
import time

from c_emission_differential import ROOT, hashes, run
from c_emission_replay import FLAGS, PACKAGE, SEED_REVISION, digest, native_inputs, unpack

FIXTURE = Path("tests/fixtures/native-bootstrap")


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def save(path, data):
    path.write_text(json.dumps(data, indent=2), encoding="utf-8")


def invoke(out, label, argv, **kwargs):
    started = time.perf_counter()
    try:
        return run(out, label, argv, **kwargs)
    finally:
        path = out / f"{label}.json"
        if path.is_file():
            data = json.loads(path.read_text(encoding="utf-8"))
            data.update(seconds=time.perf_counter() - started, executable_sha256=digest(Path(argv[0])))
            save(path, data)


def archive(out, label, revision, git):
    commit, _ = invoke(out, f"{label}-revision", [git, "rev-parse", revision + "^{commit}"], cwd=ROOT)
    path = out / f"{label}.tar"
    invoke(out, f"{label}-archive", [git, "archive", "--format=tar", f"--output={path}", commit.decode().strip()],
           cwd=ROOT)
    return path, commit.decode().strip()


def emit(out, label, checkout, driver, env):
    emitted = checkout / "c"
    emitted.mkdir()
    invoke(out, label, [driver, "emit-c", PACKAGE, "c", *FLAGS], cwd=checkout, env=env, timeout=900)
    payload = hashes(emitted)
    require({"zeo_program.h", "zeo_entry.c", "zeo_unit_0.c"} <= payload.keys(), f"{label} emitted incomplete C")
    save(out / f"{label}.sha256.json", payload)
    return emitted, payload


def stage_zero(out, checkout, emitted, cc, env):
    stage = out / "snapshot"
    stage.mkdir()
    sources, libraries = native_inputs(checkout)
    sources = sorted(emitted.glob("*.c")) + sources
    require(len({path.stem for path in sources}) == len(sources), "Duplicate snapshot unit names")
    includes = [f"/I{checkout / part}" for part in ("compiler/src/native", "src/codegen/runtime")]
    invoke(stage, "compile", [cc, "/nologo", "/std:c17", "/utf-8", "/O2", "/c",
                              *includes, *sources], env=env, timeout=900)
    objects = [stage / f"{path.stem}.obj" for path in sources]
    require(all(path.is_file() for path in objects), "Missing snapshot objects")
    image = stage / "zeo-dev.exe"
    invoke(stage, "link", [cc.with_name("link.exe"), "/NOLOGO", "/MACHINE:X64", "/INCREMENTAL:NO",
                           "/Brepro", f"/OUT:{image}", *objects, *libraries], env=env)
    return image, {path.relative_to(checkout).as_posix(): digest(path) for path in sources + libraries}


def build(out, label, checkout, driver, env):
    image = checkout / "bin/zeo-dev.exe"
    invoke(out, label, [driver, "build", PACKAGE, *FLAGS, "--linker", "system", "--explain", "-o", image],
           cwd=checkout, env=env, timeout=1200)
    require(image.is_file(), f"{label} did not publish a compiler")
    return image


def fixture(out, checkout, driver, env):
    package = FIXTURE / "package.toml"
    image = checkout / "bin/witness.exe"
    env = {**env, "ZEO_WITNESS_BIAS": "2"}

    def cli(label, *args, status=0):
        return invoke(out, label, [driver, *args], cwd=checkout, env=env, status=status)

    def execute(label):
        stdout, _ = invoke(out, label, [image], cwd=checkout, env=env)
        return stdout.splitlines()

    action = [package, "--locked", "--runtime-root", checkout, "-o", image, "--explain"]
    cli("fixture-check", "check", package, "--locked")
    cli("fixture-test", "test", package, "--locked")
    first, _ = cli("fixture-clean", "build", *action)
    require(b"native compile " in first, "Clean build did not compile objects")
    clean = digest(image)
    warm, _ = cli("fixture-warm", "build", *action)
    require(b"native cache hit " in warm and b"native compile " not in warm, "Warm build missed the object cache")
    require(digest(image) == clean, "Clean and warm fixture images differ")
    stdout, _ = cli("fixture-run", "run", *action, "--", "user argument")
    require(stdout.splitlines()[-2:] == [b"42", b"user argument"], "Unexpected run output")

    cache = image.parent / ".zeo-cache/zeo-native-v1"
    fixture_entries = set(cache.iterdir())
    # The caller gives this fixture its own output parent and cache.
    entry = sorted(fixture_entries)[0]
    original = entry.read_bytes()
    entry.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
    repaired, _ = cli("fixture-cache-corruption", "build", *action)
    require(b"native compile " in repaired and digest(image) == clean, "Corrupt cache record was not repaired")

    header = checkout / FIXTURE / "native/include/witness.h"
    header.write_text("#define WITNESS_OFFSET 5\n", encoding="utf-8")
    cli("fixture-header-edit", "build", *action)
    require(execute("fixture-header-image") == [b"45"], "Native header edit did not reach the image")
    failed, _ = cli("fixture-failing-test", "test", package, "--locked", status=1)
    require(b"FAILED the generated answer includes" in failed and b"ok the test process continues" in failed,
            "Named tests did not report the failing assertion and continue")
    dependency = checkout / FIXTURE / "offset/src/value.zeo"
    dependency.write_text("pub fn value() -> i32 { return 5; }\n", encoding="utf-8")
    template = checkout / FIXTURE / "templates/answer.inc"
    template.write_text("40\n", encoding="utf-8")
    cli("fixture-dependency-edit", "build", *action)
    require(execute("fixture-edited-image") == [b"52"], "Dependency or template edit did not reach the image")
    published = digest(image)
    header.write_text("#error fixture compile failure\n", encoding="utf-8")
    stdout, stderr = cli("fixture-failed-run", "run", *action, status=1)
    require(b"fixture compile failure" in stdout + stderr and b"52" not in stdout.splitlines(),
            "Failed build did not report the C error or launched the stale image")
    require(published == digest(image), "Failed build changed the published image")
    missing, _ = invoke(out, "fixture-no-toolchain", [driver, "run", *action],
                        cwd=checkout, env={**env, "PATH": ""}, status=1)
    require(b"52" not in missing.splitlines() and published == digest(image),
            "A build without the C toolchain changed or ran the published image")
    save(out / "fixture.sha256.json", {"clean": clean, "edited": published})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", default="HEAD")
    parser.add_argument("--uplift-revision", required=True)
    parser.add_argument("--seed", required=True, type=Path)
    parser.add_argument("--seed-sha256", required=True)
    parser.add_argument("--package-cache", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    seed = args.seed.resolve(strict=True)
    require(digest(seed) == args.seed_sha256.lower(), "Unexpected Rust seed SHA-256")
    cc_name = shutil.which("cl.exe")
    require(cc_name, "Run through mise run toolchain with Windows x64 MSVC")
    cc = Path(cc_name)
    git = Path(shutil.which("git"))
    cache = args.package_cache.resolve(strict=True)
    system = Path(os.environ["SystemRoot"])
    env = {key: os.environ[key] for key in (
        "SystemRoot", "WINDIR", "TEMP", "TMP", "INCLUDE", "LIB", "LIBPATH", "VSCMD_ARG_TGT_ARCH",
    ) if key in os.environ}
    env["PATH"] = os.pathsep.join([str(cc.parent), str(system / "System32")])
    require(not any(shutil.which(name, path=env["PATH"]) for name in ("cargo.exe", "rustc.exe", "zeo.exe")),
            "A fallback executable is on the bootstrap PATH")
    offline = {**env, "PATH": ""}
    invoke(out, "cl-version", [cc, "/Bv"], status=None, env=env)
    version, error = invoke(out, "link-version", [cc.with_name("link.exe"), "/?"], status=None, env=env)
    require(b"Linker Version" in version + error, "Could not record MSVC linker version")
    invoke(out, "seed-identity", [seed, "--build-info"], env=env)
    save(out / "toolchain-environment.json", env)

    uplift_tar, uplift_revision = archive(out, "uplift", args.uplift_revision, git)
    candidate_tar, revision = archive(out, "candidate", args.revision, git)
    uplift = out / "uplift"
    unpack(uplift_tar, uplift, cache)
    generator = uplift / "zeo-dev.exe"
    invoke(out, "seed-build", [seed, "build", PACKAGE, *FLAGS, "--linker", "system", "-o", generator],
           cwd=uplift, env=env, timeout=900)
    checkout = out / "source"
    unpack(candidate_tar, checkout, cache)
    emitted, original = emit(out, "snapshot-c", checkout, generator, offline)
    stage0, native = stage_zero(out, checkout, emitted, cc, env)

    first, second = out / "first", out / "second"
    unpack(candidate_tar, first, cache)
    unpack(candidate_tar, second, cache)
    stage1 = build(out, "stage0-build", first, stage0, env)
    stage2 = build(out, "stage1-build", second, stage1, env)
    invoke(out, "stage2-check", [stage2, "check", PACKAGE, "--target", "zeo-dev", "--locked"],
           cwd=second, env=offline, timeout=900)
    _, c1 = emit(out, "stage1-c", first, stage1, offline)
    altered_dir, c2 = emit(out, "stage2-c", second, stage2, offline)
    require(original == c1 == c2, "Generated C differs across stages")
    altered = altered_dir / "zeo_entry.c"
    with altered.open("ab") as stream:
        stream.write(b"\n/* deliberate qualification mismatch */\n")
    require(hashes(altered_dir) != c1, "Deliberate snapshot mismatch went undetected")
    altered.write_bytes((first / "c/zeo_entry.c").read_bytes())
    witness = out / "witness"
    unpack(candidate_tar, witness, cache)
    fixture(out, witness, stage2, env)
    locked = checkout / "compiler/.zeo-packages"
    save(out / "bootstrap.json", {
        "candidate_revision": revision,
        "source_archive_sha256": digest(candidate_tar),
        "uplift_revision": uplift_revision,
        "uplift_archive_sha256": digest(uplift_tar),
        "seed_revision": SEED_REVISION,
        "seed_sha256": digest(seed),
        "compiler_images": {p.relative_to(out).as_posix(): digest(p) for p in (generator, stage0, stage1, stage2)},
        "msvc_sha256": {n: digest(cc.with_name(n)) for n in ("cl.exe", "c1.dll", "c2.dll", "link.exe")},
        "locked_payload": {p.relative_to(locked).as_posix(): digest(p) for p in locked.rglob("*") if p.is_file()},
        "compiler_lock_sha256": digest(checkout / "compiler/package.lock"),
        "snapshot_native_inputs": native,
        "runtime_sources": {
            p.relative_to(checkout).as_posix(): digest(p)
            for folder in ("compiler/src/native", "src/codegen/runtime")
            for p in sorted((checkout / folder).rglob("*")) if p.is_file()
        },
        "generated_c": original,
        "mismatch_rejected": True,
    })
    print(f"Qualified {len(original)} generated C artifacts. See {out / 'bootstrap.json'}.")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Qualify a Windows x64 Zeo compiler from independent archived checkouts."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

from c_emission_differential import ROOT, hashes, run
from c_emission_replay import FLAGS, PACKAGE, SEED_REVISION, digest, native_inputs, unpack

FIXTURE = Path("tests/fixtures/native-bootstrap")
PINNED_SEED_SHA256 = "97839379ac8fbb9f2db1b3175ce7cfb09d7ec904258d56c40f00ac64066b2d40"
COMPILER_TESTS = {
    b"ok span locations count scalars and preserve byte offsets",
    b"ok spans reject invalid ranges and allow empty sources",
    b"ok syntax stores operator order and parentheses with byte ranges",
    b"ok parser recovery discards a failed declaration and preserves the next one",
    b"ok SHA-256 hashes empty and split input",
}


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


def build(out, label, checkout, driver, env, image_name="zeo-dev.exe"):
    image = checkout / "bin" / image_name
    invoke(out, label, [driver, "build", PACKAGE, *FLAGS, "--linker", "system", "--explain", "-o", image],
           cwd=checkout, env=env, timeout=1200)
    require(image.is_file(), f"{label} did not publish a compiler")
    return image


def fixture(out, checkout, driver, env, ordinary_path, cc):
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
    _, first = cli("fixture-clean", "build", *action)
    require(b"native compile " in first, "Clean build did not compile objects")
    clean = digest(image)
    _, warm = cli("fixture-warm", "build", *action)
    require(b"native cache hit " in warm and b"native compile " not in warm, "Warm build missed the object cache")
    require(digest(image) == clean, "Clean and warm fixture images differ")
    stdout, _ = cli("fixture-run", "run", *action, "--", "user argument")
    require(stdout.splitlines() == [b"42", b"user argument"], "Unexpected run output")
    for label, path in [
        ("fixture-ordinary-path", ordinary_path),
        ("fixture-long-path", (str(checkout / "unused-path") + os.pathsep) * 64 + env["PATH"]),
    ]:
        if label == "fixture-long-path":
            require(len(path.encode("utf-8")) > 4096 and path.index(str(cc.parent)) > 4096,
                    "Long PATH did not place MSVC beyond the old limit")
        stdout, _ = invoke(out, label, [driver, "run", *action], cwd=checkout, env={**env, "PATH": path})
        require(stdout.splitlines() == [b"42"], f"{label} failed discovery or polluted program stdout")
    save(out / "path-lengths.json", {"ordinary_bytes": len(ordinary_path.encode("utf-8")),
                                     "long_bytes": len(path.encode("utf-8"))})
    negative = checkout / "negative.zeo"
    negative.write_text("fn main() -> i32 { return -7; }\n", encoding="utf-8")
    stdout, _ = cli("fixture-negative-exit", "run", negative, "-o", checkout / "bin/negative.exe",
                    "--no-cache", status=2**32 - 7)
    require(stdout == b"", "The toolchain wrote to the program's stdout")

    cache = image.parent / ".zeo-cache/zeo-native-v2"
    fixture_entries = set(cache.iterdir())
    # The caller gives this fixture its own output parent and cache.
    entry = sorted(fixture_entries)[0]
    original = entry.read_bytes()
    entry.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
    _, repaired = cli("fixture-cache-corruption", "build", *action)
    require(b"native compile " in repaired and digest(image) == clean, "Corrupt cache record was not repaired")

    header = checkout / FIXTURE / "native/include/witness.h"
    clean_entries = set(cache.iterdir())
    header.write_text("#define WITNESS_OFFSET 8\n", encoding="utf-8")
    _, edited = cli("fixture-cache-key-edit", "build", *action)
    require(execute("fixture-cache-key-image") == [b"48"], "Edited offset did not reach the image")
    new_entries = set(cache.iterdir()) - clean_entries
    require(edited.count(b"native compile ") == 1 and len(new_entries) == 1, "Expected a single native cache miss")
    key_eight = new_entries.pop()

    # In a fresh cache for offset eight the old offset-two key is absent.
    alternate = checkout / "offset-eight"
    cli("fixture-cache-key-isolation", "build", package, "--locked", "--runtime-root", checkout,
        "-o", alternate / "witness.exe")
    current_keys = {p.name for p in (alternate / ".zeo-cache/zeo-native-v2").iterdir()}
    old_records = [p for p in clean_entries if p.name not in current_keys]
    require(len(old_records) == 1, "Unable to isolate the offset-two record")
    intact = old_records[0].read_bytes()
    require(intact[:64] == old_records[0].name.encode(), "Cache record omitted its key")
    key_eight.write_bytes(intact)
    _, repaired = cli("fixture-cache-key-mismatch", "build", *action)
    require(repaired.count(b"native compile ") == 1 and execute("fixture-cache-key-repaired-image") == [b"48"],
            "An intact record stored under the wrong key was reused")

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
    header.write_text("#define WITNESS_OFFSET 5\n", encoding="utf-8")
    for label, missing_env in [
        ("fixture-empty-path", {**env, "PATH": ""}),
        ("fixture-missing-path", {key: value for key, value in env.items() if key != "PATH"}),
        ("fixture-missing-tools", {**env, "PATH": str(checkout)}),
    ]:
        stdout, stderr = invoke(out, label, [driver, "run", *action], cwd=checkout, env=missing_env, status=1)
        require(stdout == b"" and b"could not find the Windows x64 MSVC toolchain on PATH" in stderr
                and published == digest(image), f"{label} changed or ran the image, or failed without a toolchain diagnostic")
    save(out / "fixture.sha256.json", {"clean": clean, "edited": published})
    library_fixture(out, checkout, driver, env, cc, action, image)


def library_fixture(out, checkout, driver, env, cc, action, image):
    package = checkout / FIXTURE
    dependency = package / "offset"
    manifest = dependency / "package.toml"
    witness = package / "src/native/witness.c"
    with manifest.open("a", encoding="utf-8") as stream:
        stream.write('\n[c.windows-x64]\nlink-inputs = ["offset.lib"]\n')
    data = witness.read_bytes().replace(b"return WITNESS_OFFSET;", b"return WITNESS_OFFSET + witness_library();")
    witness.write_bytes(b"#include <stdint.h>\nint32_t witness_library(void);\n" + data)
    library = dependency / "offset.lib"

    def make_library(value):
        source = dependency / "library.c"
        obj = dependency / "library.obj"
        source.write_text(f"int witness_library(void) {{ return {value}; }}\n", encoding="utf-8")
        invoke(out, f"library-compile-{value}", [cc, "/nologo", "/c", f"/Fo{obj}", source], cwd=dependency, env=env)
        invoke(out, f"library-archive-{value}", [cc.with_name("lib.exe"), "/nologo", f"/OUT:{library}", obj],
               cwd=dependency, env=env)

    argv = [driver, "run", *action]
    make_library(3)
    old = library.read_bytes()
    stdout, _ = invoke(out, "library-first", argv, cwd=checkout, env=env)
    require(stdout.splitlines() == [b"55"], "Initial dependency library was not linked")
    make_library(9)
    stdout, _ = invoke(out, "library-edit", argv, cwd=checkout, env=env)
    require(stdout.splitlines() == [b"61"], "Edited dependency library was not linked")
    prior = digest(image)
    replacement = library.with_suffix(".replacement")
    replacement.write_bytes(old)
    label = "library-changed-during-verification"
    started = time.perf_counter()
    changed = False
    with (out / f"{label}.stdout").open("wb") as stdout, (out / f"{label}.stderr").open("wb") as stderr:
        with subprocess.Popen(argv, cwd=checkout, env=env, stdout=stdout, stderr=stderr) as child:
            deadline = time.monotonic() + 30
            while child.poll() is None and time.monotonic() < deadline:
                if any(image.parent.glob(".zeo-build-*/verify.i")):
                    replacement.replace(library)
                    changed = True
                    break
                time.sleep(0.002)
            try:
                child.wait(timeout=30)
            except subprocess.TimeoutExpired:
                child.kill()
                raise
    save(out / f"{label}.json", {"argv": [str(arg) for arg in argv], "cwd": str(checkout),
                                  "exit": child.returncode, "changed_during_verification": changed,
                                  "seconds": time.perf_counter() - started, "executable_sha256": digest(driver),
                                  "prior_image_sha256": prior, "resulting_image_sha256": digest(image)})
    require(changed and child.returncode == 1 and prior == digest(image) and (out / f"{label}.stdout").stat().st_size == 0
            and b"native C inputs changed during the build" in (out / f"{label}.stderr").read_bytes(),
            "A library edit during verification did not prevent output publication or execution")
    stdout, _ = invoke(out, "library-restored", argv, cwd=checkout, env=env)
    require(stdout.splitlines() == [b"55"], "The next build did not use the library's current bytes")


def compiler_tests(out, archive_path, cache, driver, env):
    checkout = out / "compiler-tests"
    unpack(archive_path, checkout, cache)
    stdout, _ = invoke(out, "stage2-compiler-tests", [driver, "test", PACKAGE, *FLAGS], cwd=checkout, env=env,
                       timeout=1200)
    lines = stdout.splitlines()
    require(len(lines) == 5 and set(lines) == COMPILER_TESTS, "The rebuilt compiler did not pass all five package tests")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", default="HEAD")
    parser.add_argument("--uplift-revision", required=True)
    parser.add_argument("--seed", required=True, type=Path)
    parser.add_argument("--seed-sha256", required=True)
    parser.add_argument("--package-cache", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    seed = args.seed.resolve(strict=True)
    require(args.seed_sha256.lower() == PINNED_SEED_SHA256,
            "The requested SHA-256 does not identify the pinned Windows x64 Rust seed")
    require(digest(seed) == PINNED_SEED_SHA256, "Unexpected Rust seed SHA-256")
    out = args.out.resolve()
    out.mkdir(parents=True)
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
    with ThreadPoolExecutor(max_workers=4) as pool:
        check = pool.submit(invoke, out, "stage2-check", [stage2, "check", PACKAGE, "--target", "zeo-dev", "--locked"],
                            cwd=second, env=offline, timeout=900)
        c1_job = pool.submit(emit, out, "stage1-c", first, stage1, offline)
        c2_job = pool.submit(emit, out, "stage2-c", second, stage2, offline)
        tests = pool.submit(compiler_tests, out, candidate_tar, cache, stage2, env)
        warm_job = pool.submit(build, out, "stage0-warm", first, stage0, env, "warm.exe")
        check.result()
        _, c1 = c1_job.result()
        altered_dir, c2 = c2_job.result()
        tests.result()
        warm = warm_job.result()
    warm_log = (out / "stage0-warm.stderr").read_bytes()
    object_count = sum(name.endswith(".c") for name in native)
    cache_hits = warm_log.count(b"native cache hit ")
    require(cache_hits == object_count and b"native compile " not in warm_log and digest(warm) == digest(stage1),
            "Warm self-build did not reuse the complete closure or reproduce the image")
    require(original == c1 == c2, "Generated C differs across stages")
    altered = altered_dir / "zeo_entry.c"
    with altered.open("ab") as stream:
        stream.write(b"\n/* deliberate qualification mismatch */\n")
    require(hashes(altered_dir) != c1, "Deliberate snapshot mismatch went undetected")
    altered.write_bytes((first / "c/zeo_entry.c").read_bytes())
    witness = out / "witness"
    unpack(candidate_tar, witness, cache)
    fixture(out, witness, stage2, env, os.environ["PATH"], cc)
    locked = checkout / "compiler/.zeo-packages"
    save(out / "bootstrap.json", {
        "candidate_revision": revision,
        "source_archive_sha256": digest(candidate_tar),
        "uplift_revision": uplift_revision,
        "uplift_archive_sha256": digest(uplift_tar),
        "seed_revision": SEED_REVISION,
        "seed_sha256": digest(seed),
        "seed_identity": "matched pinned Windows x64 seed digest",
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
        "compiler_tests": len(COMPILER_TESTS),
        "warm_self_build": {"cache_hits": cache_hits, "image_sha256": digest(warm)},
        "mismatch_rejected": True,
    })
    print(f"Qualified {len(original)} generated C artifacts. See {out / 'bootstrap.json'}.")


if __name__ == "__main__":
    main()

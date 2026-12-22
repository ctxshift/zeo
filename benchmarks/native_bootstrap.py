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
from compiler_differential import copy_fixture, diagnostic_value, inventory, proof_payload

FIXTURE = Path("tests/fixtures/native-bootstrap")
PINNED_SEED_SHA256 = "97839379ac8fbb9f2db1b3175ce7cfb09d7ec904258d56c40f00ac64066b2d40"
COMPILER_TESTS = {
    b"PASS source::source_test::span locations count scalars and preserve byte offsets",
    b"PASS source::source_test::spans reject invalid ranges and allow empty sources",
    b"PASS parser::cursor_test::syntax stores operator order and parentheses with byte ranges",
    b"PASS parser::cursor_test::parser recovery discards a failed declaration and preserves the next one",
    b"PASS resolver::digest_test::SHA-256 hashes empty and split input",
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


def installed_fixture(out, checkout, driver, env):
    installed = out / "installed"
    bin_directory = installed / "bin"
    bin_directory.mkdir(parents=True)
    installed_compiler = bin_directory / driver.name
    shutil.copyfile(driver, installed_compiler)
    runtime = installed / "share/zeo/source"
    for relative in ("compiler/src/native", "src/codegen/runtime", "verification/lean"):
        shutil.copytree(checkout / relative, runtime / relative)

    consumer = out / "installed-consumer"
    consumer.mkdir()
    source = consumer / "app.zeo"
    source.write_text("fn main() -> i32 { return 42; }\n", encoding="utf-8")
    installed_image = consumer / "output/app.exe"
    isolated_cache = consumer / "cache"
    build_args = ["build", "--cache-dir", "cache", "app.zeo", "-o", installed_image, "--explain"]
    for label in ("cold", "warm"):
        _, stderr = invoke(out, f"installed-build-{label}", [installed_compiler, *build_args], cwd=consumer, env=env)
        event = b"native compile " if label == "cold" else b"native cache hit "
        unexpected = b"native cache hit " if label == "cold" else b"native compile "
        require(event in stderr and unexpected not in stderr, f"Unexpected installed {label} cache behavior")
        invoke(out, f"installed-image-{label}", [installed_image], cwd=consumer, env=env, status=42)
    require((isolated_cache / "zeo-native-v2").is_dir(), "Explicit cache did not receive the records")
    require(not (installed_image.parent / ".zeo-cache").exists(), "Build also wrote to the default cache")

    invoke(out, "installed-run-leading", [installed_compiler, "run", "--cache-dir", "cache", "app.zeo",
                                          "--", "--cache-dir"], cwd=consumer, env=env, status=42)
    previous = digest(installed_image)
    source.write_text("fn main() -> i32 { return 43; }\n", encoding="utf-8")
    for label, flags in {
        "cache-first": ("--cache-dir", "conflict", "--no-cache"),
        "no-cache-first": ("--no-cache", "--cache-dir", "conflict"),
        "cache-at-image": ("--cache-dir", installed_image),
        "cache-under-image": ("--cache-dir", installed_image / "cache"),
    }.items():
        invoke(out, f"installed-{label}", [installed_compiler, "build", "app.zeo", "-o", installed_image, *flags],
               cwd=consumer, env=env, status=1)
        require(digest(installed_image) == previous, "Invalid cache options replaced an existing output")
    cache_root = consumer / "unused-cache/zeo-native-v2"
    invoke(out, "installed-cache-root-at-image", [installed_compiler, "build", "app.zeo", "-o", cache_root,
                                                  "--cache-dir", cache_root.parent],
           cwd=consumer, env=env, status=1)
    require(not cache_root.parent.exists(), "Build created a cache root at its output path")

    source_bytes = source.read_bytes()
    for label, flags in {
        "path-first": ("app.zeo", "-o", "./app.zeo"),
        "output-first": ("-o", "./app.zeo", "app.zeo"),
    }.items():
        invoke(out, f"installed-source-{label}", [installed_compiler, "build", *flags],
               cwd=consumer, env=env, status=1)
        require(source.read_bytes() == source_bytes, "Build replaced its source input")
    invoke(out, "installed-run-source-alias", [installed_compiler, "run", "app.zeo", "-o", "./app.zeo"],
           cwd=consumer, env=env, status=1)
    require(source.read_bytes() == source_bytes, "Run replaced its source input")

    absent = consumer / "output/new.exe"
    invoke(out, "installed-overlap-absent", [installed_compiler, "build", "app.zeo", "-o", absent,
                                              "--cache-dir", absent / "cache"],
           cwd=consumer, env=env, status=1)
    require(not absent.exists() and not (consumer / "conflict").exists(), "Invalid options created directories")

    broken = out / "incomplete-install"
    (broken / "bin").mkdir(parents=True)
    (broken / "share/zeo").mkdir(parents=True)
    (broken / "share/zeo/distribution.json").write_text("{}", encoding="utf-8")
    broken_compiler = broken / "bin" / driver.name
    shutil.copyfile(driver, broken_compiler)
    _, stderr = invoke(out, "installed-incomplete", [broken_compiler, "build", source, "-o", installed_image],
                       cwd=checkout, env=env, status=1)
    require(b"native runtime headers are missing" in stderr and digest(installed_image) == previous,
            "An incomplete installation used the checkout runtime or changed the prior image")

    for name in ("first", "second"):
        package = consumer / name
        module = package / "src/app"
        module.mkdir(parents=True)
        (module / "main.zeo").write_text(f'fn main() -> i32 {{ return 0; }}\ntest "{name}" {{}}\n', encoding="utf-8")
        manifest = package / "package.toml"
        write_emission_manifest(manifest)
        invoke(out, f"installed-test-{name}", [installed_compiler, "test", manifest], cwd=consumer, env=env)
        require((package / "build/tests/app-test.exe").is_file(), "Test image escaped its package")
    require(not (consumer / "build/tests/app-test.exe").exists(), "Packages shared an output directory")
    package = consumer / "first"
    manifest = package / "package.toml"
    manifest_bytes = manifest.read_bytes()
    for label, flags in {
        "path-first": ("package.toml", "-o", "./package.toml"),
        "output-first": ("-o", "./package.toml", "package.toml"),
    }.items():
        invoke(out, f"installed-manifest-{label}", [installed_compiler, "build", *flags],
               cwd=package, env=env, status=1)
        require(manifest.read_bytes() == manifest_bytes, "Build replaced its input manifest")
    invoke(out, "installed-test-manifest-alias", [installed_compiler, "test", "package.toml", "-o", "./package.toml"],
           cwd=package, env=env, status=1)
    require(manifest.read_bytes() == manifest_bytes, "Test replaced its input manifest")
    invoke(out, "installed-explicit-empty", [installed_compiler, "build", "", "-o", installed_image],
           cwd=package, env=env, status=1)
    require(digest(installed_image) == previous, "Build treated an explicit empty input as the default manifest")
    invoke(out, "installed-test-cache-dir", [installed_compiler, "test", consumer / "first/package.toml",
                                             "--cache-dir", "test-cache"], cwd=consumer, env=env, status=1)
    require(not (consumer / "test-cache").exists(), "Test accepted a build-only cache directory")

    (consumer / "test.zeo").write_text('test "installed smoke" {}\n', encoding="utf-8")
    invoke(out, "installed-test", [installed_compiler, "test", "test.zeo"], cwd=consumer, env=env)
    require((consumer / "build/tests/test-test.exe").is_file(), "Default test image left build/tests")

    first_output = consumer / "first-output.exe"
    first_output.write_bytes(b"prior output")
    final_output = consumer / "final-output.exe"
    invoke(out, "installed-build-repeated-output", [installed_compiler, "build", "-o", first_output, "app.zeo",
                                                   "-o", final_output], cwd=consumer, env=env)
    require(first_output.read_bytes() == b"prior output", "Build changed the superseded output")
    invoke(out, "installed-build-final-image", [final_output], cwd=consumer, env=env, status=43)
    prior_image = digest(final_output)
    for command, source_name in (("run", "app.zeo"), ("test", "test.zeo")):
        invoke(out, f"installed-{command}-repeated-output",
               [installed_compiler, command, "-o", first_output, source_name, "-o", final_output],
               cwd=consumer, env=env, status=1)
        require(first_output.read_bytes() == b"prior output" and digest(final_output) == prior_image,
                f"{command} replaced a destination after duplicate -o")
    resolved_input_fixture(out, installed_compiler, package, env)
    return installed_compiler


def resolved_input_fixture(out, driver, package, env):
    module = package / "src/app"
    main = module / "main.zeo"
    sibling = module / "sibling.zeo"
    sibling.write_text("fn sibling_answer() -> i32 { return 42; }\n", encoding="utf-8")
    alias = package / "sibling-alias.zeo"
    os.link(sibling, alias)
    for command in ("build", "run", "test", "emit-c"):
        for name, source in (("main", main), ("sibling", sibling), ("alias", alias)):
            original = source.read_bytes()
            arguments = [("package.toml", "-o", source)]
            if command != "emit-c":
                arguments.append(("-o", source, "package.toml"))
            for order, flags in enumerate(arguments):
                _, stderr = invoke(out, f"resolved-{command}-{name}-{order}", [driver, command, *flags],
                                   cwd=package, env=env, status=1)
                require(b"output must differ from the source file" in stderr and source.read_bytes() == original,
                        f"{command} failed to protect a resolved Zeo source")

    configuration = package / "package.toml"
    manifest = configuration.read_text(encoding="utf-8")
    configuration.write_text(manifest.replace("manifest-version = 1\n",
                                              'manifest-version = 1\ncommon-sources = ["src/helper.c"]\n') +
                             '\n[native-assets.windows-x64]\nlink-inputs = ["src/asset.obj"]\n', encoding="utf-8")
    native_source = package / "src/helper.c"
    native_source.write_bytes(b"int helper(void) { return 7; }\n")
    asset_source = package / "asset.c"
    asset_source.write_bytes(b"int witness_asset(void) { return 1; }\n")
    asset = package / "src/asset.obj"
    cc = shutil.which("cl.exe", path=env["PATH"])
    require(cc, "MSVC is required for the resolved native input fixture")
    invoke(out, "resolved-compile-asset", [cc, "/nologo", "/c", asset_source, f"/Fo{asset}"], cwd=package, env=env)
    for label, target, message in (
        ("native-source", native_source, b"native source files"),
        ("link-input", asset, b"every link input"),
    ):
        original = target.read_bytes()
        _, stderr = invoke(out, f"resolved-{label}", [driver, "build", "package.toml", "-o", target],
                           cwd=package, env=env, status=1)
        require(message in stderr and target.read_bytes() == original, f"Build failed to protect its {label}")
    destination = package / "noncollision.exe"
    original = native_source.read_bytes()
    invoke(out, "resolved-native-noncollision", [driver, "build", "-o", native_source, "package.toml", "-o", destination],
           cwd=package, env=env)
    require(native_source.read_bytes() == original, "Build overwrote a native input named by a superseded -o")
    invoke(out, "resolved-native-image", [destination], cwd=package, env=env)


def write_emission_manifest(path):
    path.write_text(
        'manifest-version = 1\n[package]\nname = "emit-witness"\nversion = "0.1.0"\n'
        'source-root = "src"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n',
        encoding="utf-8",
    )


def emission_fixture(out, checkout, driver, env, cc):
    consumer = out / "emit-consumer"
    consumer.mkdir()
    source = consumer / "main.zeo"
    source.write_text("fn main() -> i32 { return 42; }\n", encoding="utf-8")
    manifest = consumer / "package.toml"
    write_emission_manifest(manifest)
    module = consumer / "src/app"
    module.mkdir(parents=True)
    shutil.copyfile(source, module / "main.zeo")

    actions = {
        "loose": (source, consumer / "loose.c", ()),
        "package": (manifest, consumer / "units", ("--target", "app")),
    }
    for kind, (entry, destination, flags) in actions.items():
        command = [driver, "emit-c", entry, "-o", destination, *flags,
                   "--runtime-checks", "on", "--cache-dir", "cache"]
        invoke(out, f"emit-{kind}", command, cwd=consumer, env=env)
        require(destination.is_file() if kind == "loose" else destination.is_dir(),
                f"{kind} used the wrong output shape")
        units = sorted(destination.glob("*.c")) if kind == "package" else [destination]
        require(bool(units), f"{kind} emission produced no C")
        image = consumer / f"{kind}.exe"
        include_args = [f"/I{checkout / part}" for part in ("compiler/src/native", "src/codegen/runtime")]
        invoke(out, f"emit-{kind}-compile", [cc, "/nologo", "/std:c17", *include_args, *units, f"/Fe{image}"],
               cwd=consumer, env=env)
        invoke(out, f"emit-{kind}-image", [image], cwd=consumer, env=env, status=42)

    marker = consumer / "keep.c"
    marker.write_bytes(b"prior C output\n")
    original_marker = marker.read_bytes()
    for label, suffix in {
        "duplicate": ("-o", "first.c", "-o", marker),
        "no-cache": ("-o", marker, "--no-cache"),
        "runtime-root": ("-o", marker, "--runtime-root", "missing"),
    }.items():
        invoke(out, f"emit-reject-{label}", [driver, "emit-c", source, *suffix], cwd=consumer, env=env, status=1)
        require(marker.read_bytes() == original_marker and not (consumer / "first.c").exists(),
                "Invalid C emission options changed a publication")
    invoke(out, "emit-reject-empty", [driver, "emit-c", "", "-o", marker], cwd=consumer, env=env, status=1)
    require(marker.read_bytes() == original_marker, "An explicit empty emit-c input changed a publication")
    shutil.copyfile(source, consumer / "-leading.zeo")
    invoke(out, "emit-leading-hyphen", [driver, "emit-c", "-leading.zeo", "-o", "leading.c",
                                       "--package-cache", "unused-packages"], cwd=consumer, env=env)
    require((consumer / "leading.c").is_file(), "emit-c did not accept a hyphenated loose filename")
    for label, trailing in (("slash", "fresh/"), ("backslash", "freshb\\")):
        invoke(out, f"emit-directory-{label}", [driver, "emit-c", manifest, "-o", trailing],
               cwd=consumer, env=env)
        require((consumer / trailing[:-1]).is_dir(), "emit-c rejected a directory separator")
    files = hashes(consumer / "units")
    invoke(out, "emit-distinct-destination", [driver, "emit-c", manifest, "-o", consumer / "units"],
           cwd=consumer, env=env, status=1)
    require(hashes(consumer / "units") == files, "Emission replaced a published package")
    original = source.read_bytes()
    invoke(out, "emit-source-alias", [driver, "emit-c", source, "-o", source], cwd=consumer, env=env, status=1)
    require(source.read_bytes() == original, "Emission replaced its input source")
    source.write_text("fn main() -> i32 { return \"invalid\"; }\n", encoding="utf-8")
    invalid = consumer / "invalid.c"
    _, stderr = invoke(out, "emit-rejected", [driver, "emit-c", source, "-o", invalid, "--diagnostic-format=json"],
                       cwd=consumer, env=env, status=1)
    require(json.loads(stderr)["diagnostics"][0]["code"] == "E0301", "Emission lost the checker diagnostic")
    require(not invalid.exists() and not list(consumer.glob(".zeo-build-*")), "Rejected emission published files")


def intrinsic_fixture(out, driver, seed, env):
    consumer = out / "loose-import-consumer"
    consumer.mkdir()
    (consumer / "api.h").write_text("int answer(void);\n", encoding="utf-8")
    (consumer / "api.hpp").write_text("int answer();\n", encoding="utf-8")
    rejected = {
        "missing": "use absent.nested;",
        "spaced": "use absent /* trivia */ . nested;",
        "duplicate": "use absent.nested as name;\nuse intrinsic as name;",
        "duplicate-builtin": "use intrinsic as name;\nuse intrinsic as name;",
        "missing-core": "use core as library;",
        "missing-std": "use std as library;",
        "unknown-family": "use intrinsic.unknown;",
        "foreign-duplicate": 'c import name from "api.h" { answer; }\nuse intrinsic as name;',
        "cpp-duplicate": 'cpp import name from "api.hpp" { answer; }\nuse intrinsic as name;',
    }
    for name, imports in rejected.items():
        (consumer / f"{name}.zeo").write_text(imports + "\nfn main() -> i32 { return 0; }\n", encoding="utf-8")
    (consumer / "app.zeo").write_text(
        "use intrinsic as builtin;\n"
        "fn main() -> i32 {\n"
        "    var heap = builtin.mem.heap();\n"
        "    defer builtin.mem.end(move heap);\n"
        "    var values: VectorStorage<i32> = match builtin.storage.heap(i32, &heap, 1) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => { return 1; },\n"
        "    };\n"
        "    defer builtin.storage.end(move values);\n"
        "    return 42;\n"
        "}\n",
        encoding="utf-8",
    )
    (consumer / "length.zeo").write_text(
        "use intrinsic as builtin;\n"
        "fn main() -> i32 {\n"
        "    var heap = builtin.mem.heap();\n"
        "    defer builtin.mem.end(move heap);\n"
        "    var buffer = builtin.mem.allocate_heap_or_panic(&heap, 2, 0);\n"
        "    defer builtin.mem.release(move buffer);\n"
        "    const slice = builtin.mem.slice_mut(&mut buffer);\n"
        "    if builtin.mem.len(slice) == 2 { return 42; }\n"
        "    return 0;\n"
        "}\n",
        encoding="utf-8",
    )
    counterfeit = {
        "forged-text": 'return builtin.text.compare("a", "b");',
        "forged-bytes": 'if builtin.bytes.starts_with(b"a", b"b") { return 42; } return 0;',
    }
    for name, body in counterfeit.items():
        (consumer / f"{name}.zeo").write_text(
            f"use intrinsic as builtin;\nfn main() -> i32 {{ {body} }}\n", encoding="utf-8",
        )
    for name in (*rejected, *counterfeit):
        for command in ("check", "emit-c", "build"):
            output = consumer / f"{name}-rejected-output"
            options = () if command == "check" else ("-o", output)
            args = [command, f"{name}.zeo", *options, "--diagnostic-format=json"]
            _, expected = invoke(out, f"loose-{name}-seed-{command}", [seed, *args],
                                 cwd=consumer, env=env, status=1)
            _, actual = invoke(out, f"loose-{name}-{command}", [driver, *args],
                               cwd=consumer, env=env, status=1)
            require(json.loads(actual) == json.loads(expected), f"{command} changed the {name} diagnostic")
            require(not output.exists(), f"{command} published a rejected output")
    for label, compiler in (("candidate", driver), ("seed", seed)):
        for name in ("app", "length"):
            image = consumer / f"{name}-{label}.exe"
            invoke(out, f"intrinsic-alias-{name}-build-{label}", [compiler, "build", f"{name}.zeo", "-o", image],
                   cwd=consumer, env=env)
            invoke(out, f"intrinsic-alias-{name}-image-{label}", [image], cwd=consumer, env=env, status=42)

    nested = consumer / "local/nested"
    nested.mkdir(parents=True)
    (nested / "value.zeo").write_text("pub fn value() -> i32 { return 42; }\n", encoding="utf-8")
    (consumer / "local.zeo").write_text(
        "use local /* trivia */ . nested;\nfn main() -> i32 { return 0; }\n", encoding="utf-8",
    )
    args = ["check", "local.zeo", "--diagnostic-format=json"]
    invoke(out, "loose-local-seed", [seed, *args], cwd=consumer, env=env)
    # The development checker may reject an existing loose module. It must not diagnose it as missing.
    checked = subprocess.run([driver, *args], cwd=consumer, env=env, check=False, capture_output=True, timeout=30)
    (out / "loose-local.stderr").write_bytes(checked.stderr)
    if checked.returncode != 0:
        require(checked.returncode == 1 and json.loads(checked.stderr)["diagnostics"][0]["code"] == "EDEV",
                "The compiler did not identify the existing module as an unsupported input")


def ownership_fixture(out, driver, seed, env):
    workspace = out / "ownership"
    workspace.mkdir()
    body = (
        "use intrinsic;\n"
        "fn main() -> i32 {\n"
        "    var heap = intrinsic.mem.heap();\n"
        "    defer intrinsic.mem.end(move heap);\n"
        "    const buffer = match intrinsic.mem.allocate_heap(&heap, 1, 42) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 1,\n"
        "    };\n"
        "    if intrinsic.mem.slice(&buffer)[0] == 42 { return 42; }\n"
        "    return 0;\n"
        "}\n"
    )
    (workspace / "unreleased.zeo").write_text(body, encoding="utf-8")
    cleanup = "    defer intrinsic.mem.release(move buffer);\n"
    (workspace / "released.zeo").write_text(body.replace("    if intrinsic", cleanup + "    if intrinsic"),
                                           encoding="utf-8")
    for verb in ("check", "emit-c", "build"):
        destination = workspace / f"rejected-{verb}"
        options = () if verb == "check" else ("-o", destination)
        args = [verb, "unreleased.zeo", *options, "--diagnostic-format=json"]
        _, expected = invoke(out, f"ownership-unreleased-{verb}-seed", [seed, *args], cwd=workspace, env=env, status=1)
        _, actual = invoke(out, f"ownership-unreleased-{verb}-dev", [driver, *args], cwd=workspace, env=env, status=1)
        require(json.loads(actual) == json.loads(expected), "Cleanup did not point to the unreleased owner")
        require(not destination.exists(), "A rejected owner escaped into a generated artifact")
    for name, compiler in (("seed", seed), ("dev", driver)):
        output = workspace / f"released-{name}.exe"
        invoke(out, f"ownership-release-build-{name}", [compiler, "build", "released.zeo", "-o", output],
               cwd=workspace, env=env)
        invoke(out, f"ownership-release-run-{name}", [output], cwd=workspace, env=env, status=42)


def arena_fixture(out, driver, seed, env):
    workspace = out / "arena"
    workspace.mkdir()
    (workspace / "disjoint.zeo").write_text(
        "use intrinsic;\n"
        "fn main() -> i32 {\n"
        "    var backing: [u8; 3] = [0; 3];\n"
        "    var arena = intrinsic.arena.init(&mut backing);\n"
        "    defer intrinsic.arena.end(move arena);\n"
        "    var region = intrinsic.arena.begin(&mut arena);\n"
        "    defer intrinsic.region.end(move region);\n"
        "    var first = match intrinsic.region.allocate(&region, 1, 5) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 1,\n"
        "    };\n"
        "    var second = match intrinsic.region.allocate(&region, 1, 6) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 2,\n"
        "    };\n"
        "    first[0] = 20;\n"
        "    second[0] = 22;\n"
        "    if first[0] + second[0] != 42 { return 3; }\n"
        "    match intrinsic.region.allocate(&region, 2, 1) {\n"
        "        Result.Ok(_) => return 4,\n"
        "        Result.Err(_) => {},\n"
        "    }\n"
        "    intrinsic.region.reset(&mut region);\n"
        "    const final = match intrinsic.region.allocate(&region, 3, 42) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 5,\n"
        "    };\n"
        "    return if final[0] == 42 && final[2] == 42 { 42 } else { 6 };\n"
        "}\n",
        encoding="utf-8",
    )
    (workspace / "live.zeo").write_text(
        "use intrinsic;\n"
        "\n"
        "fn read_after_reset() -> Result<u8, AllocError> {\n"
        "    var backing: [u8; 1] = [0];\n"
        "    var arena = intrinsic.arena.init(&mut backing);\n"
        "    defer intrinsic.arena.end(move arena);\n"
        "    var region = intrinsic.arena.begin(&mut arena);\n"
        "    defer intrinsic.region.end(move region);\n"
        "    const token = try intrinsic.region.allocate(&region, 1, 0);\n"
        "    intrinsic.region.reset(&mut region);\n"
        "    return Result.Ok(token[0]);\n"
        "}\n"
        "\n"
        "fn main() -> i32 {\n"
        "    _ = read_after_reset();\n"
        "    return 0;\n"
        "}\n",
        encoding="utf-8",
    )
    for label, compiler in (("seed", seed), ("candidate", driver)):
        binary = workspace / f"arena-{label}.exe"
        invoke(out, f"arena-{label}-build", [compiler, "build", "disjoint.zeo", "-o", binary],
               cwd=workspace, env=env)
        invoke(out, f"arena-{label}-run", [binary], cwd=workspace, env=env, status=42)
    for verb in ("check", "emit-c", "build"):
        output = workspace / f"rejected-{verb}"
        marker = b"previous artifact"
        output.write_bytes(marker)
        flags = () if verb == "check" else ("-o", output)
        args = [verb, "live.zeo", *flags, "--diagnostic-format=json"]
        _, expected = invoke(out, f"arena-live-{verb}-seed", [seed, *args], cwd=workspace, env=env, status=1)
        _, actual = invoke(out, f"arena-live-{verb}-candidate", [driver, *args], cwd=workspace, env=env, status=1)
        require(json.loads(actual) == json.loads(expected), "Live region reset lost its borrow diagnostic")
        require(output.read_bytes() == marker, "Rejected region reset replaced the previous output")

    variants = {}
    variants["pairArena"] = (
        "use intrinsic;\n"
        "fn f<'a>(x: (Arena, Slice<'a>)) -> void { intrinsic.arena.end(move x.0); }\n"
        "fn main() -> i32 {return 0;}"
    )
    variants["unhandled"] = (
        "use intrinsic;\n"
        "fn work() -> Result<i32, AllocError> {\n"
        "    var backing: [u8; 4] = [0; 4];\n"
        "    var arena = intrinsic.arena.init(&mut backing);\n"
        "    defer intrinsic.arena.end(move arena);\n"
        "    var session = intrinsic.arena.begin(&mut arena);\n"
        "    return Result.Err(AllocError.OutOfMemory);\n"
        "}\n"
        "fn main() -> i32 { return 0; }"
    )
    variants["early_alias"] = (
        "use intrinsic;\n"
        "fn work() -> Result<i32, AllocError> {\n"
        "    var backing: [u8; 4] = [0; 4];\n"
        "    var arena = intrinsic.arena.init(&mut backing);\n"
        "    defer intrinsic.arena.end(move arena);\n"
        "    var session = intrinsic.arena.begin(&mut arena);\n"
        "    defer intrinsic.region.end(move session);\n"
        "    const handle = &session;\n"
        "    const bytes = try intrinsic.region.allocate(&session, 2, 0);\n"
        "    const pointer = &mut bytes[0];\n"
        "    const other = try intrinsic.region.allocate(handle, 2, 0);\n"
        "    const value = *pointer;\n"
        "    return Result.Ok(0);\n"
        "}\n"
        "fn main() -> i32 { return 0; }\n"
    )
    variants["late_alias"] = (
        "use intrinsic;\n"
        "fn work() -> Result<i32, AllocError> {\n"
        "    var backing: [u8; 4] = [0; 4];\n"
        "    var arena = intrinsic.arena.init(&mut backing);\n"
        "    defer intrinsic.arena.end(move arena);\n"
        "    var session = intrinsic.arena.begin(&mut arena);\n"
        "    defer intrinsic.region.end(move session);\n"
        "    const bytes = try intrinsic.region.allocate(&session, 2, 0);\n"
        "    const handle = &session;\n"
        "    bytes[0] = 1;\n"
        "    const other = try intrinsic.region.allocate(handle, 2, 0);\n"
        "    const value = bytes[0];\n"
        "    return Result.Ok(0);\n"
        "}\n"
        "fn main() -> i32 { return 0; }\n"
    )
    for name, body in variants.items():
        (workspace / f"{name}.zeo").write_text(body, encoding="utf-8")
        status = int(name in ("pairArena", "unhandled"))
        args = ["check", f"{name}.zeo", "--diagnostic-format=json"]
        _, expected = invoke(out, f"arena-{name}-seed", [seed, *args], cwd=workspace, env=env, status=status)
        _, actual = invoke(out, f"arena-{name}-candidate", [driver, *args], cwd=workspace, env=env, status=status)
        if status != 0:
            require(json.loads(actual) == json.loads(expected), f"Arena check changed the {name} diagnostic")


def map_fixture(out, driver, seed, env):
    workspace = out / "maps"
    workspace.mkdir()
    (workspace / "operations.zeo").write_text(
        "use intrinsic;\n"
        "fn main() -> i32 {\n"
        "    var heap = intrinsic.mem.heap();\n"
        "    defer intrinsic.mem.end(move heap);\n"
        "    const created: Result<HashMap<Text, i32>, AllocError> = intrinsic.map.heap(&heap, 0);\n"
        "    var table = match move created {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 1,\n"
        "    };\n"
        "    defer intrinsic.map.end(move table);\n"
        "    var bytes: [u8; 2] = [b'a', b'b'];\n"
        "    const key = match intrinsic.text.validate(&bytes) {\n"
        "        Result.Ok(value) => value,\n"
        "        Result.Err(_) => return 2,\n"
        "    };\n"
        "    match intrinsic.map.insert(&mut table, key, 10) {\n"
        "        Result.Ok(previous) => {\n"
        "            match previous { Option.Some(_) => return 3, Option.None => {}, }\n"
        "        },\n"
        "        Result.Err(_) => return 4,\n"
        "    }\n"
        "    bytes[0] = b'c';\n"
        "    if intrinsic.map.contains(&table, \"cb\") || !intrinsic.map.contains(&table, \"ab\") { return 5; }\n"
        "    match intrinsic.map.insert(&mut table, \"ab\", 20) {\n"
        "        Result.Ok(previous) => match previous {\n"
        "            Option.Some(value) => { if value != 10 { return 6; } },\n"
        "            Option.None => return 7,\n"
        "        },\n"
        "        Result.Err(_) => return 8,\n"
        "    }\n"
        "    match intrinsic.map.get_mut(&mut table, \"ab\") {\n"
        "        Option.Some(value) => { *value = 42; },\n"
        "        Option.None => return 9,\n"
        "    }\n"
        "    match intrinsic.map.get(&table, \"ab\") {\n"
        "        Option.Some(value) => { if *value != 42 { return 10; } },\n"
        "        Option.None => return 11,\n"
        "    }\n"
        "    match intrinsic.map.remove(&mut table, \"ab\") {\n"
        "        Option.Some(value) => { if value != 42 { return 12; } },\n"
        "        Option.None => return 13,\n"
        "    }\n"
        "    if intrinsic.map.len(&table) != 0 || intrinsic.map.capacity(&table) == 0 { return 14; }\n"
        "    var integers = match intrinsic.map.heap(u32, i32, &heap, 1) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 15,\n"
        "    };\n"
        "    defer intrinsic.map.end(move integers);\n"
        "    var index: u32 = 0;\n"
        "    while index < 64 {\n"
        "        match intrinsic.map.insert(&mut integers, index, 42) {\n"
        "            Result.Ok(_) => {},\n"
        "            Result.Err(_) => return 16,\n"
        "        }\n"
        "        index += 1;\n"
        "    }\n"
        "    if intrinsic.map.len(&integers) != 64 { return 17; }\n"
        "    return match intrinsic.map.get(&integers, 57) {\n"
        "        Option.Some(value) => *value,\n"
        "        Option.None => 18,\n"
        "    };\n"
        "}\n",
        encoding="utf-8",
    )
    (workspace / "live_lookup.zeo").write_text(
        "﻿use intrinsic;\n"
        "fn main() -> i32 {\n"
        "    var heap = intrinsic.mem.heap();\n"
        "    defer intrinsic.mem.end(move heap);\n"
        "    var table = match intrinsic.map.heap(u32, i32, &heap, 1) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 1,\n"
        "    };\n"
        "    defer intrinsic.map.end(move table);\n"
        "    const borrow = intrinsic.map.get(&table, 7);\n"
        "    _ = intrinsic.map.insert(&mut table, 7, 10);\n"
        "    return match borrow {\n"
        "        Option.Some(value) => *value,\n"
        "        Option.None => 0,\n"
        "    };\n"
        "}\n",
        encoding="utf-8",
    )
    for label, compiler in (("seed", seed), ("candidate", driver)):
        image = workspace / f"map-{label}.exe"
        invoke(out, f"map-{label}-build", [compiler, "build", "operations.zeo", "-o", image],
               cwd=workspace, env=env)
        invoke(out, f"map-{label}-run", [image], cwd=workspace, env=env, status=42)
    for verb in ("check", "emit-c", "build"):
        destination = workspace / f"rejected-{verb}"
        flags = () if verb == "check" else ("-o", destination)
        args = [verb, "live_lookup.zeo", *flags, "--diagnostic-format=json"]
        _, expected = invoke(out, f"map-live-{verb}-seed", [seed, *args], cwd=workspace, env=env, status=1)
        _, actual = invoke(out, f"map-live-{verb}-candidate", [driver, *args], cwd=workspace, env=env, status=1)
        require(json.loads(actual) == json.loads(expected), "Mutation did not report the live lookup")
        require(not destination.exists(), "Mutation with a live lookup published its output")
    map_signature_fixture(out, workspace, driver, seed, env)


def map_signature_fixture(out, workspace, driver, seed, env):
    prefix = (
        "use intrinsic;\n"
        "fn main() -> i32 {\n"
        "    var heap = intrinsic.mem.heap();\n"
        "    defer intrinsic.mem.end(move heap);\n"
        "    var table = match intrinsic.map.heap(u32, i32, &heap, 1) {\n"
        "        Result.Ok(value) => move value,\n"
        "        Result.Err(_) => return 1,\n"
        "    };\n"
        "    defer intrinsic.map.end(move table);\n"
    )
    (workspace / "shared_lookup.zeo").write_text(
        prefix +
        "    match intrinsic.map.insert(&mut table, 1, 42) { Result.Ok(_) => {}, Result.Err(_) => return 2, }\n"
        "    const receiver = &mut table;\n"
        "    return match intrinsic.map.get(&mut *receiver, 1) {\n"
        "        Option.Some(value) => { if intrinsic.map.len(&*receiver) == 1 { *value } else { 3 } },\n"
        "        Option.None => 4,\n"
        "    };\n"
        "}\n",
        encoding="utf-8",
    )
    incompatible = {
        "get-mut-shared": "    const receiver = &table;\n    _ = intrinsic.map.get_mut(receiver, 1);\n",
        "get-named-exclusive": "    const receiver = &mut table;\n    _ = intrinsic.map.get(receiver, 1);\n",
        "get-exclusive-key": "    _ = intrinsic.map.get(&mut table, intrinsic.map.len(&table));\n",
        "get-reborrow-key": (
            "    const receiver = &mut table;\n"
            "    _ = intrinsic.map.get(&mut *receiver, intrinsic.map.len(&*receiver));\n"
        ),
        "get-payload-write": (
            "    match intrinsic.map.get(&mut table, 1) {\n"
            "        Option.Some(value) => { _ = intrinsic.map.remove(&mut table, 1); return *value; },\n"
            "        Option.None => {},\n"
            "    }\n"
        ),
    }
    for name, body in incompatible.items():
        path = workspace / f"{name}.zeo"
        types = prefix.replace("map.heap(u32", "map.heap(usize") if name.endswith("-key") else prefix
        path.write_text(types + body + "    return 0;\n}\n", encoding="utf-8")
        args = ["check", path.name, "--diagnostic-format=json"]
        _, expected = invoke(out, f"map-{name}-seed", [seed, *args], cwd=workspace, env=env, status=1)
        _, actual = invoke(out, f"map-{name}-candidate", [driver, *args], cwd=workspace, env=env, status=1)
        require(json.loads(actual) == json.loads(expected), f"Map checking changed the {name} diagnostic")

    for label, compiler in (("seed", seed), ("candidate", driver)):
        binary = workspace / f"shared-{label}.exe"
        invoke(out, f"map-shared-{label}-build", [compiler, "build", "shared_lookup.zeo", "-o", binary],
               cwd=workspace, env=env)
        invoke(out, f"map-shared-{label}-run", [binary], cwd=workspace, env=env, status=42)

    pass_ref = "fn pass(table: &mut HashMap<u32, i32>) -> &mut HashMap<u32, i32> { return move table; }\n"
    postcall = (workspace / "shared_lookup.zeo").read_text(encoding="utf-8")
    postcall = postcall.replace("fn main()", pass_ref + "fn main()").replace("get(&mut *receiver, 1)", "get(pass(&mut *receiver), 1)")
    (workspace / "get-postcall.zeo").write_text(postcall, encoding="utf-8")
    for label, compiler in (("seed", seed), ("candidate", driver)):
        binary = workspace / f"postcall-{label}.exe"
        invoke(out, f"map-postcall-{label}-build", [compiler, "build", "get-postcall.zeo", "-o", binary],
               cwd=workspace, env=env)
        invoke(out, f"map-postcall-{label}-run", [binary], cwd=workspace, env=env, status=42)

    (workspace / "mutable-reborrow.zeo").write_text(
        prefix + "    const receiver = &mut table;\n    _ = intrinsic.map.get_mut(receiver, 1);\n"
        "    return 0;\n}\n", encoding="utf-8",
    )
    invoke(out, "map-mutable-candidate-reborrow", [driver, "check", "mutable-reborrow.zeo"], cwd=workspace, env=env)

    for kind, generic, value, status in (
        ("generic", "<V>", "V", 0), ("optional-generic", "<V>", "Option<V>", 0),
        ("resource", "", "R", 0), ("optional-resource", "", "Option<R>", 0),
        ("text", "", "Text", 1), ("pending", "", "Result<i32, AllocError>", 1),
    ):
        path = workspace / f"signature-{kind}.zeo"
        path.write_text(
            "use intrinsic;\nresource struct R(i32);\n"
            f"fn count{generic}(value: &HashMap<i32, {value}>) -> usize {{ return intrinsic.map.len(value); }}\n"
            "fn main() -> i32 { return 42; }\n",
            encoding="utf-8",
        )
        for label, compiler in (("seed", seed), ("candidate", driver)):
            _, stderr = invoke(out, f"map-signature-{kind}-{label}",
                               [compiler, "check", path.name, "--diagnostic-format=json"],
                               cwd=workspace, env=env, status=status)
            if status:
                require(json.loads(stderr)["diagnostics"][0]["code"] == "E0302", "Invalid map payload lost E0302")


def surface_fixture(out, checkout, driver, seed, env):
    workspace = out / "presentation"
    workspace.mkdir()
    write_emission_manifest(workspace / "package.toml")
    module = workspace / "src/app"
    module.mkdir(parents=True)
    (module / "main.zeo").write_bytes('fn main() -> i32 { return "naïve"; }\r\n'.encode("utf-8"))
    paths = [(workspace, "<fixture>")]
    for verb in ("check", "emit-c", "build"):
        flags = () if verb == "check" else ("-o", workspace / f"bad-{verb}")
        observations = []
        for name, compiler in (("candidate", driver), ("seed", seed)):
            _, stderr = invoke(out, f"package-diagnostic-{name}-{verb}",
                               [compiler, verb, "package.toml", *flags, "--diagnostic-format=json"],
                               cwd=workspace, env=env, status=1)
            observations.append(diagnostic_value(json.loads(stderr), paths))
        require(observations[0] == observations[1], f"{verb} did not report the same package source spans")

    trap = workspace / "trap.zeo"
    trap.write_text("fn divide(x: i32) -> i32 {\n    return 42 / x;\n}\n"
                    "fn main() -> i32 { return divide(0); }\n", encoding="utf-8")
    traps = []
    for name, compiler in (("candidate", driver), ("seed", seed)):
        binary = workspace / f"debug-{name}.exe"
        stdout, stderr = invoke(out, f"debug-trap-build-{name}",
                                [compiler, "build", "trap.zeo", "-o", binary, "--profile", "debug"],
                                cwd=workspace, env=env)
        require(not stdout and not stderr, "A successful native build printed tool progress")
        _, stderr = invoke(out, f"debug-trap-run-{name}", [binary], cwd=workspace, env=env, status=101)
        traps.append(stderr.replace(b"\r\n", b"\n"))
    require(traps[0] == traps[1], "Debug runtime diagnostic did not identify the same source")

    if os.name == "nt":
        traps = []
        for name, compiler in (("candidate", driver), ("seed", seed)):
            binary = workspace / f"case-{name}.exe"
            invoke(out, f"case-trap-build-{name}",
                   [compiler, "build", "Trap.zeo", "-o", binary, "--profile", "debug"], cwd=workspace, env=env)
            _, stderr = invoke(out, f"case-trap-run-{name}", [binary], cwd=workspace, env=env, status=101)
            traps.append(stderr.replace(b"\r\n", b"\n"))
        require(traps[0] == traps[1], "Debug source path changed the caller's case spelling")

    manifest = workspace / "package.toml"
    definition = manifest.read_text(encoding="utf-8")
    manifest.write_text(definition.replace("manifest-version = 1\n",
                            'manifest-version = 1\ncommon-sources = ["src/café.c"]\n'), encoding="utf-8")
    (module / "main.zeo").write_text("fn main() -> i32 { return 42; }\n", encoding="utf-8")
    native = workspace / "src/café.c"
    native.write_text('int fixture_answer(void) { return 1; }\n', encoding="utf-8")
    binary = workspace / "unicode.exe"
    stdout, stderr = invoke(out, "build-unicode-native-progress",
                            [driver, "build", manifest, "-o", binary], cwd=workspace, env=env)
    require(not stdout and not stderr, "MSVC emitted non-ASCII filename progress")
    prior = binary.read_bytes()
    native.write_text('#error deliberate_native_error\n', encoding="utf-8")
    stdout, stderr = invoke(out, "build-unicode-native-reject",
                            [driver, "build", manifest, "-o", binary], cwd=workspace, env=env, status=1)
    require(b"deliberate_native_error" in stdout + stderr and binary.read_bytes() == prior,
            "Native build hid its diagnostic or replaced the previous image")

    proof_workspace = out / "proof-fixture"
    copy_fixture(checkout / "examples/verified-parity", proof_workspace)
    executable = digest(driver)
    for label, options in (("laws", ()), ("contracts", ("--contracts", "--total"))):
        receipts = []
        for repeat in ("first", "repeat"):
            prefix = f"{label}-{repeat}"
            output = proof_workspace / prefix
            output.mkdir()
            requested = f"{prefix}/proof" + ("/" if repeat == "repeat" else "")
            stdout, _ = invoke(out, f"proof-provenance-{prefix}",
                               [driver, "verify", "export", "package.toml", *options, "-o", requested],
                               cwd=proof_workspace, env=env)
            separator = "" if requested.endswith("/") else os.sep
            require(stdout.splitlines() == [f"exported (unchecked): {requested}{separator}report.json".encode()],
                    "Export did not identify its unchecked report")
            files = inventory(output)
            proof_payload(output, files, executable)
            proof = output / "proof"
            report = json.loads((proof / "report.json").read_bytes())
            require((proof / ".zeo-verify.lock").is_file()
                    and report["inputs"]["translation_validation"]["artifact_sha256"]["EquivalenceProofs.lean"] == digest(proof / "EquivalenceProofs.lean"),
                    "Proof export lost the shared lock or recorded different translation theorem bytes")
            receipts.append(files)
        require(receipts[0] == receipts[1], "An identical proof export changed its bytes")

    requires = proof_workspace / "requires.zeo"
    requires.write_text(
        "law implication(value: bool) requires(value) ensures(value);\n"
        "law closed() requires(true) ensures(true);\n"
        "fn main() -> i32 { return 0; }\n",
        encoding="utf-8",
    )
    imported = proof_workspace / "imported.zeo"
    imported.write_bytes(b"use intrinsic.mem as memory;\nlaw proof() ensures(true);\nfn main() -> i32 { return 0; }\n")
    locked = proof_workspace / "locked"
    module = locked / "src/driver"
    module.mkdir(parents=True)
    for name in ("package.toml", "package.lock"):
        shutil.copyfile(checkout / "tests/fixtures/compiler-prerequisites" / name, locked / name)
    (module / "main.zeo").write_bytes(b"law proof() ensures(true);\nfn main() -> i32 { return 0; }\n")
    missing_builtin = locked / "src/driver/main.zeo"
    namespace = proof_workspace / "namespace"
    namespace.mkdir()
    namespace_manifest = namespace / "package.toml"
    write_emission_manifest(namespace_manifest)
    namespace_manifest.write_text(namespace_manifest.read_text(encoding="utf-8").replace(
        'source-root = "src"', 'source-root = "src"\nnamespace = "own"'), encoding="utf-8")
    (namespace / "src/app").mkdir(parents=True)
    (namespace / "src/lib.zeo").write_bytes(
        b"pub enum Value { Yes }\npub fn yes() -> bool { return true; }\n")
    (namespace / "src/app/main.zeo").write_bytes(
        b"use own;\nfn enum_value() -> own.Value { return own.Value.Yes; }\n"
        b"law proof() ensures(own.yes());\nfn main() -> i32 { return 0; }\n")
    for name, source, candidate, options in (
        ("laws", "package.toml", proof_workspace / "laws-first/proof", ()),
        ("contracts", "package.toml", proof_workspace / "contracts-first/proof", ("--contracts", "--total")),
        ("requires", requires.name, proof_workspace / "requires-candidate", ()),
        ("named-law", "package.toml", proof_workspace / "named-law-candidate", ("--target", "roundtrip")),
        ("loose-import", imported.name, proof_workspace / "loose-import-candidate", ()),
        ("locked-project", locked / "package.toml", proof_workspace / "locked-project-candidate",
         ("--locked", "--package-cache", checkout / "compiler/.zeo-packages")),
        ("root-namespace", namespace / "package.toml", proof_workspace / "root-namespace-candidate", ()),
        ("missing-builtin", locked / "package.toml", proof_workspace / "missing-builtin-candidate",
         ("--locked", "--package-cache", checkout / "compiler/.zeo-packages")),
    ):
        if name == "missing-builtin":
            missing_builtin.write_bytes(b"use core.mem;\nlaw proof() ensures(true);\nfn main() -> i32 { return 0; }\n")
        if not candidate.exists():
            invoke(out, f"proof-{name}-candidate", [driver, "verify", "export", source, *options, "-o", candidate],
                   cwd=proof_workspace, env=env)
        reference = proof_workspace / f"{name}-seed"
        invoke(out, f"proof-artifacts-{name}-seed", [seed, "verify", "export", source, *options, "-o", reference],
               cwd=proof_workspace, env=env)
        artifacts = ("CheckedIR.lean", "Equivalence.lean", "EquivalenceProofs.lean", "Model.lean", "Obligations.lean")
        for artifact in artifacts:
            require((candidate / artifact).read_bytes() == (reference / artifact).read_bytes(),
                    f"{name}: {artifact} differs from the seed")
        candidate_report = json.loads((candidate / "report.json").read_bytes())
        reference_report = json.loads((reference / "report.json").read_bytes())
        require(candidate_report["dependencies"] == reference_report["dependencies"],
                f"{name}: candidate and seed require the same byte-for-byte Lean semantic payload")
        for directory, report, binary in ((candidate, candidate_report, driver), (reference, reference_report, seed)):
            manifest = directory / "manifest.json"
            require(report["inputs"] == json.loads(manifest.read_bytes())
                    and report["inputs"]["zeo_executable_sha256"] == digest(binary)
                    and report["manifest_sha256"] == digest(manifest),
                    f"{name}: verification export is missing its exact producer provenance")
            del report["inputs"]["zeo_executable_sha256"], report["manifest_sha256"]
        require(candidate_report == reference_report, f"{name}: verification export report or manifest differs from the seed")

    proof_order_controls(out, proof_workspace, driver, seed, env)
    proof_model_controls(out, proof_workspace, driver, seed, env)


def proof_model_controls(out, workspace, driver, seed, env):
    cases = {
        "arithmetic": (
            "fn calculate(x: i3, y: i3) -> i3 { return (x + y) * (~x ^ -y) / (-x - y) % 2; }\n"
            "fn nested(x: i3, y: i3) -> i3 { return calculate(calculate(x, y), 1); }\n"
            "law computes() ensures(nested(1, 0) == 0);\n"
            "fn main() -> i32 { return 0; }\n"
        ),
        "branching": (
            "fn choose(a: bool, b: bool) -> bool { if a { return b; } return !b; }\n"
            "law choose_true() ensures(choose(true, true));\n"
            "law combined() ensures((false || choose(true, true)) && choose(false, false));\n"
            "fn main() -> i32 { return 0; }\n"
        ),
        "closed-branch": (
            "fn choose() -> i3 { if true { return 1; } return 0; }\n"
            "law chooses_one() ensures(choose() == 1);\n"
            "fn main() -> i32 { return 0; }\n"
        ),
        "machine-word": (
            "fn identity(value: usize) -> usize { return value; }\n"
            "law word() ensures(identity(1) == 1);\n"
            "fn main() -> i32 { return 0; }\n"
        ),
        "closed-observer": (
            "fn enabled() -> bool requires(true) { return true; }\n"
            "fn caller() -> bool { return enabled(); }\n"
            "fn main() -> i32 { return 0; }\n"
        ),
    }
    for label, text in cases.items():
        source = workspace / f"{label}.zeo"
        source.write_text(text, encoding="utf-8")
        models = []
        signatures = []
        options = ("--contracts", "--total") if label == "closed-observer" else ()
        for lane, compiler in (("seed", seed), ("candidate", driver)):
            dest = workspace / f"{label}-{lane}"
            invoke(out, f"proof-model-{label}-{lane}", [compiler, "verify", "export", source, *options, "-o", dest],
                   cwd=workspace, env=env)
            model = dest / "Model.lean"
            manifest = json.loads((dest / "manifest.json").read_bytes())
            require(manifest["model_sha256"] == digest(model), f"{label} {lane}: model digest differs from the output")
            models.append(model.read_bytes())
            signatures.append(manifest["functions"])
        require(models[0] == models[1], f"{label}: Model.lean differs from the seed")
        require(signatures[0] == signatures[1], f"{label}: typed function receipts differ from the seed")


def proof_order_controls(out, workspace, driver, seed, env):
    cases = {
        "method-slots": (
            "struct Holder { value: bool, }\n"
            "impl Holder { fn read(self: Self) -> bool { return self.value; } }\n"
            "fn answer() -> i32 { return 42; }\n"
            "fn main() -> i32 { return answer(); }\n"
            "law computes_answer() ensures(main() == 42);\n",
            (),
        ),
        "specialization-slots": (
            "fn identity<T>(value: T) -> T { return move value; }\n"
            "fn outer<T>(value: T) -> T { return identity::<T>(move value); }\n"
            "fn main() -> i32 {\n"
            "    const number = outer::<i32>(1);\n"
            "    if outer::<bool>(true) { return identity::<i32>(number); }\n"
            "    return 0;\n"
            "}\n"
            "fn invert(value: bool) -> bool { return !value; }\n"
            "law checks(value: bool) ensures(invert(value) == !value);\n",
            (),
        ),
        "nested-bindings": (
            "fn f(x: bool) -> bool {\n"
            "    var y = if x { const z = !x; z } else { const a = !x; a };\n"
            "    if x { y = !y; }\n"
            "    return y;\n"
            "}\n"
            "law returns_true(x: bool) ensures(f(x));\n"
            "fn main() -> i32 { return 0; }\n",
            (),
        ),
        "contract-order": (
            "fn zed(x: bool) -> bool requires(x) { return x; }\n"
            "fn alpha(x: bool) -> bool requires(x) { return x; }\n"
            "fn middle(x: bool) -> bool requires(x) { return alpha(x); }\n"
            "fn caller(x: bool) -> bool requires(x) { return zed(middle(x)); }\n"
            "fn main() -> i32 { return 0; }\n",
            ("--contracts", "--total"),
        ),
    }
    for label, (text, flags) in cases.items():
        input_file = workspace / f"{label}.zeo"
        input_file.write_text(text, encoding="utf-8")
        expected = workspace / f"{label}-seed"
        observed = workspace / f"{label}-candidate"
        for lane, compiler, directory in (("seed", seed, expected), ("candidate", driver, observed)):
            invoke(out, f"proof-{label}-{lane}", [compiler, "verify", "export", input_file, *flags, "-o", directory],
                   cwd=workspace, env=env)
        for artifact in ("CheckedIR.lean", "Equivalence.lean", "EquivalenceProofs.lean", "Obligations.lean"):
            require((observed / artifact).read_bytes() == (expected / artifact).read_bytes(),
                    f"{label}: {artifact} differs from the seed")


def fixture(out, checkout, driver, seed, env, ordinary_path, cc):
    package = FIXTURE / "package.toml"
    image = checkout / "bin/witness.exe"
    env = {**env, "ZEO_WITNESS_BIAS": "2"}

    def cli(label, *args, status=0):
        return invoke(out, label, [driver, *args], cwd=checkout, env=env, status=status)

    def execute(label):
        stdout, _ = invoke(out, label, [image], cwd=checkout, env=env)
        return stdout.splitlines()

    def seed_run(label, value):
        seed_image = image.with_name("seed.exe")
        seed_env = {**env, "INCLUDE": str(checkout / FIXTURE / "native/include") + os.pathsep + env["INCLUDE"]}
        invoke(out, label + "-build", [seed, "build", package, "--locked", "-o", seed_image], cwd=checkout, env=seed_env)
        stdout, _ = invoke(out, label, [seed_image], cwd=checkout, env=env)
        require(stdout.splitlines() == [str(value).encode()], "Pinned seed and native fixture disagreed")

    installed = installed_fixture(out, checkout, driver, env)
    emission_fixture(out, checkout, driver, env, cc)
    intrinsic_fixture(out, installed, seed, env)
    ownership_fixture(out, installed, seed, env)
    arena_fixture(out, installed, seed, env)
    map_fixture(out, installed, seed, env)
    surface_fixture(out, checkout, installed, seed, env)
    for label, location in (("lock", "package.lock"), ("dependency-manifest", "offset/package.toml")):
        path = checkout / FIXTURE / location
        original = path.read_bytes()
        _, stderr = cli(f"fixture-protect-{label}", "build", package, "--locked", "-o", path, status=1)
        require(b"output must differ from the source file or manifest" in stderr and path.read_bytes() == original,
                "Build changed a resolved package manifest or lock")
    seed_run("fixture-controlled-seed", 42)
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
    require(b"FAIL app::main::the generated answer includes" in failed and b"PASS app::main::the test process continues" in failed,
            "Named tests did not report the failing assertion and continue")
    dependency = checkout / FIXTURE / "offset/src/value.zeo"
    dependency.write_text("pub fn value() -> i32 { return 5; }\n", encoding="utf-8")
    template = checkout / FIXTURE / "templates/answer.inc"
    template.write_text("40\n", encoding="utf-8")
    cli("fixture-dependency-edit", "build", *action)
    require(execute("fixture-edited-image") == [b"52"], "Dependency or template edit did not reach the image")
    seed_run("fixture-controlled-edited-seed", 52)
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
    witness = checkout / FIXTURE / "src/native/witness.c"
    original = witness.read_bytes()
    witness.write_bytes(b"int absent_native_symbol(void);\n" +
                        original.replace(b"return WITNESS_OFFSET;", b"return absent_native_symbol();"))
    stdout, stderr = cli("fixture-failed-link", "run", *action, status=1)
    require(stdout == b"" and b"native linker failed" in stderr and digest(image) == published,
            "A link failure changed or ran the previously published image")
    witness.write_bytes(original)
    header.write_text("#define WITNESS_OFFSET 6\n", encoding="utf-8")
    with image.open("rb"):
        stdout, stderr = cli("fixture-locked-publication", "run", *action, status=1)
    require(stdout == b"" and b"could not read, stage or publish" in stderr
            and digest(image) == published and not list(image.parent.glob(".zeo-build-*")),
            "Final replacement of a locked image changed it, ran it, or leaked staging")
    require(execute("fixture-locked-image-preserved") == [b"52"], "Locked output no longer runs")
    cli("fixture-unlocked-publication", "build", *action)
    require(execute("fixture-unlocked-image-replaced") == [b"53"] and digest(image) != published,
            "Publication did not recover after closing the locked image")
    header.write_text("#define WITNESS_OFFSET 5\n", encoding="utf-8")
    cli("fixture-restored-publication", "build", *action)
    require(digest(image) == published, "Restoring the header did not reproduce the previous image")
    save(out / "fixture.sha256.json", {"clean": clean, "edited": published, "locked": published})
    relocation_fixture(out, checkout, driver, env)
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


def relocation_fixture(out, checkout, driver, env):
    package = checkout / FIXTURE
    image_dir = checkout / "relocation"
    copies = [image_dir / name for name in ("original", "relocated path")]
    for root in copies:
        shutil.copytree(package, root)
        witness = root / "src/native/witness.c"
        text = witness.read_text(encoding="utf-8").replace(r'printf("%d\n", value);',
                                                             r'printf("%d\n%s\n", value, __FILE__);')
        witness.write_text(text, encoding="utf-8")
    image = image_dir / "bin/witness.exe"
    for name, root in zip(("cold", "warm", "relocated"), (copies[0], copies[0], copies[1]), strict=True):
        args = [driver, "run", root / "package.toml", "--locked", "--runtime-root", checkout, "--explain", "-o", image]
        stdout, stderr = invoke(out, f"fixture-relocation-{name}", args, cwd=checkout, env=env)
        lines = stdout.decode().splitlines()
        require(lines[0] == "52" and Path(lines[1]).resolve().is_relative_to(root),
                "The linked unit did not expand __FILE__ in its own checkout")
        misses = stderr.count(b"native compile ")
        hits = stderr.count(b"native cache hit ")
        require({"cold": misses > 1 and hits == 0, "warm": misses == 0 and hits > 1,
                 "relocated": misses == 1 and hits > 0}[name],
                f"Unexpected native object reuse after {name} build")


def test_selection(out, checkout, driver, seed, env):
    root = checkout / "selection"
    module = root / "src/app"
    integration = root / "src/integration"
    module.mkdir(parents=True)
    integration.mkdir()
    manifest = root / "package.toml"
    manifest.write_text(
        'manifest-version = 1\n[package]\nname = "selection"\nversion = "0.1.0"\nsource-root = "src"\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"\n'
        '[targets.verify_api]\nkind = "executable"\nroot-module = "integration"\nintegration-test = true\n',
        encoding="utf-8",
    )
    integration.joinpath("main.zeo").write_text('test "api candidate" {}\n', encoding="utf-8")
    main = module / "main.zeo"
    loose = root / "loose.zeo"
    valid = 'fn main() -> i32 { return 0; }\ntest "passes" {}\ntest "assertion fails" { return Result.Err(1); }\n'
    invalid = valid + 'test "bad call" { unresolved_call(); }\n'
    for source in (main, loose):
        source.write_text(valid, encoding="utf-8")

    def cli(compiler, label, *args, status=0, offline=False):
        return invoke(out, label, [compiler, *args], cwd=root, status=status,
                      env={**env, "PATH": ""} if offline else env)

    def candidate_test(label, path, *flags, status=0):
        return cli(driver, label, "test", path, "--runtime-root", checkout, "-o", root / "dev-test.exe",
                   *flags, status=status)

    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        for path in ("loose.zeo", "package.toml"):
            cli(compiler, f"test-check-{suffix}-{path}", "check", path)
            run_args = [] if compiler == seed else ["--runtime-root", checkout]
            cli(compiler, f"test-run-{suffix}-{path}", "run", path, *run_args)
        listed, _ = cli(compiler, f"test-list-{suffix}", "test", "package.toml", "--list", offline=True)
        labels = [line.split(b" (", 1)[0] for line in listed.splitlines()]
        require(labels == [b"verify_api::api candidate", b"app::main::assertion fails", b"app::main::passes"],
                "Listing omitted or reordered unit and integration tests")
        filtered, _ = cli(compiler, f"test-list-target-{suffix}", "test", "package.toml", "--target", "verify_api",
                          "--list", offline=True)
        require(b"verify_api::api candidate" in filtered and b"passes" not in filtered,
                "Target selection included unrelated named tests")

    output, _ = candidate_test("test-run-all-dev", manifest, status=1)
    require(test_reports(output) == [b"PASS verify_api::api candidate", b"FAIL app::main::assertion fails", b"PASS app::main::passes"],
            "A failure suppressed another selected test")
    output, _ = cli(seed, "test-run-all-seed", "test", manifest, status=1)
    require(b"2 passed; 1 failed" in output, "The pinned seed disagreed on test outcomes")
    loose.write_text('test "file with only a test" {}\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        cli(compiler, f"test-check-no-main-{suffix}", "check", loose)
    for source in (main, loose):
        source.write_text(invalid, encoding="utf-8")

    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        for path in ("loose.zeo", "package.toml"):
            _, stderr = cli(compiler, f"test-invalid-{suffix}-{path}", "check", path,
                            "--diagnostic-format=json", status=1)
            diagnoses = json.loads(stderr)["diagnostics"]
            require(any(d["code"] == "E0201" and d["primary"]["line"] == 4
                        and d["primary"]["column"] == 19 and "unresolved_call" in d["message"] for d in diagnoses),
                    "Checking a named body lost the unresolved call location")
    output, _ = cli(seed, "test-filter-seed", "test", manifest, "--filter", "passes")
    require(b"1 passed; 0 failed" in output, "Pinned seed filter disagreed on the selected test")
    for path in (manifest, loose):
        output, stderr = candidate_test(f"test-invalid-dev-{path.name}-run", path, "--diagnostic-format=json", status=1)
        require(output == b"" and any(d["code"] == "E0201" and d["primary"]["line"] == 4
                                      for d in json.loads(stderr)["diagnostics"]),
                "An unresolved test call did not prevent test execution")
        output, _ = candidate_test(f"test-filter-dev-{path.name}", path, "--filter", "passes")
        expected = b"PASS app::main::passes" if path == manifest else b"PASS passes"
        require(test_reports(output) == [expected], "The filter checked or ran an unrelated named test")
        _, stderr = candidate_test(f"test-filter-empty-{path.name}", path, "--filter", "absent", status=1)
        require(b"no tests matched" in stderr, "Empty filter match lost its diagnostic")

    main.write_text('use app.math as math;\nfn main() -> i32 { return math.answer(); }\ntest "passes" {}\n',
                    encoding="utf-8")
    nested = module / "math"
    nested.mkdir()
    nested.joinpath("answer.zeo").write_text('pub fn answer() -> i32 { return 0; }\ntest "ok" {}\n', encoding="utf-8")
    integration_main = integration / "main.zeo"
    integration_main.write_text('fn main() -> i32 { return 0; }\n', encoding="utf-8")
    stdout, _ = candidate_test("test-list-standalone-dev", manifest, "--target", "verify_api", "--list")
    require(stdout.startswith(b"verify_api ("), "Listing omitted the explicitly selected integration main")
    output, _ = candidate_test("test-run-standalone-dev", manifest, "--target", "verify_api", "--filter", "verify_api")
    require(test_reports(output) == [b"PASS verify_api"], "Standalone integration did not report its result")
    output, _ = candidate_test("test-run-mixed-standalone-dev", manifest)
    require(set(test_reports(output)) == {b"PASS verify_api", b"PASS app::main::passes", b"PASS app::math::answer::ok"},
            "A mixed test run skipped an integration entry or a named test")

    integration_main.write_text('fn main() -> i32 { return 17; }\ntest "api" {}\n', encoding="utf-8")
    expected_listing = {
        ("verify_api", "src/integration/main.zeo", 1, 4),
        ("verify_api::api", "src/integration/main.zeo", 2, 6),
        ("app::math::answer::ok", "src/app/math/answer.zeo", 2, 6),
        ("app::main::passes", "src/app/main.zeo", 3, 6),
    }
    cases = (
        ("all", (), expected_listing),
        ("target", ("--target", "verify_api"), {case for case in expected_listing if case[1] == "src/integration/main.zeo"}),
        ("integration-filter", ("--filter", "verify_api"), {case for case in expected_listing
                                                            if case[0].startswith("verify_api")}),
        ("target-filter", ("--target", "verify_api", "--filter", "::api"),
         {case for case in expected_listing if case[0] == "verify_api::api"}),
        ("unit-filter", ("--filter", "passes"), {case for case in expected_listing if case[0].endswith("passes")}),
        ("nested-filter", ("--filter", "app::math::answer::ok"), {case for case in expected_listing
                                                                if case[0] == "app::math::answer::ok"}),
        ("named-only", ("--filter", "verify_api::api"), {case for case in expected_listing
                                                        if case[0] == "verify_api::api"}),
    )
    for label, flags, expected in cases:
        for compiler, suffix in ((seed, "seed"), (driver, "dev")):
            listed, _ = cli(compiler, f"test-complete-list-{label}-{suffix}", "test", manifest, "--list",
                            *flags, offline=True)
            observed = []
            for line in listed.decode("utf-8").rstrip("\r\n").splitlines():
                name, location = line.rsplit(" (", 1)
                path, row, column = location.removesuffix(")").rsplit(":", 2)
                source = Path(path)
                if source.is_absolute():
                    source = source.resolve().relative_to(root.resolve())
                observed.append((name, source.as_posix(), int(row), int(column)))
            require(len(observed) == len(expected) and set(observed) == expected,
                    f"Listing lost qualified names, source locations, or selected cases for {label} ({suffix})")
        reports = {(b"FAIL " if case[0] == "verify_api" else b"PASS ") + case[0].encode() for case in expected}
        status = int(any(case[0] == "verify_api" for case in expected))
        output, _ = candidate_test(f"test-execution-{label}-dev", manifest, *flags, status=status)
        require(len(test_reports(output)) == len(expected) and set(test_reports(output)) == reports,
                f"Test execution skipped or misreported selected entries for {label}")

    integration_main.write_text('fn main() -> i32 { return 7; }\n', encoding="utf-8")
    output, _ = candidate_test("test-failing-standalone-dev", manifest, "--target", "verify_api", status=1)
    require(test_reports(output) == [b"FAIL verify_api"], "Standalone nonzero status was not normalized")

    other = root / "src/other"
    other.mkdir()
    other.joinpath("main.zeo").write_text('fn main() -> i32 { return 0; }\n', encoding="utf-8")
    with manifest.open("a", encoding="utf-8") as stream:
        stream.write('[targets.verify_other]\nkind = "executable"\nroot-module = "other"\nintegration-test = true\n')
    output, _ = candidate_test("test-multiple-standalone-dev", manifest, "--filter", "verify_", status=1)
    require(set(test_reports(output)) == {b"FAIL verify_api", b"PASS verify_other"},
            "Multiple standalone entries did not each report a result")


    integration_main.write_text('fn helper() -> i32 { return 0; }\n', encoding="utf-8")
    for name, flags, expected in (
        ("all", (), {b"verify_api", b"verify_other", b"app::main::passes", b"app::math::answer::ok"}),
        ("target", ("--target", "verify_api"), {b"verify_api"}),
        ("filter", ("--filter", "verify_api"), {b"verify_api"}),
    ):
        for compiler, suffix in ((seed, "seed"), (driver, "dev")):
            listed, _ = cli(compiler, f"test-missing-main-list-{name}-{suffix}", "test", manifest, "--list", *flags,
                            offline=True)
            require({line.split(b" (", 1)[0] for line in listed.splitlines() if line} == expected,
                    "Listing lost a standalone target without a main")
        stdout, stderr = candidate_test(f"test-missing-main-{name}-dev", manifest, *flags,
                                        "--diagnostic-format=json", status=1)
        diagnostics = json.loads(stderr)["diagnostics"]
        require(stdout == b"" and any(row["code"] == "E0001" and "missing entry point" in row["message"]
                                      and Path(row["primary"]["path"]).as_posix().endswith("src/integration/main.zeo")
                                      for row in diagnostics),
                "A selected standalone target with a missing main did not fail at its source")
    output, _ = candidate_test("test-filter-excludes-missing-main-dev", manifest, "--filter", "passes")
    require(test_reports(output) == [b"PASS app::main::passes"], "A missing entry affected a separate selected test")

    manifest.write_text(manifest.read_text(encoding="utf-8").replace('root-module = "other"', 'root-module = "integration"'),
                        encoding="utf-8")
    integration_main.write_text('fn main() -> i32 { return 17; }\ntest "aliased" {}\n', encoding="utf-8")
    for name, flags, expected in (
        ("all", (), {b"verify_api", b"verify_other", b"verify_api::aliased", b"verify_other::aliased",
                     b"app::main::passes", b"app::math::answer::ok"}),
        ("second", ("--filter", "verify_other"), {b"verify_other", b"verify_other::aliased"}),
        ("second-named", ("--target", "verify_other", "--filter", "::aliased"), {b"verify_other::aliased"}),
    ):
        for compiler, suffix in ((seed, "seed"), (driver, "dev")):
            listed, _ = cli(compiler, f"test-alias-list-{name}-{suffix}", "test", manifest, "--list", *flags,
                            offline=True)
            labels = [line.split(b" (", 1)[0] for line in listed.splitlines() if line]
            require(len(labels) == len(expected) and set(labels) == expected,
                    "Targets sharing a module lost separate identities")
        failing = {b"verify_api", b"verify_other"} & expected
        output, _ = candidate_test(f"test-alias-execute-{name}-dev", manifest, *flags, status=int(bool(failing)))
        reports = {(b"FAIL " if label in failing else b"PASS ") + label for label in expected}
        require(len(test_reports(output)) == len(expected) and set(test_reports(output)) == reports,
                "An aliased target was skipped or reported under a different identity")


    manifest.write_text(manifest.read_text(encoding="utf-8").split("[targets.verify_other]", 1)[0], encoding="utf-8")
    integration_main.write_text('fn helper() -> i32 { return 0; }\n', encoding="utf-8")
    integration_sidecar = integration / "main_test.zeo"
    integration_sidecar.write_text('test "paired" {}\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        listed, _ = cli(compiler, f"test-integration-sidecar-list-{suffix}", "test", manifest, "--list", "--filter",
                        "verify_api::paired", offline=True)
        require(listed.startswith(b"verify_api::paired (") and b"main_test.zeo:1:6)" in listed,
                "Listing omitted the integration sidecar location")
    output, _ = candidate_test("test-integration-sidecar-pass-dev", manifest, "--filter", "verify_api::paired")
    require(test_reports(output) == [b"PASS verify_api::paired"], "Integration sidecar test was skipped")
    integration_sidecar.write_text('test "paired" { return Result.Err(1); }\n', encoding="utf-8")
    output, _ = candidate_test("test-integration-sidecar-fail-dev", manifest, "--filter", "verify_api::paired", status=1)
    require(test_reports(output) == [b"FAIL verify_api::paired"], "Integration sidecar failure was not reported")


def test_isolation(out, checkout, driver, seed, env):
    root = checkout / "isolation"
    app = root / "src/app"
    api = root / "src/api"
    app.mkdir(parents=True)
    api.mkdir()
    manifest = root / "package.toml"
    manifest.write_text(
        'manifest-version = 1\ncommon-sources = ["src/stop.c"]\n'
        '[package]\nname = "demo"\nversion = "0.1.0"\nsource-root = "src"\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"\n'
        '[targets.verify_api]\nkind = "executable"\nroot-module = "api"\nintegration-test = true\n',
        encoding="utf-8",
    )
    (root / "src/stop.c").write_text(
        '#include <stdio.h>\n#include <stdlib.h>\n'
        'void stop_test(void) { puts("successful output"); exit(0); }\n',
        encoding="utf-8",
    )
    (api / "main.zeo").write_text(
        "extern C fn stop_test() -> void;\nfn main() -> i32 { unsafe { stop_test(); } return 0; }\n",
        encoding="utf-8",
    )
    (app / "main.zeo").write_text(
        'fn main() -> i32 { return 0; }\n'
        'fn divide(x: i32) -> i32 { return 42 / x; }\n'
        'test "broken" { const answer = divide(0); }\n'
        'test "continues" {}\n',
        encoding="utf-8",
    )
    (root / "src/root.zeo").write_text('test "root" {}\n', encoding="utf-8")
    for label, compiler in (("seed", seed), ("candidate", driver)):
        output, stderr = invoke(out, f"isolate-tests-{label}", [compiler, "test", manifest],
                                cwd=root, env=env, status=1)
        require(test_reports(output) == [
            b"PASS verify_api", b"FAIL app::main::broken", b"PASS app::main::continues", b"PASS demo::root::root",
        ], "Early exit or trap skipped a selected test")
        require(b"FAIL app::main::broken: runtime trap; exit 101" in output
                and b"src/app/main.zeo:3:6" in output.replace(b"\\", b"/")
                and b'  | test "broken" { const answer = divide(0); }' in output
                and b"  |      ^" in output and b"Zeo panic: division by zero" in output
                and b"successful output" not in output
                and b"1 test(s) failed" in stderr, "Test failure lost its reason, source excerpt, or captured stream")
        output, _ = invoke(out, f"test-root-filter-{label}", [compiler, "test", manifest, "--filter", "demo::root::root"],
                           cwd=root, env=env)
        require(test_reports(output) == [b"PASS demo::root::root"], "Filter lost the root package prefix")


    (api / "main.zeo").write_text(
        "extern C fn noisy_test() -> i32;\nfn main() -> i32 { unsafe { return noisy_test(); } }\n",
        encoding="utf-8",
    )
    (root / "src/stop.c").write_text(
        "#include <stdio.h>\n"
        "#ifdef _WIN32\n#include <fcntl.h>\n#include <io.h>\n#endif\n"
        "static void noise(FILE *stream, int fill) {\n"
        '    const unsigned char lead[] = {0xe2, 0x82, 0xac};\n'
        '    const unsigned char ending[] = {0x80, 0xe2, 0x82, 10, 101, 110, 100, 10};\n'
        '    fputs("discard this prefix!\\n", stream);\n'
        "    for (int i = 0; i < 68000; ++i) fputc('P', stream);\n"
        "    fwrite(lead, 1, sizeof(lead), stream);\n"
        "    for (size_t i = 0; i < 65536 - 2 - sizeof(ending); ++i) fputc(fill, stream);\n"
        "    fwrite(ending, 1, sizeof(ending), stream);\n"
        "}\n"
        "int noisy_test(void) {\n"
        "#ifdef _WIN32\n_setmode(_fileno(stdout), _O_BINARY); _setmode(_fileno(stderr), _O_BINARY);\n#endif\n"
        "    noise(stdout, 'X'); noise(stderr, 'Y'); return 17;\n"
        "}\n",
        encoding="utf-8",
    )
    captures = []
    for label, compiler in (("seed", seed), ("candidate", driver)):
        output, _ = invoke(out, f"bounded-test-capture-{label}",
                           [compiler, "test", manifest, "--target", "verify_api"],
                           cwd=root, env=env, status=1)
        output = output.replace(b"\r\n", b"\n")
        excerpt = output.split(b"  stdout:\n", 1)[1]
        require(output.count(b"[earlier output truncated]") == 2 and b"discard this prefix!" not in output,
                "Long failed output was not bounded independently by stream")
        require(excerpt.count("�".encode()) == 8 and excerpt.count(b"    end\n") == 2,
                "Retained test tails lost their ends or malformed UTF-8 replacement")
        captures.append(excerpt)
    require(captures[0] == captures[1], "The emitted test failure tails differ from the seed")

    (root / "src/stop.c").write_text(
        '#include <stdio.h>\n'
        'int noisy_test(void) { return 0; }\n'
        'void deferred_output(void) { puts("cleanup ran"); }\n',
        encoding="utf-8",
    )
    (app / "main.zeo").write_text(
        'extern C fn deferred_output() -> void;\n'
        'fn main() -> i32 { return 0; }\n'
        'fn failure() -> Result<void, i32> { return Result.Err(7); }\n'
        'test "explicit error" { return Result.Err(29); }\n'
        'test "precise propagation" {\n'
        '    defer { unsafe { deferred_output(); } }\n'
        '    try failure();\n'
        '}\n'
        'test "still runs" {}\n',
        encoding="utf-8",
    )
    for label, compiler in (("seed", seed), ("candidate", driver)):
        output, _ = invoke(out, f"test-propagation-site-{label}", [compiler, "test", manifest, "--target", "app"],
                           cwd=root, env=env, status=1)
        output = output.replace(b"\\", b"/").replace(b"\r\n", b"\n")
        require(test_reports(output) == [
            b"FAIL app::main::explicit error", b"FAIL app::main::precise propagation",
            b"PASS app::main::still runs", b"PASS demo::root::root",
        ], "Propagated errors skipped a later test")
        require(b"src/app/main.zeo:4:6\n  | test " in output and b"Zeo test error code: 29" in output,
                "An explicit error return lost the declaration fallback")
        require(b"src/app/main.zeo:7:5\n  |     try failure();\n  |     ^\n" in output
                and b"  stdout:\n    cleanup ran\n" in output and b"Zeo test error code: 7" in output,
                "Propagation lost its expression location or skipped deferred cleanup")


def test_capture_supervision(out, checkout, cc, env):
    work = out / "capture-supervision"
    work.mkdir()
    source = checkout / FIXTURE / "native/test_capture.c"
    native = checkout / "compiler/src/native"
    image = work / "test_capture.exe"
    invoke(out, "compile-capture-supervision", [cc, "/nologo", "/std:c17", "/Gy", "/D_CRT_SECURE_NO_WARNINGS",
           f"/I{native}", f"/Fe:{image}", source, "/link", "/OPT:REF"], cwd=work, env=env)
    invoke(out, "test-capture-supervision", [image], cwd=work, env=env, timeout=25)


def check_test_contexts(out, checkout, driver, seed, env):
    root = checkout / "test-check-contexts"
    app = root / "src/app"
    integration = root / "src/integration"
    app.mkdir(parents=True)
    integration.mkdir()
    manifest = root / "package.toml"
    package = (
        'manifest-version = 1\n[package]\nname = "test-contexts"\nversion = "0.1.0"\nsource-root = "src"\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"\n'
    )
    integration_target = (
        '[targets.verify_api]\nkind = "executable"\nroot-module = "integration"\nintegration-test = true\n'
    )
    manifest.write_text(package + integration_target, encoding="utf-8")
    main = app / "main.zeo"
    sidecar = app / "main_test.zeo"
    integration_main = integration / "main.zeo"
    production = 'fn main() -> i32 { return 0; }\n'
    main.write_text(production + 'test "inline helper" { const answer = helper(); }\n', encoding="utf-8")
    sidecar.write_text('fn helper() -> i32 { return 42; }\n', encoding="utf-8")
    integration_main.write_text('test "integration only" {}\n', encoding="utf-8")

    def check(compiler, label, *args, status=0):
        return invoke(out, label, [compiler, "check", manifest, *args], cwd=root, env=env, status=status)

    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        check(compiler, f"check-sidecar-helper-{suffix}")
        check(compiler, f"check-named-integration-{suffix}", "--target", "verify_api")
    stdout, _ = invoke(out, "test-sidecar-helper-dev",
                       [driver, "test", manifest, "--filter", "inline helper", "--runtime-root", checkout],
                       cwd=root, env=env)
    require(test_reports(stdout) == [b"PASS app::main::inline helper"], "Inline test lost its paired helper")
    main.write_text('fn main() -> i32 { return helper(); }\n', encoding="utf-8")
    _, stderr = check(driver, "check-production-helper-excluded", status=1)
    require(b"unknown function 'helper'" in stderr, "Production acquired a test-only helper")

    main.write_text(production + 'test "duplicate" {}\ntest "duplicate" {}\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        check(compiler, f"check-duplicate-inline-{suffix}")
    _, stderr = invoke(out, "test-duplicate-inline-dev", [driver, "test", manifest, "--list"], cwd=root, env=env, status=1)
    require(b"duplicate named test" in stderr, "Test discovery accepted duplicate inline tests")

    main.write_text(production, encoding="utf-8")
    sidecar.write_text('test "sidecar error" { missing_sidecar(); }\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        _, stderr = check(compiler, f"check-invalid-sidecar-{suffix}", status=1)
        require(b"main_test.zeo" in stderr and b"unknown function 'missing_sidecar'" in stderr,
                "Check skipped the invalid paired sidecar")
    sidecar.write_text("", encoding="utf-8")
    integration_main.write_text('test "integration error" { missing_integration(); }\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        for name, flags in (("default", ()), ("explicit", ("--target", "verify_api"))):
            _, stderr = check(compiler, f"check-invalid-integration-{name}-{suffix}", *flags, status=1)
            require(b"unknown function 'missing_integration'" in stderr, "Check skipped an integration test body")
        check(compiler, f"check-integration-excluded-{suffix}", "--target", "app")

    main.write_text('export C fn value() -> i32 { return 0; }\ntest "excluded" { missing_inline(); }\n',
                    encoding="utf-8")
    for width in (32, 64):
        manifest.write_text(package.replace('"executable"', '"shared-library"') +
                            f'platform = "wasm{width}-freestanding"\n', encoding="utf-8")
        for compiler, suffix in ((seed, "seed"), (driver, "dev")):
            check(compiler, f"check-freestanding-{width}-{suffix}")


    manifest.write_text(package + integration_target, encoding="utf-8")
    main.write_text(production, encoding="utf-8")
    sidecar.write_text("", encoding="utf-8")
    app.joinpath("unpaired_test.zeo").write_text('test "unpaired for check" {}\n', encoding="utf-8")
    integration_main.write_text('test "integration only" {}\n', encoding="utf-8")
    # Unpaired tests can be checked. The test runner still enforces pairing.
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        check(compiler, f"check-unpaired-unit-valid-{suffix}", "--target", "app")
    _, stderr = invoke(out, "test-unpaired-unit-list-dev", [driver, "test", manifest, "--list"], cwd=root, env=env, status=1)
    require(b"paired" in stderr, "Test discovery changed its pairing restriction")
    app.joinpath("unpaired_test.zeo").write_text("", encoding="utf-8")
    sidecar.write_text('fn unused() -> i32 { return missing_helper(); }\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        check(compiler, f"check-unused-test-helpers-{suffix}", "--target", "app")

    deep = integration / "deep"
    deep.mkdir()
    deep.joinpath("file.zeo").write_text('pub fn value() -> i32 { return 0; }\ntest "deep" { missing_deep(); }\n',
                                       encoding="utf-8")
    integration_main.write_text('use integration.deep as deep;\nfn main() -> i32 { return deep.value(); }\n',
                                encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        for name, flags in (("default", ()), ("explicit", ("--target", "verify_api"))):
            _, stderr = check(compiler, f"check-invalid-imported-test-{name}-{suffix}", *flags, status=1)
            require(b"unknown function 'missing_deep'" in stderr and b"file.zeo" in stderr,
                    "A selected integration skipped a test in its imported module")

    integration_sidecar = integration / "main_test.zeo"
    integration_sidecar.write_text('test "paired only" {}\n', encoding="utf-8")
    integration_main.write_text('fn helper() -> i32 { return 1; }\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        for name, flags in (("default", ()), ("explicit", ("--target", "verify_api"))):
            _, stderr = check(compiler, f"check-paired-only-{name}-{suffix}", *flags, status=1)
            require(b"missing entry point" in stderr, "A sidecar test satisfied production entry eligibility")
    integration_main.write_text('fn main(param: i32) -> i32 { return param; }\ntest "inline" {}\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        _, stderr = check(compiler, f"check-default-invalid-main-{suffix}", status=1)
        require(b"entry point must be" in stderr, "Default check ignored an invalid integration main")
    integration_main.write_text('fn main() -> i32 { return sidecar_helper(); }\n', encoding="utf-8")
    integration_sidecar.write_text('fn sidecar_helper() -> i32 { return 0; }\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        _, stderr = check(compiler, f"check-default-integration-production-helper-{suffix}", status=1)
        require(b"unknown function 'sidecar_helper'" in stderr, "Integration production acquired a test helper")

    main.write_text('export C fn value() -> i32 { return 0; }\ntest "excluded" { missing_inline(); }\n',
                    encoding="utf-8")
    manifest.write_text(package.replace('"executable"', '"shared-library"') + 'platform = "wasm32-freestanding"\n'
                        + integration_target, encoding="utf-8")
    integration_main.write_text('test "hosted" { missing_hosted(); }\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        _, stderr = check(compiler, f"check-freestanding-hosted-integration-{suffix}", status=1)
        require(b"unknown function 'missing_hosted'" in stderr and b"missing_inline" not in stderr,
                "A freestanding primary target suppressed a hosted integration test")

    main.write_text('export C fn value() -> i32 { return 0; }\n', encoding="utf-8")
    manifest.write_text(package.replace('"executable"', '"shared-library"') + integration_target, encoding="utf-8")
    integration_main.write_text('test "hosted named only" {}\n', encoding="utf-8")
    for compiler, suffix in ((seed, "seed"), (driver, "dev")):
        check(compiler, f"check-library-with-named-integration-{suffix}")


def check_platform_test_contexts(out, checkout, driver, seed, env):
    root = checkout / "platform-test-contexts"
    app = root / "src/app"
    integration = root / "src/integration"
    shared = root / "src/shared"
    for directory in (app, integration, shared):
        directory.mkdir(parents=True)
    manifest = root / "package.toml"
    integration_main = integration / "main.zeo"
    integration_sidecar = integration / "main_test.zeo"
    shared_main = shared / "value.zeo"
    shared_sidecar = shared / "value_test.zeo"
    app_main = app / "main.zeo"
    app_export = 'export C fn app_value() -> i32 { return 0; }\n'
    integration_entry = 'fn main() -> i32 { return 0; }\n'
    shared_value = 'pub fn value() -> i32 { return 0; }\n'

    def configure(primary, api):
        manifest.write_text(
            'manifest-version = 1\n[package]\nname = "platform-tests"\nversion = "0.1.0"\nsource-root = "src"\n'
            f'[targets.app]\nkind = "shared-library"\nroot-module = "app"\nplatform = "{primary}"\n'
            f'[targets.api]\nkind = "executable"\nroot-module = "integration"\nplatform = "{api}"\n'
            'integration-test = true\n',
            encoding="utf-8",
        )

    def check(label, *flags, diagnostic=None):
        for compiler, suffix in ((seed, "seed"), (driver, "dev")):
            _, stderr = invoke(out, f"platform-check-{label}-{suffix}", [compiler, "check", manifest, *flags],
                               cwd=root, env=env, status=int(diagnostic is not None))
            if diagnostic is not None:
                require(diagnostic in stderr, f"{label} ({suffix}) did not report the selected source error")

    for width in (32, 64):
        freestanding = f"wasm{width}-freestanding"
        app_main.write_text(app_export, encoding="utf-8")
        for source in ("inline", "sidecar"):
            bad_test = 'test "excluded" { missing_freestanding_test(); }\n'
            integration_main.write_text(integration_entry + (bad_test if source == "inline" else ""), encoding="utf-8")
            integration_sidecar.write_text(bad_test if source == "sidecar" else "", encoding="utf-8")
            for primary in ("host", freestanding):
                configure(primary, freestanding)
                check(f"{width}-{primary}-api-{source}-default")
                check(f"{width}-{primary}-api-{source}-explicit", "--target", "api")

        configure(freestanding, freestanding)
        integration_main.write_text('fn main(arg: i32) -> i32 { return arg; }\n', encoding="utf-8")
        check(f"{width}-production-main-default", diagnostic=b"entry point must be fn main() -> i32")
        check(f"{width}-production-main-explicit", "--target", "api", diagnostic=b"entry point must be fn main() -> i32")
        integration_main.write_text('fn main() -> i32 { return missing_production(); }\n', encoding="utf-8")
        check(f"{width}-production-body", "--target", "api", diagnostic=b"unknown function 'missing_production'")

        configure(freestanding, "host")
        integration_sidecar.write_text("", encoding="utf-8")
        integration_main.write_text('use shared as lib;\nfn main() -> i32 { return lib.value(); }\n', encoding="utf-8")
        shared_main.write_text(shared_value + 'test "imported" { missing_imported_test(); }\n', encoding="utf-8")
        shared_sidecar.write_text("", encoding="utf-8")
        check(f"{width}-host-only-import", diagnostic=b"unknown function 'missing_imported_test'")
        check(f"{width}-host-explicit-import", "--target", "api", diagnostic=b"unknown function 'missing_imported_test'")
        check(f"{width}-freestanding-explicit", "--target", "app")

        app_main.write_text('use shared as lib;\nexport C fn app_value() -> i32 { return lib.value(); }\n',
                            encoding="utf-8")
        check(f"{width}-same-import", diagnostic=b"unknown function 'missing_imported_test'")
        check(f"{width}-same-import-freestanding-only", "--target", "app")
        shared_main.write_text(shared_value, encoding="utf-8")
        shared_sidecar.write_text('test "imported sidecar" { missing_imported_sidecar(); }\n', encoding="utf-8")
        check(f"{width}-same-sidecar", diagnostic=b"unknown function 'missing_imported_sidecar'")
        check(f"{width}-same-sidecar-freestanding-only", "--target", "app")

        app_main.write_text(app_export + 'pub fn value() -> i32 { return 0; }\n'
                            'test "reachable target" { missing_reachable_target(); }\n', encoding="utf-8")
        integration_main.write_text('use app as lib;\nfn main() -> i32 { return lib.value(); }\n', encoding="utf-8")
        check(f"{width}-freestanding-root-reachable", diagnostic=b"unknown function 'missing_reachable_target'")
        check(f"{width}-freestanding-root-explicit", "--target", "app")

    configure("host", "host")
    app_main.write_text('use integration as lib;\nexport C fn app_value() -> i32 { return lib.value(); }\n',
                        encoding="utf-8")
    integration_main.write_text(integration_entry + shared_value +
                                'test "reachable integration" { missing_reachable_integration(); }\n', encoding="utf-8")
    check("host-explicit-imports-integration", "--target", "app", diagnostic=b"unknown function 'missing_reachable_integration'")


def native_limits(out, checkout, driver, seed, env, cc):
    root = checkout / "native-limits"
    sources = root / "src/app"
    sources.mkdir(parents=True)
    manifest = root / "package.toml"
    image = root / "app.exe"
    base = (
        'manifest-version = 1\n[package]\nname = "native-limits"\nversion = "0.1.0"\nsource-root = "src"\n'
        '[targets.app]\nkind = "executable"\nroot-module = "app"\n'
    )
    main = sources / "main.zeo"
    main.write_text('fn main() -> i32 { return 0; }\n', encoding="utf-8")
    manifest.write_text(base, encoding="utf-8")

    def cli(compiler, label, *flags, status=0, output=image):
        args = [compiler, "build", manifest, "-o", output, *flags]
        if compiler == driver:
            args += ["--runtime-root", checkout]
        return invoke(out, label, args, cwd=root, env=env, status=status)

    cli(driver, "limits-hosted-executable")
    previous = digest(image)
    _, stderr = cli(driver, "limits-alternate-linker", "--linker", "lld", status=1)
    require(b"unsupported native build option" in stderr and digest(image) == previous,
            "Unsupported alternate linker changed the existing executable")
    slot_image = root / "slot/seed.exe"
    cli(seed, "limits-link-slot-seed", "--linker", "system", "--incremental-link", output=slot_image)
    slots = sorted(path.relative_to(root).as_posix() for path in slot_image.parent.rglob("slot-*.pdb"))
    require(slots, "The pinned seed did not publish a link-slot PDB")
    save(out / "limits-link-slots.json", slots)
    _, stderr = cli(driver, "limits-link-slot", "--incremental-link", "--explain", status=1)
    require(b"unsupported native build option" in stderr and digest(image) == previous,
            "Unsupported incremental link changed the existing executable")
    manifest.write_text(base + '\n[c.windows-x64]\ndefines = { WITNESS = "42" }\n', encoding="utf-8")
    cli(seed, "limits-native-defines-seed", output=root / "defines-seed.exe")
    _, stderr = cli(driver, "limits-native-defines", status=1)
    require(b"unsupported native build configuration" in stderr and digest(image) == previous,
            "An unsupported native define changed the executable")
    for kind in ("static-library", "shared-library"):
        manifest.write_text(base.replace('"executable"', f'"{kind}"'), encoding="utf-8")
        main.write_text('export C fn value() -> i32 { return 0; }\n', encoding="utf-8")
        suffix = "lib" if kind == "static-library" else "dll"
        cli(seed, f"limits-{kind}-seed", output=root / f"seed.{suffix}")
        _, stderr = cli(driver, f"limits-{kind}", status=1)
        require(b"select one native executable target" in stderr and digest(image) == previous,
                f"Unsupported {kind} changed the existing executable")

    generator_source = root / "generator.c"
    generator = root / "generator.exe"
    generator_source.write_text(
        '#include <stdio.h>\n'
        'int main(int argc, char **argv) {\n'
        '    if (argc != 2) return 2;\n'
        '    if (argv[1][0] == \'f\') { fputs("generator witness failure\\n", stderr); return 3; }\n'
        '    FILE *out = fopen("module.zeo", "wb");\n'
        '    if (!out) return 4;\n'
        '    fputs("pub fn value() -> i32 { return 42; }\\n", out);\n'
        '    return fclose(out);\n'
        '}\n', encoding="utf-8",
    )
    invoke(out, "limits-generator-compile", [cc, "/nologo", "/D_CRT_SECURE_NO_WARNINGS",
                                             f"/Fe:{generator}", generator_source], cwd=root, env=env)
    main.write_text('use generated;\nfn main() -> i32 { return generated.value(); }\n', encoding="utf-8")
    build_step = (
        '\n[build-steps.generate]\ntool = "generator.exe"\ncache = false\nargs = ["succeed"]\n'
        'outputs = { generated = "module.zeo" }\n'
    )
    manifest.write_text(base + build_step, encoding="utf-8")
    seed_image = root / "external-seed.exe"
    cli(seed, "limits-external-seed", output=seed_image)
    invoke(out, "limits-external-seed-output", [seed_image], cwd=root, env=env, status=42)
    seed_digest = digest(seed_image)
    manifest.write_text(base + build_step.replace('"succeed"', '"fail"'), encoding="utf-8")
    _, stderr = cli(seed, "limits-external-seed-failure", output=seed_image, status=1)
    require(b"generator witness failure" in stderr and digest(seed_image) == seed_digest,
            "The external generator failure changed the seed's previous image")
    _, stderr = cli(driver, "limits-external-dev", status=1)
    require(b"supports the controlled zeo:template" in stderr and digest(image) == previous,
            "The unsupported external generator changed the development driver's previous image")


def test_reports(output):
    *rows, summary = output.splitlines()
    reports = []
    passed = 0
    failed = 0
    for index, row in enumerate(rows):
        if row.startswith(b"PASS "):
            passed += 1
            reports.append(row)
        elif row.startswith(b"FAIL "):
            failed += 1
            name, reason = row.rsplit(b": ", 1)
            require(reason and rows[index + 1].startswith(b"  --> "), "Test failure lost its reason or source location")
            reports.append(name)
        else:
            require(row.startswith(b"  "), "A test emitted output outside its result report")
    require(summary == f"{passed} passed; {failed} failed".encode(),
            "Test summary did not match the reported outcomes")
    return reports


def compiler_tests(out, archive_path, cache, driver, env):
    checkout = out / "compiler-tests"
    unpack(archive_path, checkout, cache)
    stdout, _ = invoke(out, "stage2-compiler-tests", [driver, "test", PACKAGE, *FLAGS], cwd=checkout, env=env,
                       timeout=1200)
    lines = test_reports(stdout)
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
    fixture(out, witness, stage2, seed, env, os.environ["PATH"], cc)
    test_selection(out, witness, stage2, seed, env)
    test_isolation(out, witness, stage2, seed, env)
    test_capture_supervision(out, witness, cc, env)
    check_test_contexts(out, witness, stage2, seed, env)
    check_platform_test_contexts(out, witness, stage2, seed, env)
    native_limits(out, witness, stage2, seed, env, cc)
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

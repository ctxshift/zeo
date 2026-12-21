"""Prepare indexed Zeo C snapshots and replay the compiler fixed point."""

import argparse
from hashlib import file_digest, sha256
from importlib import import_module
import json
import os
from pathlib import Path
import platform
import re
import shutil
import sys
import tarfile
from urllib.request import urlopen

from compiler_prerequisite_workload import Evidence, digest, require


snapshot = import_module("bootstrap-snapshot")
io = snapshot.io
ROOT = Path(__file__).resolve().parents[1]
INDEX = ROOT / "docs/bootstrap-snapshot-v1.json"


def read_index():
    index = json.loads(INDEX.read_bytes())
    require(index["format"] == 1 and set(index["hosts"]) == set(snapshot.HOSTS), "Unexpected snapshot index")
    return index


def archive_name(index, host):
    return f"zeo-bootstrap-v1-{host}-{index['source_revision'][:12]}.tar"


def unpack_verified(archive, checksum, destination):
    with archive.open("rb") as stream:
        require(file_digest(stream, "sha256").hexdigest() == checksum, f"Archive SHA-256 mismatch: {archive.name}")
        stream.seek(0)
        destination.mkdir(parents=True)
        with tarfile.open(fileobj=stream) as tar:
            tar.extractall(destination, filter="data")


def hydrate(cache):
    published = import_module("verify-compiler-prerequisites")
    for name, version, checksum in published.ARCHIVES:
        filename = f"{name}-{version}.tar.gz"
        url = f"{published.STDLIB}/releases/download/{name}-v{version}/{filename}"
        archive = cache.parent / filename
        with urlopen(url, timeout=120) as response, archive.open("xb") as stream:
            stream.write(response.read(64 * 1024 * 1024 + 1))
        unpack_verified(archive, checksum, cache / "zeo" / name / version)


def prepare(args, index, out):
    cache = args.package_cache.resolve(strict=True) if args.package_cache else out / "packages"
    if not args.package_cache:
        hydrate(cache)
    archives = out / "archives"
    archives.mkdir()
    for host, entry in index["hosts"].items():
        bundle = args.bundles / f"bootstrap-host-io-{host}" / "h0/bundle"
        packed = out / host
        packed.mkdir()
        snapshot.pack(argparse.Namespace(bundle=bundle, bundle_sha256=entry["host_io_manifest_sha256"],
                                        revision=index["source_revision"], package_cache=cache,
                                        regenerate_with=None), packed)
        archive = packed / archive_name(index, host)
        require(digest(archive) == entry["archive_sha256"], f"Indexed archive mismatch: {host}")
        require(digest(packed / "snapshot/snapshot.json") == entry["manifest_sha256"],
                f"Indexed manifest mismatch: {host}")
        shutil.copyfile(archive, archives / archive.name)


def check_tool_path(path):
    for name in ("rustc", "cargo", "zeo", "zeo-dev", "lean", "lake", "elan"):
        require(not shutil.which(name, path=path), f"Fallback tool on offline PATH: {name}")


def offline_tools(out, evidence):
    cc = io.tool("cl.exe" if os.name == "nt" else os.environ.get("CC", "cc"))
    cmake, ninja = io.tool("cmake"), io.tool("ninja")
    env = io.offline_environment(cc, out)
    # The archived runner resolves these build utilities before narrowing PATH for its children.
    directories = [str(cmake.parent), str(ninja.parent), *env["PATH"].split(os.pathsep)]
    env["PATH"] = os.pathsep.join(dict.fromkeys(directories))
    if os.name != "nt":
        env["CC"] = str(cc)
    check_tool_path(env["PATH"])
    evidence.record("environment", env)
    evidence.record("python", {"executable": sys.executable, "version": sys.version})
    if os.name == "nt":
        evidence.run("linker", cc.parent / "link.exe", "/?", cwd=out, env=env, codes=(0, 1100))
    elif platform.system() == "Darwin":
        evidence.run("linker", "/usr/bin/ld", "-v", cwd=out, env=env, codes=(0, 1))
        evidence.run("sdk", "/usr/bin/xcrun", "--show-sdk-version", cwd=out, env=env)
    else:
        linker = evidence.run("linker-path", cc, "-print-prog-name=ld", cwd=out, env=env).stdout.decode().strip()
        path = shutil.which(linker, path=env["PATH"])
        require(path, f"Required linker unavailable: {linker}")
        evidence.run("linker", path, "--version", cwd=out, env=env)
        evidence.run("sdk", "/usr/bin/getconf", "GNU_LIBC_VERSION", cwd=out, env=env)
    return env


def project_probe(fixture, std):
    manifest = fixture / "package.toml"
    manifest.write_bytes(snapshot.replace_once(manifest.read_bytes().replace(b"\r\n", b"\n"),
                                             b'std = { registry = "zeo",', b'std = { registry = "bootstrap",'))
    lock = fixture / "package.lock"
    data = lock.read_bytes().replace(b"\r\n", b"\n")
    require(data.count(std["published_id"].encode()) == 2, "Unexpected probe Std lock references")
    lock.write_bytes(snapshot.replace_once(data.replace(std["published_id"].encode(), std["id"].encode()),
                                           f'source = "registry:zeo"\ncontent-hash = "{std["published_content_hash"]}"'.encode(),
                                           f'source = "registry:bootstrap"\ncontent-hash = "{std["content_hash"]}"'.encode()))


def development_args(args, output, runtime):
    command = args[0]
    if command in ("build", "emit-c"):
        cache = args.index("--cache-dir")
        del args[cache:cache + 2]
    if command == "emit-c":
        # The development driver writes separate C units to a positional directory.
        del args[2:4]
        flags = []
        for name in ("--profile", "--runtime-checks", "--float-mode"):
            if name in args:
                position = args.index(name)
                flags.extend(args[position:position + 2])
                del args[position:position + 2]
        args[2:2] = [str(output), *flags]
    if command in ("build", "test"):
        position = next((i for i, arg in enumerate(args) if arg.startswith("--diagnostic-format=")), len(args))
        args[position:position] = ["--runtime-root", str(runtime), "--no-cache"]
    return args


def run_emitted_program(root, generated, out, env, evidence):
    hashes = snapshot.emitted_files(generated)
    units = [generated / name for name in hashes if name.endswith(".c")]
    includes = (root / "source/compiler/src/native", root / "source/src/codegen/runtime")
    work = out / "native-witness"
    work.mkdir()
    binary = work / ("app" + io.EXE)
    if os.name == "nt":
        cc = shutil.which("cl.exe", path=env["PATH"])
        flags = ["/nologo", "/std:c17", "/utf-8", "/fp:strict", "/MT", f"/Fe{binary}",
                 *(f"/I{directory}" for directory in includes)]
    else:
        cc = env["CC"]
        flags = ["-std=c17", "-ffp-contract=off", "-frounding-math", "-fexcess-precision=standard",
                 "-o", binary, *(f"-I{directory}" for directory in includes)]
    evidence.run("compile-emitted", cc, *flags, *units, cwd=work, env=env)
    result = evidence.run("run-emitted", binary, cwd=work, env=env)
    require(result.stdout == result.stderr == b"", "Unexpected output from emitted corpus executable")
    evidence.record("emitted-program", {"c": hashes, "sha256": digest(binary)})


# Keep the expected source inventory independent of the files delivered to the replay host.
CORPUS_PATHS = frozenset("""
invalid/package.toml
invalid/src/app/main.zeo
probe/package.lock
probe/package.toml
probe/reject/borrowed_node.zeo
probe/reject/incomplete_match.zeo
probe/reject/integer_width.zeo
probe/reject/live_region.zeo
probe/reject/missing_cleanup.zeo
probe/reject/missing_module.zeo
probe/reject/recursive_value.zeo
probe/src/driver/child.zeo
probe/src/driver/files.zeo
probe/src/driver/main.zeo
probe/src/expression/parse.zeo
probe/src/expression/tree.zeo
probe/src/expression/tree_test.zeo
runtime/trap.zeo
valid/package.toml
valid/src/app/counter.zeo
valid/src/app/counter_test.zeo
valid/src/app/main.zeo
valid/src/testing/testing.zeo
valid/src/tests/api/main.zeo
verification/README.md
verification/package.toml
verification/proofs/flag.caller_precondition.lean
verification/proofs/flag_round_trip.lean
verification/proofs/flag_round_trip.witness.lean
verification/proofs/flag_wire_codes.lean
verification/proofs/flag_wire_codes.witness.lean
verification/proofs/inline_bit_is_binary.lean
verification/proofs/inline_bit_is_binary.witness.lean
verification/proofs/next_code.requires_witness.lean
verification/proofs/next_code.total_correctness.lean
verification/proofs/paired_true_bit.lean
verification/proofs/paired_true_bit.witness.lean
verification/qualify.py
verification/src/app/main.zeo
verification/src/decode/flag.zeo
verification/src/encode/flag.zeo
verification/src/encode/flag_law.zeo
verification/src/laws/roundtrip/check.zeo
verification/src/laws/wire/check.zeo
verification/src/wire_spec/codes.zeo
""".split())


def check_fixture_paths(inputs):
    actual = {f"{fixture}/{name}" for fixture, files in inputs.items() for name in files}
    require(actual == CORPUS_PATHS, f"Unexpected corpus path differences: {sorted(actual ^ CORPUS_PATHS)}")


def abnormal_exit(name, code):
    # Program runs have their own exit contracts, including intentional traps.
    return code is None or (not name.endswith("-run") and code not in (0, 1))


def verify_corpus(compiler, root, record, out, env, evidence):
    sys.path.insert(0, str(ROOT / "benchmarks"))
    corpus = import_module("compiler_differential")
    fixtures = out / "fixtures"
    corpus.prepare_fixtures(fixtures)
    project_probe(fixtures / "probe", record["dependencies"]["packages"]["zeo-std"])
    inputs = {path.name: corpus.inventory(path) for path in sorted(fixtures.iterdir())}
    check_fixture_paths(inputs)
    lane = out / "corpus"
    env = dict(env, TMP=str(out), TEMP=str(out), TMPDIR=str(out))
    results, failures, kinds = corpus.run_corpus(
        compiler, lane, fixtures, inputs, root / "packages", 180, env=env,
        adapt_args=lambda args, output: development_args(args, output, root / "source"),
        extra_paths=[(lane, "<corpus>"), (out, "<witnesses>"), (root, "<snapshot>")],
    )
    witnesses = {"valid-check", "valid-emit", "invalid-check", "invalid-emit-c"}
    failed_names = {failure.split(":", 1)[0] for failure in failures}
    abnormal = {name for name, result in results.items() if abnormal_exit(name, result.exit)}
    blockers = sorted(abnormal | (witnesses & failed_names) | (witnesses - results.keys()))
    parity = [failure for failure in failures if failure.split(":", 1)[0] in results.keys() - set(blockers)]
    integrity = [failure for failure in failures if failure.split(":", 1)[0] not in results]
    evidence.record("corpus", {"compiler_sha256": digest(compiler), "fixture_inputs": inputs,
                               "observed": {name: result.exit for name, result in results.items()},
                               "required_bootstrap_witnesses": sorted(witnesses), "bootstrap_blockers": blockers,
                               "parity_failures": parity, "integrity_failures": integrity})
    require(not blockers and not integrity, f"Bootstrap corpus requirements failed. See {evidence.directory}")
    run_emitted_program(root, lane / "outputs/valid-emit", out, env, evidence)
    print(f"Shared corpus: {len(results)} observations, {len(parity)} parity failures")
    return corpus, results, kinds, inputs, parity


def command_metadata(receipt, locations, executable):
    data = json.loads(receipt.read_bytes())

    def relocate(value):
        prefix, option, argument = value.partition("=") if value.startswith("-D") else ("", "", value)
        for path, logical in locations:
            if argument == str(path) or argument.startswith(str(path) + os.sep):
                suffix = argument[len(str(path)):].replace(os.sep, "/")
                return prefix + option + logical + suffix
        return value

    return {"command": [executable, *map(relocate, data["command"][1:])],
            "cwd": relocate(data["cwd"]), "exit": data["exit"]}


def emission_metadata(path, root, manifest):
    return {"format": 1, "snapshot_manifest_sha256": manifest,
            "emit": command_metadata(path / "evidence/emit-c.json",
                                     [(path, "<output>"), (root, "<snapshot>")], "<predecessor>")}


def tool_identity(path):
    result = {"launcher": digest(path)}
    shim = path.with_suffix(".shim")
    if path.suffix.lower() == ".exe" and shim.is_file():
        match = re.search(r'(?m)^path\s*=\s*"([^"]+)"\s*$', shim.read_text(encoding="utf-8-sig"))
        require(match and Path(match[1]).is_absolute(), f"Unknown tool shim: {shim}")
        result.update(shim=digest(shim), target=digest(Path(match[1])))
    return result


def build_metadata(stage, root):
    configure = stage / "evidence/configure.json"
    command = json.loads(configure.read_bytes())["command"]
    tools = {"cmake": Path(command[0])}
    for name, option in (("cc", "-DCMAKE_C_COMPILER="), ("ninja", "-DCMAKE_MAKE_PROGRAM=")):
        tools[name] = Path(next(arg.removeprefix(option) for arg in command if arg.startswith(option)))
    locations = [(stage, "<output>"), (root, "<snapshot>"),
                 *((path, f"<{name}>") for name, path in tools.items())]
    return {"tools": {name: tool_identity(path) for name, path in tools.items()},
            "versions": {name: [digest(stage / "evidence" / f"{name}.{stream}")
                                for stream in ("stdout", "stderr")] for name in tools},
            "configure": command_metadata(configure, locations, "<cmake>"),
            "build": command_metadata(stage / "evidence/build.json", locations, "<cmake>")}


def build_environment(stage):
    env = json.loads((stage / "evidence/environment.json").read_bytes())
    for key in ("TMP", "TEMP", "TMPDIR"):
        require(env.pop(key) == str(stage), f"{stage.name} has no private {key} directory")
    return env


def save_metadata(path, metadata):
    path.write_bytes((json.dumps(metadata, sort_keys=True, indent=2) + "\n").encode())
    return digest(path)


def differences(reference, candidate):
    return {"missing": sorted(reference.keys() - candidate.keys()),
            "extra": sorted(candidate.keys() - reference.keys()),
            "changed": sorted(name for name in reference.keys() & candidate.keys()
                              if reference[name] != candidate[name])}


def compare_artifacts(reference, candidate):
    result = differences(reference, candidate)
    require(not any(result.values()), f"Fixed-point artifact mismatch: {result}")


def mismatch_controls(source, reference, out):
    control = out / "mismatch-control"
    shutil.copytree(source / "generated-c", control / "generated-c")
    shutil.copyfile(source / "emission.json", control / "emission.json")
    results = {}
    for name, delta in (("generated-c/zeo_program.h", b"\n/* mismatch */\n"), ("emission.json", b" ")):
        path = control / name
        original = path.read_bytes()
        path.write_bytes(original + delta)
        candidate = snapshot.inventory(control)
        try:
            compare_artifacts(reference, candidate)
        except SystemExit as error:
            require(differences(reference, candidate) == {"missing": [], "extra": [], "changed": [name]},
                    f"Mismatch control affected unexpected artifacts: {name}")
            results[name] = str(error)
        else:
            raise SystemExit(f"Fixed-point comparison accepted altered {name}")
        path.write_bytes(original)
    compare_artifacts(reference, snapshot.inventory(control))
    return results


def emission_inventory(path, root, manifest):
    # Only deterministic outputs belong here. Raw commands and producer IDs stay in evidence.
    emitted = path / "generated-c"
    generated = snapshot.emitted_files(emitted)
    result = {"generated-c": "directory", **{f"generated-c/{name}": checksum for name, checksum in generated.items()}}
    result["emission.json"] = save_metadata(path / "emission.json", emission_metadata(path, root, manifest))
    return result


def require_parity(failures, bootstrap_only):
    require(bootstrap_only or not failures, "Full corpus failed. See evidence/corpus-comparison.json")


def replay(args, index, out):
    host = io.host()
    entry = index["hosts"][host]
    archive = args.archive.resolve(strict=True)
    evidence = Evidence(out / "evidence")
    evidence.record("archive", {"host": host, "machine": platform.machine(), "os_release": platform.release(),
                                "index_sha256": digest(INDEX), "source_revision": index["source_revision"],
                                "path": str(archive), **entry})
    binary = Path("build/bin") / ("zeo-dev" + io.EXE)
    stages = [out / f"stage{number}" for number in range(3)]
    roots = [out / f"src{number}" for number in range(4)]
    builds = []
    for number, root in enumerate(roots):
        unpack_verified(archive, entry["archive_sha256"], root)
        record = snapshot.verified(root, entry["manifest_sha256"])
        require((record["host"], record["source_revision"]) == (host, index["source_revision"]),
                "Snapshot host or revision does not match the index")
        if number == 0:
            env = offline_tools(out, evidence)
        if number == 3:
            break
        stage = stages[number]
        tool = (sys.executable, "-E", "-B", root / "scripts/bootstrap-snapshot.py", "build", "--snapshot", root,
                "--manifest-sha256", entry["manifest_sha256"], "--jobs", str(args.jobs), "--out", stage)
        # The indexed v1 runner calls any predecessor passed to build "stage0".
        predecessor = ("--stage0", stages[number - 1] / binary) if number else ()
        programs = {"cmake": "cmake", "ninja": "ninja", "cc": env.get("CC", "cl.exe")}
        before = {name: tool_identity(Path(shutil.which(program, path=env["PATH"])))
                  for name, program in programs.items()}
        evidence.run(stage.name, *tool, *predecessor, cwd=out, env=env, timeout=1800)
        metadata = build_metadata(stage, root)
        require(before == metadata["tools"], f"Tool changed during {stage.name}")
        if number:
            builds.append(save_metadata(stage / "build-inputs.json", metadata))

    emitted = out / "stage2-emission"
    emitted.mkdir()
    emission = Evidence(emitted / "evidence")
    emission.record("producer", {"path": str(stages[2] / binary), "sha256": digest(stages[2] / binary)})
    generated = emitted / "generated-c"
    generated.mkdir()
    snapshot.emit(emission, stages[2] / binary, roots[3], generated, io.offline_environment(
        io.tool("cl.exe" if os.name == "nt" else env["CC"]), emitted))

    indexed_c = snapshot.emitted_files(roots[0] / "c")
    outputs = [*stages[1:], emitted]
    inventories = [emission_inventory(path, root, entry["manifest_sha256"])
                   for path, root in zip(outputs, roots[1:], strict=True)]
    binaries = {stage.name: digest(stage / binary) for stage in stages}
    same_environment = build_environment(stages[1]) == build_environment(stages[2])
    evidence.record("stages", {"binaries": binaries, "same_build_environment": same_environment,
                               "indexed_c": indexed_c,
                               "emissions": dict(zip((stage.name for stage in stages), inventories, strict=True)),
                               "build_metadata": dict(zip((stage.name for stage in stages[1:]), builds, strict=True))})
    for path in outputs:
        compare_artifacts(indexed_c, snapshot.emitted_files(path / "generated-c"))
    for candidate in inventories[1:]:
        compare_artifacts(inventories[0], candidate)
    require(builds[0] == builds[1], "Fixed-point native build metadata mismatch")
    require(same_environment, "Fixed-point SDK or subprocess environment mismatch")
    evidence.record("mismatch-controls", mismatch_controls(emitted, inventories[2], out))

    lanes = []
    for number in (1, 2):
        lane = stages[number] / "witnesses"
        lane.mkdir()
        lanes.append(verify_corpus(stages[number] / binary, roots[number], record, lane, env, Evidence(lane / "evidence")))
    corpus, left, kinds, inputs, failures = lanes[0]
    _, right, other_kinds, other_inputs, other_failures = lanes[1]
    comparison = corpus.compare(left, right, {**kinds, **other_kinds}, cross_implementation=True)
    evidence.record("corpus-comparison", {**comparison, "same_inputs": inputs == other_inputs,
                                          "stage1_parity_failures": failures, "stage2_parity_failures": other_failures})
    require(inputs == other_inputs and kinds == other_kinds and not comparison["mismatches"],
            "Fixed-point corpus observations differ between Stage 1 and Stage 2")
    require(failures == other_failures, "Fixed-point corpus oracle results differ between Stage 1 and Stage 2")
    for stage in stages:
        require(digest(stage / binary) == binaries[stage.name], f"{stage.name} executable changed during corpus replay")
    for root in roots:
        snapshot.verified(root, entry["manifest_sha256"])
    require_parity(failures, args.bootstrap_only)
    evidence.record("qualified", {"host": host, "source_revision": record["source_revision"],
                                  "bootstrap_only": args.bootstrap_only,
                                  "fixed_point": True, "full_corpus_passed": not failures})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="mode", required=True)
    preparation = commands.add_parser("prepare")
    preparation.add_argument("--bundles", type=Path, required=True)
    preparation.add_argument("--package-cache", type=Path)
    qualification = commands.add_parser("replay")
    qualification.add_argument("--bootstrap-only", action="store_true",
                               help="require convergence but report shared oracle failures separately")
    qualification.add_argument("--archive", type=Path, required=True)
    qualification.add_argument("--jobs", type=int, default=4)
    for command in (preparation, qualification):
        command.add_argument("--out", type=Path, required=True, help="new directory for outputs and evidence")
    args = parser.parse_args()
    index = read_index()
    out = args.out.resolve()
    out.mkdir(parents=True)
    (prepare if args.mode == "prepare" else replay)(args, index, out)


if __name__ == "__main__":
    main()

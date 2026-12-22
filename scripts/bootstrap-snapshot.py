"""Package, verify and build a versioned, offline Zeo C snapshot."""

import argparse
from hashlib import sha256
from importlib import import_module
import json
import os
from pathlib import Path
import re
import shutil
import tarfile
import tomllib

from compiler_prerequisite_workload import Evidence, digest, require

io = import_module("bootstrap-host-io")
HERE = Path(__file__).resolve().parent
MANIFEST = "snapshot.json"
SOURCE_PATHS = ("compiler", "src/codegen/runtime", "verification/lean/lean-toolchain",
                "verification/lean/Zeo.lean", "verification/lean/Zeo")
EMIT_FLAGS = (*io.FLAGS, "--target", "zeo-dev", "--locked")
OFFLINE_REGISTRY = "bootstrap"
MACHINE_PATH = re.compile(
    r"(?i)(?<![a-z0-9_])(?:[a-z]:[/\\]+|/(?:home|users|tmp|private/tmp|mnt/[a-z]|__w|workspace|workspaces)/)"
    r"[^/\\\s\"']+"
)
NATIVE_BINARY_EXTENSIONS = {".a", ".lib", ".o", ".obj", ".so", ".dylib", ".dll", ".exe", ".pdb"}
OCTAL_STRING = re.compile(r"(?:\\[0-3][0-7]{2}){2,}")
HOSTS = {
    "windows-x64": ("Windows", "_M_X64", "x64 MSVC, Windows SDK and native linker"),
    "windows-arm64": ("Windows", "_M_ARM64", "Arm64 MSVC, Windows SDK and native linker"),
    "linux-x64": ("Linux", "__x86_64__", "x64 GCC or Clang, GNU libc and system linker"),
    "linux-arm64": ("Linux", "__aarch64__", "Arm64 GCC or Clang, GNU libc and system linker"),
    "macos-arm64": ("Darwin", "__aarch64__", "Arm64 Apple Clang, macOS SDK and system linker"),
}


def inventory(root, prefix=""):
    result = {}
    for path in sorted(root.iterdir()):
        name = prefix + path.name
        require(re.fullmatch(r"[A-Za-z0-9_.-]+", path.name) and path.name == path.name.rstrip("."),
                f"Nonportable input name: {name}")
        require(not path.is_symlink() and not path.is_junction(), f"Unexpected link: {name}")
        if path.is_dir():
            result[name] = "directory"
            result.update(inventory(path, name + "/"))
        else:
            require(path.is_file(), f"Unexpected input type: {name}")
            result[name] = digest(path)
    return result


def match(actual, expected):
    for name, value in sorted(expected.items()):
        require(name in actual, f"Missing required input: {name}")
        require(actual[name] == value, f"Altered required input: {name}")
    for name in sorted(actual.keys() - expected.keys()):
        require(False, f"Unexpected input: {name}")


def normalized_text(root):
    return {name: value if value == "directory" else sha256(
        (root / name).read_bytes().replace(b"\r\n", b"\n")).hexdigest()
        for name, value in inventory(root).items()}


def audit_sources(root, entries):
    for name, value in sorted(entries.items()):
        if value == "directory":
            continue
        if name == io.UV_ARCHIVE:
            require(value == io.UV_SHA256, "Unexpected libuv source archive")
            continue
        require(Path(name).suffix.lower() not in NATIVE_BINARY_EXTENSIONS, f"Native binary in snapshot: {name}")
        data = (root / name).read_bytes()
        require(not data.startswith((b"!<arch>\n", b"!<thin>\n")) and b"\x00" not in data,
                f"Binary input in snapshot: {name}")
        try:
            source = data.decode("utf-8")
        except UnicodeDecodeError:
            raise SystemExit(f"Non-text input in snapshot: {name}") from None
        require(not MACHINE_PATH.search(source) and not any(
            MACHINE_PATH.search("".join(chr(int(code, 8)) for code in literal.group().split("\\")[1:]))
            for literal in OCTAL_STRING.finditer(source)
        ), f"Machine-specific path in snapshot: {name}")


def verified(root, checksum):
    require(not root.is_symlink() and not root.is_junction(), "Unexpected snapshot root link")
    actual = inventory(root)
    require(MANIFEST in actual, f"Missing required input: {MANIFEST}")
    require(actual.pop(MANIFEST) == checksum.lower(), f"Altered required input: {MANIFEST}")
    record = json.loads((root / MANIFEST).read_bytes())
    require(record["format"] == 1, "Unsupported snapshot manifest version")
    match(actual, record["payload"])
    audit_sources(root, {**actual, MANIFEST: checksum.lower()})
    return record


def identity(schema, value):
    encoded = json.dumps({"schema": schema, "value": value}, separators=(",", ":")).encode()
    return sha256(encoded).hexdigest()


def content_hash(payload):
    return "sha256:" + identity("zeo-package-integrity-v1", dict(sorted(payload.items())))


def published_package(original, expected):
    manifest = original / "package.toml"
    data = tomllib.loads(manifest.read_text(encoding="utf-8"))
    require(data["package"]["source-root"] == "src", f"Unexpected source root: {expected['name']}")
    payload = {"package.toml": digest(manifest)}
    for tree in ("src", "wit"):
        directory = original / tree
        require(not directory.is_symlink() and not directory.is_junction(), f"Unexpected package source link: {tree}")
        if tree == "src" or directory.exists():
            payload[tree] = "directory"
            payload.update(inventory(directory, tree + "/"))
    require(content_hash(payload) == expected["content-hash"], f"Locked package integrity mismatch: {expected['name']}")
    return data, payload


def project_std(manifest, data, payload):
    assets = data["native-assets"]
    require(set(assets) == set(HOSTS), "Unexpected published Std asset hosts")
    declared = {f"src/native/assets/{host}/libuv{'.lib' if host.startswith('windows-') else '.a'}" for host in HOSTS}
    for host, entry in assets.items():
        require(list(entry) == ["link-inputs"] and len(entry["link-inputs"]) == 1
                and entry["link-inputs"][0] in declared and Path(entry["link-inputs"][0]).parent.name == host,
                f"Unexpected published Std link inputs: {host}")
    removed = {name: value for name, value in payload.items()
               if name == "src/native/assets" or name.startswith("src/native/assets/")
               or name == "src/native/assets.sha256"}
    require({name for name, value in removed.items() if value != "directory"} == declared | {"src/native/assets.sha256"},
            "Unexpected files in published Std assets")
    projected = re.sub(rb"(?ms)^\[native-assets\.[^\r\n]+\]\r?\n.*?(?=^\[|\Z)", b"", manifest)
    require(tomllib.loads(projected.decode()) == {key: value for key, value in data.items() if key != "native-assets"},
            "Std projection changed other package metadata")
    return projected, removed


def copy_payload(original, target, payload):
    for name, value in sorted(payload.items()):
        destination = target / name
        if value == "directory":
            destination.mkdir(parents=True, exist_ok=True)
        else:
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(original / name, destination)


def replace_once(payload, old, new):
    require(payload.count(old) == 1, f"Expected one occurrence of {old.decode()}")
    return payload.replace(old, new)


def package_inputs(compiler, cache, target):
    lock_path = compiler / "package.lock"
    lock_bytes = lock_path.read_bytes()
    lock = tomllib.loads(lock_bytes.decode())
    packages = {entry["name"]: entry for entry in lock["packages"] if entry["source"] == "registry:zeo"}
    require({name: p["version"] for name, p in packages.items()} == io.PACKAGES,
            "Unexpected registry closure in compiler lock")
    require(len(lock["packages"]) == len(packages) + 1 and any(
        p["id"] == lock["root"] and p["source"] == "path" and p["path"] == "." for p in lock["packages"]
    ), "Unexpected editable package closure in compiler lock")
    # Authenticate both complete published payloads before constructing the projection.
    verified = {}
    for name, package in sorted(packages.items()):
        original = cache / "zeo" / name / package["version"]
        verified[name] = (original, *published_package(original, package))

    records = {}
    upstream = target / "upstream"
    upstream.mkdir()
    for path in (compiler / "package.toml", lock_path):
        shutil.copyfile(path, upstream / path.name)
    for name, (original, data, payload) in verified.items():
        package = packages[name]
        registry = OFFLINE_REGISTRY if name == "zeo-std" else "zeo"
        relative = Path("packages") / registry / name / package["version"]
        destination = target / relative
        record = {"version": package["version"], "registry": registry, "path": relative.as_posix(),
                  "published_content_hash": package["content-hash"], "published_manifest_sha256": payload["package.toml"],
                  "published_id": package["id"]}
        if name == "zeo-std":
            manifest, removed = project_std((original / "package.toml").read_bytes(), data, payload)
            payload = {key: value for key, value in payload.items() if key not in removed and key != "package.toml"}
            copy_payload(original, destination, payload)
            (destination / "package.toml").write_bytes(manifest)
            payload["package.toml"] = digest(destination / "package.toml")
            record["projection"] = {"removed_manifest_tables": sorted(f"native-assets.{host}" for host in HOSTS),
                                    "excluded_payload": removed}
        else:
            copy_payload(original, destination, payload)
        match(inventory(destination), payload)
        record["content_hash"] = content_hash(payload)
        record["notices"] = [path for path in sorted(payload) if "LICENSE" in Path(path).name]
        records[name] = record

    std = records["zeo-std"]
    std_source = {"kind": "registry", "registry": OFFLINE_REGISTRY, "version": std["version"]}
    std_id = identity("zeo-package-logical-v1", {"name": "zeo-std", "source": std_source})
    std["id"] = f"zeo-std@{std['version']}:{std_id}"
    require(lock_bytes.count(std["published_id"].encode()) == 2, "Unexpected Std lock references")
    derived = lock_bytes.replace(std["published_id"].encode(), std["id"].encode())
    derived = replace_once(derived, f'source = "registry:zeo"\ncontent-hash = "{std["published_content_hash"]}"'.encode(),
                           f'source = "registry:{OFFLINE_REGISTRY}"\ncontent-hash = "{std["content_hash"]}"'.encode())
    lock_path.write_bytes(derived)
    compiler_manifest = compiler / "package.toml"
    compiler_manifest.write_bytes(replace_once(compiler_manifest.read_bytes(), b'std = { registry = "zeo",',
                                               f'std = {{ registry = "{OFFLINE_REGISTRY}",'.encode()))
    return records


def stage_source(bundle, expected, qualification):
    manifest = bundle / "inputs.json"
    require(digest(manifest) == expected.lower(), "Altered host I/O manifest")
    data = json.loads(manifest.read_bytes())
    require(data["format"] == 2 and data["host"] in HOSTS, "Unsupported host I/O bundle")
    require(expected.lower() == qualification["hosts"][data["host"]]["host_io_manifest_sha256"]
            and data["revision"] == qualification["emitted_source_revision"], "Unqualified host I/O manifest")
    require(data["flags"] == list(io.FLAGS), "Unexpected host I/O emission flags")
    require(data["generator"]["uplift"] == io.UPLIFT, "Unexpected host I/O generator revision")
    require(data["stdlib"]["revision"] == io.STDLIB and data["stdlib"]["packages"] == io.PACKAGES,
            "Unexpected host I/O package versions")
    require(data["libuv"]["sha256"] == io.UV_SHA256, "Unexpected host I/O libuv digest")
    match(io.inventory(bundle / "source"), data["source"])
    io.verify_uv(bundle / io.UV_ARCHIVE)
    return data


def libuv_notices(archive_path):
    with tarfile.open(archive_path) as tar:
        return {name: sha256(tar.extractfile(f"libuv-{io.UV_COMMIT}/{name}").read()).hexdigest()
                for name in ("LICENSE", "LICENSE-extra", "LICENSE-docs")}


def emitted_files(directory):
    files = inventory(directory)
    units = sorted(name for name in files if re.fullmatch(r"zeo_unit_[0-9]+\.c", name))
    require(units and set(files) == {*units, "zeo_entry.c", "zeo_program.h"}, "Unexpected emitted C file set")
    for name in files:
        data = (directory / name).read_bytes()
        require(not re.search(rb'^\s*#\s*(?:line\s+)?\d+\s+"(?:/|\\|[A-Za-z]:)', data, re.M),
                f"Absolute source location in {name}")
    return files


def octal(text):
    return b"".join(f"\\{byte:03o}".encode() for byte in text.encode())


def project_emission(original, target, std):
    published = emitted_files(original)
    old, new = (octal(std[key] + "/") for key in ("published_id", "id"))
    diagnostic = re.compile(rb'(?m)^([ \t]*zdev_(?:bound|number_check|require)\([^\r\n]*, ")'
                            + re.escape(old) + rb'((?:\\[0-3][0-7]{2})+", [0-9]+\);\r?$)')
    replacements = {}
    target.mkdir()
    for name in sorted(published):
        raw = (original / name).read_bytes()
        updated, count = diagnostic.subn(lambda match: match[1] + new + match[2], raw)
        require(old not in updated and std["published_id"].encode() not in updated,
                f"Unexpected published Std identity reference: {name}")
        if count:
            replacements[name] = count
        (target / name).write_bytes(updated)
    return {"published_files": published, "std_diagnostic_locations_updated": replacements}


def native_shims(stage, root, name, package, entries):
    prefix = f"{name}/src/native/"
    for path, value in sorted(entries.items()):
        if not path.startswith(prefix):
            continue
        relative = Path("src/native") / path.removeprefix(prefix)
        require(digest(root / package / relative) == value, f"Host I/O shim differs from locked package: {path}")
        destination = root / "native" / name / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(stage / path, destination)


def native_sources(stage, root, packages, host, entries):
    inputs = []
    for name, package in [("compiler", "source/compiler"),
                          *((name, data["path"]) for name, data in packages.items())]:
        package = Path(package)
        manifest = root / package / "package.toml"
        published_manifest = digest(root / "upstream/package.toml") if name == "compiler" else packages[name]["published_manifest_sha256"]
        match({"package.toml": published_manifest}, {"package.toml": entries[f"{name}/package.toml"]})
        if name != "compiler":
            native_shims(stage, root, name, package, entries)
            package = Path("native") / name
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        tables = [data.get("c", {}).get(key, {}) for key in (host.split("-")[0], host)]
        require(all(set(table) <= {"sources"} for table in tables), f"Unsupported native options: {name}")
        sources = data.get("common-sources", []) + data.get("native-sources", [])
        inputs.extend((package / source).as_posix()
                      for source in sources + [source for table in tables for source in table.get("sources", [])])
    require(all((root / path).is_file() for path in inputs), "Missing native translation unit")
    return inputs


def archive(root, path):
    with tarfile.open(path, "x:", format=tarfile.USTAR_FORMAT) as tar:
        for name, value in sorted(inventory(root).items()):
            member = tarfile.TarInfo(name)
            if value == "directory":
                member.type = tarfile.DIRTYPE
                member.mode = 0o755
                tar.addfile(member)
            else:
                member.mode = 0o644
                member.size = (root / name).stat().st_size
                with (root / name).open("rb") as stream:
                    tar.addfile(member, stream)


def pack(args, out):
    bundle = args.bundle.resolve(strict=True)
    repo = HERE.parent
    qualification = json.loads((repo / "docs/bootstrap-snapshot-v1.json").read_bytes())
    data = stage_source(bundle, args.bundle_sha256, qualification)
    host = data["host"]
    source = bundle / "source"
    evidence = Evidence(out / "evidence")
    revision = evidence.run("revision", "git", "rev-parse", f"{args.revision}^{{commit}}", cwd=repo).stdout.decode().strip()
    require(re.fullmatch(r"[0-9a-f]{40}", data["revision"]), "Invalid host I/O source revision")
    evidence.run("compare-source-revisions", "git", "diff", "--exit-code", data["revision"], revision,
                 "--", *SOURCE_PATHS, cwd=repo)
    root = out / "snapshot"
    root.mkdir()
    source_tar = out / "source.tar"
    evidence.run("archive-source", "git", "-c", "core.autocrlf=false", "archive", f"--output={source_tar}",
                 revision, *SOURCE_PATHS, cwd=repo)
    with tarfile.open(source_tar) as tar:
        tar.extractall(root / "source", filter="data")
    compiler = root / "source/compiler"
    require(digest(compiler / "package.lock") == digest(source / "compiler/package.lock"), "Unexpected compiler lock")
    runtime = root / "source/src/codegen/runtime"
    # The host I/O archives reflect their respective Git checkout EOL settings.
    match(normalized_text(runtime), normalized_text(source / "runtime"))
    packages = package_inputs(compiler, args.package_cache, root)
    native = native_sources(source, root, packages, host, data["source"])
    projection = project_emission(source / "compiler-c", root / "c", packages["zeo-std"])
    c_files = emitted_files(root / "c")
    if args.regenerate_with:
        generator = args.regenerate_with.resolve(strict=True)
        require(io.host() == host and digest(generator) == data["generator"]["sha256"],
                "Regeneration requires the declared native generator")
        generated = out / "regenerated-c"
        generated.mkdir()
        emit(evidence, generator, root, generated, {"SystemRoot": os.environ["SystemRoot"]} if os.name == "nt" else {})
        match(emitted_files(generated), c_files)
    shutil.copyfile(bundle / io.UV_ARCHIVE, root / io.UV_ARCHIVE)
    support = root / "scripts"
    support.mkdir()
    for name in (Path(__file__).name, *(Path(script).name for script in io.REPLAY_SCRIPTS)):
        (support / name).write_bytes((HERE / name).read_bytes().replace(b"\r\n", b"\n"))
    for name, destination in (("bootstrap-snapshot.cmake", "CMakeLists.txt"),
                              ("bootstrap-snapshot.md", "README.md")):
        (root / destination).write_bytes((HERE / name).read_bytes().replace(b"\r\n", b"\n"))
    units = sorted(path for path in c_files if path.endswith(".c"))
    system, arch, toolchain = HOSTS[host]
    (root / "snapshot-inputs.cmake").write_bytes((
        f'set(ZEO_HOST "{host}")\nset(ZEO_SYSTEM "{system}")\nset(ZEO_ARCH_TEST "defined({arch})")\n'
        f'set(ZEO_UNITS {" ".join(units)})\nset(ZEO_NATIVE_SOURCES {" ".join(native)})\n'
    ).encode())
    record = {
        "format": 1, "host": host, "source_revision": revision,
        "generator": {**data["generator"], **qualification["rust_seed"], "host_io_run": qualification["host_io_run"],
                      "rust_host": qualification["hosts"][host]["rust_host"],
                      "emitted_source_revision": data["revision"], "host_io_manifest_sha256": args.bundle_sha256.lower(),
                      "emit_flags": EMIT_FLAGS, "uplift_build_flags": (*EMIT_FLAGS, "--linker", "system")},
        "emission_projection": projection,
        "dependencies": {"stdlib_revision": io.STDLIB, "packages": packages,
                         "published_compiler_lock": "upstream/package.lock",
                         "published_compiler_lock_sha256": digest(root / "upstream/package.lock"),
                         "offline_compiler_lock": "source/compiler/package.lock",
                         "offline_compiler_lock_sha256": digest(compiler / "package.lock"),
                         "libuv": {**data["libuv"], "archive": io.UV_ARCHIVE,
                                   "target": "uv_a",
                                   "notice_digests": libuv_notices(root / io.UV_ARCHIVE)}},
        "build": {"standard": "C17", "type": "Release", "toolchain": toolchain,
                  "utilities": ["Python >= 3.12", "CMake >= 3.20", "Ninja"],
                  "strict_c_flags": ["/utf-8", "/fp:strict"] if system == "Windows" else
                                    ["-ffp-contract=off", "-frounding-math", "-fexcess-precision=standard"],
                  "path_mapping": "relative to compiler package or package cache root",
                  "c_units": units, "native_units": native,
                  "environment": "native toolchain and SDK allowlist, LC_ALL=C on Unix, private temporary directory"},
        "payload": inventory(root),
    }
    (root / MANIFEST).write_bytes((json.dumps(record, indent=2, sort_keys=True) + "\n").encode())
    audit_sources(root, {**record["payload"], MANIFEST: digest(root / MANIFEST)})
    archive_path = out / f"zeo-bootstrap-v1-{host}-{revision[:12]}.tar"
    archive(root, archive_path)
    for name, path in (("manifest", root / MANIFEST), ("archive", archive_path)):
        checksum = digest(path)
        (out / (name + ".sha256")).write_bytes((checksum + "\n").encode())
        print(f"{path.name} SHA-256 {checksum}")


def emit(evidence, compiler, root, generated, env):
    evidence.run("emit-c", compiler, "emit-c", io.COMPILER, generated, *EMIT_FLAGS,
                 "--package-cache", root / "packages", cwd=root / "source", env=env, timeout=900)


def build(args, out):
    root = args.snapshot.absolute()
    record = verified(root, args.manifest_sha256)
    require(record["host"] == io.host(), f"Expected snapshot host {io.host()}")
    evidence = Evidence(out / "evidence")
    cc = io.tool("cl.exe" if os.name == "nt" else os.environ.get("CC", "cc"))
    cmake, ninja = io.tool("cmake"), io.tool("ninja")
    env = io.offline_environment(cc, out)
    require(not shutil.which("lean" + io.EXE, path=env["PATH"]), "Fallback tool on offline PATH: lean")
    evidence.record("environment", env)
    evidence.record("inputs", {"manifest_sha256": args.manifest_sha256, "host": record["host"],
                               "source_revision": record["source_revision"]})
    for name, command, flags, codes in (
        ("cmake", cmake, ("--version",), (0,)), ("ninja", ninja, ("--version",), (0,)),
        ("cc", cc, ("/Bv",) if os.name == "nt" else ("-v",), (0, 2) if os.name == "nt" else (0,)),
    ):
        evidence.run(name, command, *flags, cwd=out, env=env, codes=codes)
    generated = root / "c"
    if args.stage0:
        stage0 = args.stage0.resolve(strict=True)
        evidence.record("stage0", {"path": str(stage0), "sha256": digest(stage0)})
        generated = out / "generated-c"
        generated.mkdir()
        emit(evidence, stage0, root, generated, env)
        files = emitted_files(generated)
        require(set(files) == {*record["build"]["c_units"], "zeo_program.h"}, "Stage 1 emitted a different unit set")
        evidence.record("generated", files)
    with tarfile.open(root / io.UV_ARCHIVE) as tar:
        tar.extractall(out, filter="data")
    uv = out / f"libuv-{io.UV_COMMIT}"
    obj = out / "build"
    evidence.run("configure", cmake, "-S", root, "-B", obj, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
                 f"-DCMAKE_MAKE_PROGRAM={ninja}", f"-DCMAKE_C_COMPILER={cc}", f"-DZEO_UV_SOURCE={uv}",
                 f"-DZEO_GENERATED_DIR={generated}", cwd=out, env=env)
    evidence.run("build", cmake, "--build", obj, "--parallel", str(args.jobs), "--verbose", cwd=out, env=env, timeout=1200)
    binary = obj / "bin" / ("zeo-dev" + io.EXE)
    require(b"Zeo compiler development driver" in evidence.run("help", binary, "--help", cwd=out, env=env).stdout,
            "Unexpected compiler help")
    evidence.run("check", binary, "check", io.COMPILER, "--target", "zeo-dev", "--locked", "--package-cache",
                 root / "packages", cwd=root / "source", env=env, timeout=900)
    verified(root, args.manifest_sha256)
    evidence.record("result", {"compiler_sha256": digest(binary), "stage": 1 if args.stage0 else 0})
    print(binary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    prepare = modes.add_parser("pack")
    prepare.add_argument("--bundle", type=Path, required=True)
    prepare.add_argument("--bundle-sha256", required=True)
    prepare.add_argument("--package-cache", type=Path, required=True)
    prepare.add_argument("--revision", required=True)
    prepare.add_argument("--regenerate-with", type=Path)
    prepare.add_argument("--out", type=Path, required=True, help="new output directory")
    for mode in (modes.add_parser("verify"), modes.add_parser("build")):
        mode.add_argument("--snapshot", type=Path, required=True)
        mode.add_argument("--manifest-sha256", required=True)
    compile_snapshot = modes.choices["build"]
    compile_snapshot.add_argument("--stage0", type=Path, help="rebuild matching Zeo sources with this Stage 0")
    compile_snapshot.add_argument("--out", type=Path, required=True, help="new output directory outside the snapshot")
    compile_snapshot.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    if args.mode == "verify":
        verified(args.snapshot, args.manifest_sha256)
        print("Verified snapshot payload")
    else:
        out = args.out.resolve()
        if args.mode == "build":
            require(not out.is_relative_to(args.snapshot.resolve()), "Use an output directory outside the snapshot")
        out.mkdir(parents=True)
        (pack if args.mode == "pack" else build)(args, out)


if __name__ == "__main__":
    main()

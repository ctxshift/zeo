"""Stage and qualify the pinned compiler's native host I/O from C sources."""

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tomllib

from compiler_prerequisite_workload import Evidence, digest, require, verify_workload


ROOT = Path(__file__).resolve().parents[1]
COMPILER = Path("compiler/package.toml")
PROBE = Path("tests/fixtures/compiler-prerequisites/package.toml")
UPLIFT = "38776644f4bb221bb0ba8f7ef56f35c95368c68f"
STDLIB = "59df92b73078f87db49562b3c1d2c3d0cb1ee43c"
UV_COMMIT = "1cfa32ff59c076ffb6ed735bbc8c18361558661f"
UV_SHA256 = "3abc9a0542cccce3dc820aa7b85e44ab20c102625ebb0b78c72dfb4e30335530"
UV_ARCHIVE = "libuv-v1.52.1.tar.gz"
PACKAGES = {"zeo-core": "0.2.7", "zeo-std": "0.2.11"}
FLAGS = ("--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict")
EXE = ".exe" if os.name == "nt" else ""
REPLAY_SCRIPTS = ("scripts/bootstrap-host-io.py", "scripts/compiler_prerequisite_workload.py")


def host():
    system = {"Darwin": "macos", "Linux": "linux", "Windows": "windows"}.get(platform.system())
    arch = {"amd64": "x64", "x86_64": "x64", "arm64": "arm64", "aarch64": "arm64"}.get(
        platform.machine().lower()
    )
    require(system and arch and (system, arch) != ("macos", "x64"), "Unsupported bootstrap host")
    return f"{system}-{arch}"


def json_file(path, data):
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def verify_uv(path):
    require(path.is_file(), f"Missing required input: {UV_ARCHIVE}")
    require(digest(path) == UV_SHA256, f"Altered required input: {UV_ARCHIVE}")


def inventory(directory):
    files = {}
    for path in sorted(directory.rglob("*")):
        rel = path.relative_to(directory)
        require(not path.is_symlink() and not path.is_junction(), f"Unexpected link: {path}")
        require(not any(part.startswith(".") for part in rel.parts), f"Unexpected hidden input: {rel}")
        if path.is_file():
            files[rel.as_posix()] = digest(path)
    return files


def validate(bundle, expected):
    manifest = bundle / "inputs.json"
    require(manifest.is_file(), "Missing required input: inputs.json")
    require(digest(manifest) == expected.lower(), "Altered required input: inputs.json")
    data = json.loads(manifest.read_text(encoding="utf-8"))
    require(data["format"] == 2 and data["host"] == host(), "Incompatible bootstrap manifest or host")
    require(all(name in data["source"] for name in REPLAY_SCRIPTS), "Missing replay scripts in manifest")
    verify_uv(bundle / UV_ARCHIVE)
    actual = inventory(bundle / "source")
    for path, sha in data["source"].items():
        require(path in actual, f"Missing required input: source/{path}")
        require(actual[path] == sha, f"Altered required input: source/{path}")
    require(actual.keys() == data["source"].keys(), "Unexpected files in the bootstrap source tree")
    return data


def native_sources(out, scope, manifest):
    package = manifest.parent
    data = tomllib.loads(manifest.read_text(encoding="utf-8"))
    native = out / scope / "src/native"
    shutil.copytree(package / "src/native", native, ignore=shutil.ignore_patterns(
        "assets", "assets.sha256", "build-libuv.py", "wasi", "uv", "uv.h",
    ))
    shutil.copy2(manifest, out / scope / "package.toml")
    tables = [data.get("c", {}).get(key, {}) for key in (host().split("-")[0], host())]
    return [f"{scope}/{name}" for name in data.get("common-sources", [])
            + data.get("native-sources", []) + [name for table in tables for name in table.get("sources", [])]]


def emit_build_recipe(source, compiler, shared):
    compiler_units = sorted(p.relative_to(source).as_posix() for p in (source / "compiler-c").glob("*.c"))
    probe_units = sorted(p.relative_to(source).as_posix() for p in (source / "probe-c").glob("*.c"))
    require("compiler-c/zeo_entry.c" in compiler_units and probe_units, "Missing generated C units")
    require(all((source / name).is_file() for name in compiler + shared), "Missing native translation unit")
    check = ("defined(_M_ARM64) || defined(__aarch64__)" if host().endswith("-arm64")
             else "defined(_M_X64) || defined(__x86_64__)")
    (source / "CMakeLists.txt").write_text(f"""cmake_minimum_required(VERSION 3.20)
project(zeo_bootstrap_host_io LANGUAGES C)
set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY "${{CMAKE_BINARY_DIR}}/bin")
set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)
include(CheckCSourceCompiles)
check_c_source_compiles("#if !({check})\n#error wrong bootstrap target\n#endif\nint main(void) {{ return 0; }}" ZEO_NATIVE_ARCH)
if(NOT ZEO_NATIVE_ARCH)
  message(FATAL_ERROR "Expected native {host()} C compiler")
endif()
set(BUILD_TESTING OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_SHARED OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_BENCH OFF CACHE BOOL "" FORCE)
add_subdirectory("${{ZEO_UV_SOURCE}}" libuv)
add_library(zeo_host OBJECT {" ".join(shared)})
target_link_libraries(zeo_host PUBLIC uv_a)
add_executable(zeo-dev {" ".join(compiler_units + compiler)})
target_include_directories(zeo-dev PRIVATE compiler/src/native runtime)
target_link_libraries(zeo-dev PRIVATE zeo_host)
add_executable(host-io-probe {" ".join(probe_units)})
target_link_libraries(host-io-probe PRIVATE zeo_host)
foreach(target zeo_host zeo-dev host-io-probe)
  if(MSVC)
    target_compile_options(${{target}} PRIVATE /utf-8 /fp:strict)
  elseif(CMAKE_C_COMPILER_ID MATCHES "^(GNU|Clang|AppleClang)$")
    target_compile_options(${{target}} PRIVATE -ffp-contract=off -frounding-math -fexcess-precision=standard)
  endif()
endforeach()
""", encoding="utf-8")


def archive_source(out, evidence, label, revision, *paths):
    tar = out / f"{label}.tar"
    evidence.run(f"archive-{label}", "git", "archive", f"--output={tar}", revision, *paths, cwd=ROOT)
    checkout = out / label
    with tarfile.open(tar) as archive:
        archive.extractall(checkout, filter="data")
    return checkout


def stage(args, out, evidence):
    verify_uv(args.uv_source)
    seed = args.seed.resolve(strict=True)
    evidence.run("seed", seed, "--build-info", cwd=ROOT)
    revision = evidence.run("revision", "git", "rev-parse", "HEAD", cwd=ROOT).stdout.decode().strip()
    checkout = archive_source(out, evidence, "candidate", revision, "compiler", "src/codegen/runtime", PROBE.parent)
    cache = args.package_cache.resolve() if args.package_cache else out / "package-cache"
    if args.package_cache is None:
        lock = checkout / COMPILER.with_name("package.lock")
        locked = digest(lock)
        evidence.run("hydrate", seed, "fetch", COMPILER, "--package-cache", cache, cwd=checkout)
        require(digest(lock) == locked, "Hydration changed compiler/package.lock")
    uplift = archive_source(out, evidence, "uplift", UPLIFT, "compiler")
    emitter = uplift / f"zeo-dev{EXE}"
    evidence.run("build-emitter", seed, "build", COMPILER, "--target", "zeo-dev", "--locked", *FLAGS,
                 "--package-cache", cache, "--linker", "system", "-o", emitter, cwd=uplift, timeout=900)
    bundle = out / "bundle"
    source = bundle / "source"
    emitted = source / "compiler-c"
    emitted.mkdir(parents=True)
    evidence.run("emit-compiler", emitter, "emit-c", COMPILER, emitted, *FLAGS, "--target", "zeo-dev", "--locked",
                 "--package-cache", cache, cwd=checkout, timeout=900)
    raw_probe = out / "probe-c"
    evidence.run("emit-probe", seed, "emit-c", PROBE, "-o", raw_probe, "--target", "probe",
                 *FLAGS, "--locked", "--package-cache", cache, cwd=checkout)
    probe = source / "probe-c"
    probe.mkdir()
    for unit in raw_probe.glob("*.c"):
        # The seed emits absolute #line locations. Keep the probe C portable.
        lines = unit.read_bytes().splitlines(keepends=True)
        (probe / unit.name).write_bytes(b"".join(line for line in lines if not line.startswith(b"#line ")))
    shutil.copy2(args.uv_source, bundle / UV_ARCHIVE)
    compiler = native_sources(source, "compiler", checkout / COMPILER)
    shutil.copy2(checkout / COMPILER.with_name("package.lock"), source / "compiler/package.lock")
    shutil.copy2(checkout / PROBE.with_name("package.lock"), source / "probe.lock")
    shutil.copytree(checkout / "src/codegen/runtime", source / "runtime")
    shared = []
    for name, version in PACKAGES.items():
        shared += native_sources(source, name, cache / "zeo" / name / version / "package.toml")
    std = tomllib.loads((source / "zeo-std/package.toml").read_text(encoding="utf-8"))
    packaged = std["native-assets"][host()]["link-inputs"]
    require(len(packaged) == 1 and Path(packaged[0]).stem == "libuv", "Std libuv asset changed")
    emit_build_recipe(source, compiler, shared)
    (source / "scripts").mkdir()
    for script in REPLAY_SCRIPTS:
        shutil.copy2(ROOT / script, source / script)
    manifest = bundle / "inputs.json"
    json_file(manifest, {
        "format": 2, "host": host(), "revision": revision, "flags": FLAGS,
        "generator": {"uplift": UPLIFT, "sha256": digest(emitter), "seed_sha256": digest(seed)},
        "stdlib": {"revision": STDLIB, "packages": PACKAGES, "replaced_asset": packaged[0]},
        "libuv": {"version": "v1.52.1", "commit": UV_COMMIT, "sha256": UV_SHA256,
                  "licenses": ["LICENSE", "LICENSE-extra", "LICENSE-docs"]},
        "source": inventory(source),
    })
    checksum = digest(manifest)
    (out / "manifest.sha256").write_text(checksum + "\n", encoding="ascii")
    print(f"Staged {host()} bundle with manifest SHA-256 {checksum}")


def tool(name):
    path = shutil.which(name)
    require(path, f"Required tool unavailable: {name}")
    return Path(path).absolute()


def offline_environment(cc, out):
    dirs = [str(cc.parent)]
    keys = ("SystemRoot", "WINDIR", "INCLUDE", "LIB", "LIBPATH", "WindowsSdkDir",
            "WindowsSDKVersion", "VCToolsVersion", "VSCMD_ARG_TGT_ARCH",
            "SDKROOT", "DEVELOPER_DIR", "MACOSX_DEPLOYMENT_TARGET")
    env = {key: os.environ[key] for key in keys if key in os.environ}
    if os.name == "nt":
        dirs.extend(str(tool(name).parent) for name in ("rc.exe", "mt.exe"))
        dirs.append(str(Path(os.environ["SystemRoot"]) / "System32"))
    else:
        dirs.extend(("/usr/bin", "/bin"))
        env["LC_ALL"] = "C"
    env["PATH"] = os.pathsep.join(dict.fromkeys(dirs))
    env.update(TMP=str(out), TEMP=str(out), TMPDIR=str(out))
    for name in ("zeo", "zeo-dev", "cargo", "rustc"):
        require(not shutil.which(name + EXE, path=env["PATH"]), f"Fallback tool on offline PATH: {name}")
    return env


def test_input_rejections(bundle, expected, out):
    copy = out / "negative"
    shutil.copytree(bundle, copy)
    results = {}
    for rel in (UV_ARCHIVE, "source/compiler-c/zeo_program.h", "source/CMakeLists.txt",
                *(f"source/{name}" for name in REPLAY_SCRIPTS)):
        path = copy / rel
        content = path.read_bytes()
        for action in ("Missing", "Altered"):
            if action == "Missing":
                path.unlink()
            else:
                path.write_bytes(content + b"\n")
            try:
                validate(copy, expected)
            except SystemExit as error:
                require(str(error) == f"{action} required input: {rel}", f"Wrong rejection: {error}")
                results[f"{action.lower()} {rel}"] = str(error)
            else:
                raise SystemExit(f"Accepted {action.lower()} input: {rel}")
        path.write_bytes(content)
    return results


def build(args, out, evidence):
    bundle = args.bundle.resolve(strict=True)
    manifest = validate(bundle, args.manifest_sha256)
    evidence.record("inputs", manifest)
    rejections = test_input_rejections(bundle, args.manifest_sha256, out)
    evidence.record("rejections", rejections)
    uv = out / f"libuv-{UV_COMMIT}"
    with tarfile.open(bundle / UV_ARCHIVE) as archive:
        archive.extractall(out, filter="data")
    cc = tool("cl.exe" if os.name == "nt" else os.environ.get("CC", "cc"))
    cmake, ninja = tool("cmake"), tool("ninja")
    env = offline_environment(cc, out)
    evidence.record("environment", env)
    evidence.record("host", {"platform": platform.platform(), "python": platform.python_version()})
    evidence.record("tools", {str(path): digest(path) for path in (cc, cmake, ninja)})
    evidence.run("cmake", cmake, "--version", cwd=out, env=env)
    evidence.run("ninja", ninja, "--version", cwd=out, env=env)
    if os.name == "nt":
        evidence.run("compiler", cc, "/Bv", cwd=out, env=env, codes=(0, 2))
        for name in ("link", "lib"):
            evidence.run(name, cc.with_name(name + ".exe"), "/?", cwd=out, env=env, codes=(0, 1100))
    else:
        evidence.run("compiler", cc, "-v", cwd=out, env=env)
        if platform.system() == "Darwin":
            evidence.run("sdk", "xcodebuild", "-version", cwd=out, env=env)
            evidence.run("sdk-version", "xcrun", "--show-sdk-version", cwd=out, env=env)
            evidence.run("sdk-path", "xcrun", "--show-sdk-path", cwd=out, env=env)
        else:
            evidence.run("libc", "getconf", "GNU_LIBC_VERSION", cwd=out, env=env)
            evidence.run("linker", "ld", "--version", cwd=out, env=env)
            evidence.run("archiver", "ar", "--version", cwd=out, env=env)
    evidence.record("licenses", {name: digest(uv / name) for name in manifest["libuv"]["licenses"]})
    obj = out / "build"
    evidence.run("configure", cmake, "-S", bundle / "source", "-B", obj, "-G", "Ninja",
                 "-DCMAKE_BUILD_TYPE=Release", f"-DCMAKE_MAKE_PROGRAM={ninja}", f"-DCMAKE_C_COMPILER={cc}",
                 f"-DZEO_UV_SOURCE={uv}", cwd=out, env=env)
    for name in ("CMakeCache.txt", "CMakeFiles/CMakeConfigureLog.yaml"):
        if (obj / name).is_file():
            shutil.copy2(obj / name, evidence.directory)
    evidence.run("build", cmake, "--build", obj, "--parallel", str(args.jobs), "--verbose",
                 cwd=out, env=env, timeout=1200)
    compiler, probe = [obj / "bin" / (name + EXE) for name in ("zeo-dev", "host-io-probe")]
    archive = obj / "libuv" / ("libuv.lib" if os.name == "nt" else "libuv.a")
    require(archive.is_file(), "Missing freshly built libuv archive")
    work = out / "smoke"
    work.mkdir()
    (work / "test.zeo").write_text("fn main() -> i32 { return 0; }\n", encoding="utf-8")
    result = evidence.run("stage0-help", compiler, "--help", cwd=work, env=env)
    require(b"Zeo compiler development driver" in result.stdout, "Unexpected Stage 0 help")
    evidence.run("stage0-check", compiler, "check", "test.zeo", cwd=work, env=env)
    (work / "c").mkdir()
    evidence.run("stage0-emit", compiler, "emit-c", "test.zeo", "c", cwd=work, env=env)
    require((work / "c/zeo_entry.c").is_file(), "Stage 0 did not emit C")
    count = verify_workload(evidence, probe, out, env=env)
    validate(bundle, args.manifest_sha256)
    evidence.record("qualified", {"host": host(), "manifest_sha256": args.manifest_sha256,
                                  "artifacts": {p.name: digest(p) for p in (archive, compiler, probe)},
                                  "workloads": count, "input_rejections": len(rejections),
                                  "stage0": ["help", "check", "emit-c"]})
    print(f"PASS {host()}: Stage 0, {count} native I/O cases, {len(rejections)} input integrity rejections")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(required=True)
    prepare = modes.add_parser("stage")
    prepare.add_argument("--seed", required=True, type=Path)
    prepare.add_argument("--uv-source", required=True, type=Path)
    prepare.add_argument("--package-cache", type=Path)
    prepare.set_defaults(action=stage)
    qualify = modes.add_parser("build")
    qualify.add_argument("--bundle", required=True, type=Path)
    qualify.add_argument("--manifest-sha256", required=True)
    qualify.add_argument("--jobs", type=int, default=8)
    qualify.set_defaults(action=build)
    for mode in (prepare, qualify):
        mode.add_argument("--out", required=True, type=Path, help="new output directory")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    args.action(args, out, Evidence(out / "evidence"))


if __name__ == "__main__":
    main()

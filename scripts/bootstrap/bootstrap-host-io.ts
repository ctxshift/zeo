import { cpSync, readdirSync, realpathSync, unlinkSync } from "node:fs";
import { arch, platform, release } from "node:os";
import { basename, delimiter, dirname, join, resolve } from "node:path";
import { extractTar } from "./archive.ts";
import {
    assertNewDirectory, bytes, command, copy, digest, direct, entry, Evidence, EXE, isFile, jobs, json,
    mkdir, parents, require, ROOT, same, saveSorted, toml, walk, which, WINDOWS, write,
    type Env, type Inventory, type PackageManifest,
} from "./common.ts";
import { verifyWorkload } from "./workload.ts";

export const COMPILER = "compiler/package.toml";
const PROBE = "tests/fixtures/compiler-prerequisites/package.toml";
export const UPLIFT = "38776644f4bb221bb0ba8f7ef56f35c95368c68f";
export const STDLIB = "59df92b73078f87db49562b3c1d2c3d0cb1ee43c";
export const UV_COMMIT = "1cfa32ff59c076ffb6ed735bbc8c18361558661f";
export const UV_SHA256 = "3abc9a0542cccce3dc820aa7b85e44ab20c102625ebb0b78c72dfb4e30335530";
export const UV_ARCHIVE = "libuv-v1.52.1.tar.gz";
export const PACKAGES = { "zeo-core": "0.2.7", "zeo-std": "0.2.11" };
export const FLAGS = ["--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict"];
export const FROZEN_REPLAY = ["scripts/bootstrap-host-io.py", "scripts/compiler_prerequisite_workload.py"];
const REPLAY = ["bootstrap-host-io.ts", "archive.ts", "common.ts", "workload.ts"]
    .map(name => "scripts/bootstrap/" + name);

export interface HostInputs {
    format: number;
    host: string;
    revision: string;
    flags: string[];
    generator: { uplift: string; sha256: string; seed_sha256: string };
    stdlib: { revision: string; packages: typeof PACKAGES; replaced_asset: string };
    libuv: { version: string; commit: string; sha256: string; licenses: string[] };
    source: Inventory;
}

export function host() {
    const systems: Record<string, string> = { darwin: "macos", linux: "linux", win32: "windows" };
    const system = systems[platform()];
    const machine = arch();
    require(system && (machine === "x64" || machine === "arm64") && !(system === "macos" && machine === "x64"),
        "Unsupported bootstrap host");
    return `${system}-${machine}`;
}

export function verifyUv(path: string) {
    require(isFile(path), "Missing required input: " + UV_ARCHIVE);
    require(digest(path) === UV_SHA256, "Altered required input: " + UV_ARCHIVE);
}

export function inventory(directory: string) {
    const files: Inventory = Object.create(null);
    walk(directory, (name, dir) => {
        require(!name.split("/").some(part => part.startsWith(".")), "Unexpected hidden input: " + name);
        if (!dir) files[name] = digest(join(directory, name));
    });
    return files;
}

function replayScripts(data: HostInputs) {
    return Object.hasOwn(data.source, REPLAY[0]) ? REPLAY : FROZEN_REPLAY;
}

export function validate(bundle: string, expected: string) {
    const manifest = join(bundle, "inputs.json");
    require(isFile(manifest), "Missing required input: inputs.json");
    require(digest(manifest) === expected.toLowerCase(), "Altered required input: inputs.json");
    const data = json<HostInputs>(manifest);
    require(data.format === 2 && data.host === host(), "Incompatible bootstrap manifest or host");
    require(replayScripts(data).every(name => Object.hasOwn(data.source, name)), "Missing replay scripts in manifest");
    verifyUv(join(bundle, UV_ARCHIVE));
    const actual = inventory(join(bundle, "source"));
    for (const [path, hash] of Object.entries(data.source)) {
        require(Object.hasOwn(actual, path), "Missing required input: source/" + path);
        require(actual[path] === hash, "Altered required input: source/" + path);
    }
    require(same(Object.keys(actual).sort(), Object.keys(data.source).sort()), "Unexpected files in the bootstrap source tree");
    return data;
}

export function sources(data: PackageManifest, target: string, checkOptions?: string) {
    const tables = [data.c?.[target.split("-")[0]] ?? {}, data.c?.[target] ?? {}];
    if (checkOptions) {
        require(tables.every(table => Object.keys(table).every(key => key === "sources")),
            "Unsupported native options: " + checkOptions);
    }
    return [...(data["common-sources"] ?? []), ...(data["native-sources"] ?? []),
        ...tables.flatMap(table => table.sources ?? [])];
}

function nativeSources(out: string, scope: string, manifest: string) {
    const excluded = new Set(["assets", "assets.sha256", "build-libuv.py", "wasi", "uv", "uv.h"]);
    cpSync(join(dirname(manifest), "src/native"), join(out, scope, "src/native"), {
        recursive: true, filter: path => !excluded.has(basename(path)),
    });
    copy(manifest, join(out, scope, "package.toml"));
    return sources(toml<PackageManifest>(manifest), host()).map(name => `${scope}/${name}`);
}

function emitBuildRecipe(source: string, compiler: string[], shared: string[]) {
    const units = (dir: string) => readdirSync(join(source, dir)).filter(name => name.endsWith(".c")).sort()
        .map(name => `${dir}/${name}`);
    const compilerUnits = units("compiler-c");
    const probeUnits = units("probe-c");
    require(compilerUnits.includes("compiler-c/zeo_entry.c") && probeUnits.length, "Missing generated C units");
    require([...compiler, ...shared].every(name => isFile(join(source, name))), "Missing native translation unit");
    const check = host().endsWith("-arm64") ? "defined(_M_ARM64) || defined(__aarch64__)" : "defined(_M_X64) || defined(__x86_64__)";
    write(join(source, "CMakeLists.txt"), `cmake_minimum_required(VERSION 3.20)
project(zeo_bootstrap_host_io LANGUAGES C)
set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY "\${CMAKE_BINARY_DIR}/bin")
set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)
include(CheckCSourceCompiles)
check_c_source_compiles("#if !(${check})
#error wrong bootstrap target
#endif
int main(void) { return 0; }" ZEO_NATIVE_ARCH)
if(NOT ZEO_NATIVE_ARCH)
  message(FATAL_ERROR "Expected native ${host()} C compiler")
endif()
set(BUILD_TESTING OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_SHARED OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LIBUV_BUILD_BENCH OFF CACHE BOOL "" FORCE)
add_subdirectory("\${ZEO_UV_SOURCE}" libuv)
add_library(zeo_host OBJECT ${shared.join(" ")})
target_link_libraries(zeo_host PUBLIC uv_a)
add_executable(zeo-dev ${[...compilerUnits, ...compiler].join(" ")})
target_include_directories(zeo-dev PRIVATE compiler/src/native runtime)
target_link_libraries(zeo-dev PRIVATE zeo_host)
add_executable(host-io-probe ${probeUnits.join(" ")})
target_link_libraries(host-io-probe PRIVATE zeo_host)
foreach(target zeo_host zeo-dev host-io-probe)
  if(MSVC)
    target_compile_options(\${target} PRIVATE /utf-8 /fp:strict)
  elseif(CMAKE_C_COMPILER_ID MATCHES "^(GNU|Clang|AppleClang)$")
    target_compile_options(\${target} PRIVATE -ffp-contract=off -frounding-math -fexcess-precision=standard)
  endif()
endforeach()
`);
}

function archiveSource(out: string, evidence: Evidence, label: string, revision: string, ...paths: string[]) {
    const path = join(out, label + ".tar");
    evidence.run("archive-" + label, ["git", "archive", "--output=" + path, revision, ...paths], { cwd: ROOT });
    const checkout = join(out, label);
    extractTar(bytes(path), checkout);
    return checkout;
}

function stage(seedPath: string, uvSource: string, packageCache: string | undefined, out: string, evidence: Evidence) {
    verifyUv(uvSource);
    const seed = realpathSync(seedPath);
    evidence.run("seed", [seed, "--build-info"], { cwd: ROOT });
    const revision = evidence.run("revision", ["git", "rev-parse", "HEAD"], { cwd: ROOT }).stdout.toString().trim();
    const checkout = archiveSource(out, evidence, "candidate", revision, "compiler", "src/codegen/runtime", dirname(PROBE));
    const cache = packageCache ? resolve(packageCache) : join(out, "package-cache");
    if (!packageCache) {
        const lock = join(checkout, "compiler/package.lock");
        const locked = digest(lock);
        evidence.run("hydrate", [seed, "fetch", COMPILER, "--package-cache", cache], { cwd: checkout });
        require(digest(lock) === locked, "Hydration changed compiler/package.lock");
    }
    const uplift = archiveSource(out, evidence, "uplift", UPLIFT, "compiler");
    const emitter = join(uplift, "zeo-dev" + EXE);
    evidence.run("build-emitter", [seed, "build", COMPILER, "--target", "zeo-dev", "--locked", ...FLAGS,
        "--package-cache", cache, "--linker", "system", "-o", emitter], { cwd: uplift, timeout: 900 });
    const bundle = join(out, "bundle");
    const source = join(bundle, "source");
    const emitted = join(source, "compiler-c");
    parents(emitted);
    evidence.run("emit-compiler", [emitter, "emit-c", COMPILER, emitted, ...FLAGS, "--target", "zeo-dev", "--locked",
        "--package-cache", cache], { cwd: checkout, timeout: 900 });
    const rawProbe = join(out, "probe-c");
    evidence.run("emit-probe", [seed, "emit-c", PROBE, "-o", rawProbe, "--target", "probe", ...FLAGS,
        "--locked", "--package-cache", cache], { cwd: checkout });
    const probe = join(source, "probe-c");
    mkdir(probe);
    for (const name of readdirSync(rawProbe).filter(name => name.endsWith(".c"))) {
        const portable = bytes(join(rawProbe, name)).toString("latin1").replace(/^#line [^\r\n]*(?:\r?\n|$)/gm, "");
        write(join(probe, name), Buffer.from(portable, "latin1"));
    }
    copy(uvSource, join(bundle, UV_ARCHIVE));
    const compiler = nativeSources(source, "compiler", join(checkout, COMPILER));
    copy(join(checkout, "compiler/package.lock"), join(source, "compiler/package.lock"));
    copy(join(checkout, dirname(PROBE), "package.lock"), join(source, "probe.lock"));
    cpSync(join(checkout, "src/codegen/runtime"), join(source, "runtime"), { recursive: true });
    const shared = Object.entries(PACKAGES).flatMap(([name, version]) =>
        nativeSources(source, name, join(cache, "zeo", name, version, "package.toml")));
    const std = toml<PackageManifest>(join(source, "zeo-std/package.toml"));
    const packaged = std["native-assets"][host()]["link-inputs"];
    require(packaged.length === 1 && /^libuv\.[^.]+$/.test(basename(packaged[0])), "Std libuv asset changed");
    emitBuildRecipe(source, compiler, shared);
    for (const script of REPLAY) {
        const destination = join(source, script);
        parents(dirname(destination));
        copy(join(ROOT, script), destination);
    }
    const manifest = join(bundle, "inputs.json");
    saveSorted(manifest, {
        format: 2, host: host(), revision, flags: FLAGS,
        generator: { uplift: UPLIFT, sha256: digest(emitter), seed_sha256: digest(seed) },
        stdlib: { revision: STDLIB, packages: PACKAGES, replaced_asset: packaged[0] },
        libuv: { version: "v1.52.1", commit: UV_COMMIT, sha256: UV_SHA256, licenses: ["LICENSE", "LICENSE-extra", "LICENSE-docs"] },
        source: inventory(source),
    });
    const checksum = digest(manifest);
    write(join(out, "manifest.sha256"), checksum + "\n");
    console.log(`Staged ${host()} bundle with manifest SHA-256 ${checksum}`);
}

export function tool(name: string, path?: string) {
    const found = which(name, path);
    require(found, "Required tool unavailable: " + name);
    return found;
}

export function offlineEnvironment(cc: string, out: string, ambient: Env = process.env) {
    const dirs = [dirname(cc)];
    const keys = ["SystemRoot", "WINDIR", "INCLUDE", "LIB", "LIBPATH", "WindowsSdkDir",
        "WindowsSDKVersion", "VCToolsVersion", "VSCMD_ARG_TGT_ARCH", "SDKROOT", "DEVELOPER_DIR", "MACOSX_DEPLOYMENT_TARGET"];
    const env: Env = {};
    for (const key of keys) if (ambient[key] !== undefined) env[key] = ambient[key];
    if (WINDOWS) {
        for (const name of ["rc.exe", "mt.exe"]) dirs.push(dirname(tool(name, ambient.PATH)));
        dirs.push(join(ambient.SystemRoot!, "System32"));
    } else {
        dirs.push("/usr/bin", "/bin");
        env.LC_ALL = "C";
    }
    env.PATH = [...new Set(dirs)].join(delimiter);
    Object.assign(env, { TMP: out, TEMP: out, TMPDIR: out });
    for (const name of ["zeo", "zeo-dev", "cargo", "rustc"]) {
        require(!which(name, env.PATH), "Fallback tool on offline PATH: " + name);
    }
    return env;
}

function testInputRejections(bundle: string, expected: string, out: string, data: HostInputs) {
    const negative = join(out, "negative");
    cpSync(bundle, negative, { recursive: true });
    const results: Inventory = {};
    for (const rel of [UV_ARCHIVE, "source/compiler-c/zeo_program.h", "source/CMakeLists.txt",
        ...replayScripts(data).map(name => "source/" + name)]) {
        const path = join(negative, rel);
        const content = bytes(path);
        for (const action of ["Missing", "Altered"]) {
            if (action === "Missing") unlinkSync(path);
            else write(path, Buffer.concat([content, Buffer.from("\n")]));
            const message = `${action} required input: ${rel}`;
            try {
                validate(negative, expected);
            } catch (error) {
                require(error instanceof Error && error.message === message, "Wrong rejection: " + error);
                results[`${action.toLowerCase()} ${rel}`] = message;
                continue;
            }
            throw Error(`Accepted ${action.toLowerCase()} input: ${rel}`);
        }
        write(path, content);
    }
    return results;
}

function build(bundlePath: string, checksum: string, out: string, countJobs: number, evidence: Evidence) {
    const bundle = realpathSync(bundlePath);
    const manifest = validate(bundle, checksum);
    evidence.record("inputs", manifest);
    const rejections = testInputRejections(bundle, checksum, out, manifest);
    evidence.record("rejections", rejections);
    extractTar(bytes(join(bundle, UV_ARCHIVE)), out);
    const uv = join(out, "libuv-" + UV_COMMIT);
    const cc = tool(WINDOWS ? "cl.exe" : process.env.CC ?? "cc");
    const cmake = tool("cmake");
    const ninja = tool("ninja");
    const env = offlineEnvironment(cc, out);
    const options = { cwd: out, env };
    evidence.record("environment", env);
    evidence.record("host", { platform: `${platform()}-${release()}-${arch()}`, node: process.version });
    evidence.record("tools", Object.fromEntries([cc, cmake, ninja].map(path => [path, digest(path)])));
    evidence.run("cmake", [cmake, "--version"], options);
    evidence.run("ninja", [ninja, "--version"], options);
    if (WINDOWS) {
        evidence.run("compiler", [cc, "/Bv"], { ...options, codes: [0, 2] });
        for (const name of ["link", "lib"]) {
            evidence.run(name, [join(dirname(cc), name + ".exe"), "/?"], { ...options, codes: [0, 1100] });
        }
    } else {
        evidence.run("compiler", [cc, "-v"], options);
        if (platform() === "darwin") {
            evidence.run("sdk", ["xcodebuild", "-version"], options);
            evidence.run("sdk-version", ["xcrun", "--show-sdk-version"], options);
            evidence.run("sdk-path", ["xcrun", "--show-sdk-path"], options);
        } else {
            evidence.run("libc", ["getconf", "GNU_LIBC_VERSION"], options);
            evidence.run("linker", ["ld", "--version"], options);
            evidence.run("archiver", ["ar", "--version"], options);
        }
    }
    evidence.record("licenses", Object.fromEntries(manifest.libuv.licenses.map(name => [name, digest(join(uv, name))])));
    const obj = join(out, "build");
    evidence.run("configure", [cmake, "-S", join(bundle, "source"), "-B", obj, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_MAKE_PROGRAM=" + ninja, "-DCMAKE_C_COMPILER=" + cc, "-DZEO_UV_SOURCE=" + uv], options);
    for (const name of ["CMakeCache.txt", "CMakeFiles/CMakeConfigureLog.yaml"]) {
        if (isFile(join(obj, name))) copy(join(obj, name), join(evidence.directory, basename(name)));
    }
    evidence.run("build", [cmake, "--build", obj, "--parallel", String(countJobs), "--verbose"], { ...options, timeout: 1200 });
    const compiler = join(obj, "bin/zeo-dev" + EXE);
    const probe = join(obj, "bin/host-io-probe" + EXE);
    const archive = join(obj, "libuv", WINDOWS ? "libuv.lib" : "libuv.a");
    require(isFile(archive), "Missing freshly built libuv archive");
    const cwd = join(out, "smoke");
    mkdir(cwd);
    write(join(cwd, "test.zeo"), "fn main() -> i32 { return 0; }\n");
    const result = evidence.run("stage0-help", [compiler, "--help"], { cwd, env });
    const title = result.stdout.toString().split(/\r?\n/, 1)[0];
    require(title === "Zeo compiler development driver" || title === "Zeo compiler", "Unexpected Stage 0 help");
    evidence.run("stage0-check", [compiler, "check", "test.zeo"], { cwd, env });
    mkdir(join(cwd, "c"));
    evidence.run("stage0-emit", [compiler, "emit-c", "test.zeo", "c"], { cwd, env });
    require(isFile(join(cwd, "c/zeo_entry.c")), "Stage 0 did not emit C");
    const workloads = verifyWorkload(evidence, probe, out, env);
    validate(bundle, checksum);
    const input_rejections = Object.keys(rejections).length;
    evidence.record("qualified", { host: host(), manifest_sha256: checksum,
        artifacts: Object.fromEntries([archive, compiler, probe].map(path => [basename(path), digest(path)])),
        workloads, input_rejections, stage0: ["help", "check", "emit-c"] });
    console.log(`PASS ${host()}: Stage 0, ${workloads} native I/O cases, ${input_rejections} input integrity rejections`);
}

export const main = entry("bootstrap-host-io", `stage --seed FILE --uv-source FILE --out DIR [--package-cache DIR]
       bootstrap-host-io verify --bundle DIR --manifest-sha256 SHA
       bootstrap-host-io build --bundle DIR --manifest-sha256 SHA --out DIR [--jobs N]`, ([mode, ...args]) => {
    if (mode === "stage") {
        const options = command(args, ["out", "seed", "uv-source"], ["package-cache"]);
        const out = resolve(options.out);
        assertNewDirectory(out);
        stage(options.seed, options["uv-source"], options["package-cache"] as string | undefined, out,
            new Evidence(join(out, "evidence")));
    } else if (mode === "verify") {
        const options = command(args, ["bundle", "manifest-sha256"]);
        validate(options.bundle, options["manifest-sha256"]);
        console.log("Verified bootstrap replay scripts");
    } else {
        require(mode === "build", "Expected stage, verify or build");
        const options = command(args, ["out", "bundle", "manifest-sha256"], ["jobs"]);
        const count = jobs(options.jobs, 8);
        const out = resolve(options.out);
        assertNewDirectory(out);
        build(options.bundle, options["manifest-sha256"], out, count, new Evidence(join(out, "evidence")));
    }
});
direct(import.meta, main);

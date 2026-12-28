import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { appendFileSync, copyFileSync, existsSync, readFileSync, readdirSync, renameSync, statSync, symlinkSync, unlinkSync, utimesSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fixtureRoot, repositoryRoot } from "../../src/shared/paths.ts";
import { capture, readTrace, traceEnvironment, validBuild } from "../../src/build/build_trace.ts";
import { cli, digest, files, integer, newDirectory, runCli, UsageError } from "../../src/shared/harness.ts";

// These are the managed buckets scanned by the self-hosted cache pruner.
const managedBuckets = ["parsed", "checked", "checked-units", "semantic-state", "semantic-units",
    "source-manifests", "codegen", "generated", "objects", "links", "native-probes", "object-closures",
    "link-closures", "wasm-components", "cpp-import", "cpp-objects", "cpp-source-objects", "native-objects"];

function managedCacheFiles(cache: string) {
    return managedBuckets.flatMap(bucket => files(join(cache, bucket)).filter(path => {
        const name = basename(path);
        return !name.endsWith(".tmp") && !(bucket === "links" && /^slot-.*\.pdb$/i.test(name));
    }));
}

async function isolatedTools(root: string, msvc: string, timeout: number, env: NodeJS.ProcessEnv) {
    const directory = join(root, "tools");
    const bin = join(directory, "Hostx64", "x64");
    newDirectory(bin);
    const fixture = join(fixtureRoot, "native-cache/tool.c");
    const helper = join(directory, "helper.exe");
    const compiled = await capture([msvc, "/nologo", "/std:c17", "/Fe" + helper, fixture], directory, timeout, env, directory);
    assert.ok(validBuild(compiled), compiled.stderr);
    const original = dirname(msvc);
    // The mutation probe changes files in this copy only.
    for (const entry of readdirSync(original, { withFileTypes: true })) {
        if (entry.isFile() && /\.(?:dll|config)$/i.test(entry.name)) {
            copyFileSync(join(original, entry.name), join(bin, entry.name));
        }
    }
    const compiler = join(bin, "cl.exe");
    const linker = join(bin, "link.exe");
    const backend = join(bin, "c2.dll");
    const frontend = join(bin, "c1xx.dll");
    copyFileSync(helper, compiler);
    copyFileSync(helper, linker);
    const childEnvironment = Object.fromEntries(Object.entries(env).filter(([name]) => name.toUpperCase() !== "PATH"));
    childEnvironment.PATH = bin + ";" + process.env.PATH;
    childEnvironment.ZEO_TEST_REAL_CL = msvc;
    childEnvironment.ZEO_TEST_REAL_LINK = join(original, "link.exe");
    childEnvironment.ZEO_TEST_BACKEND = backend;
    childEnvironment.ZEO_TEST_CPP_FRONTEND = frontend;
    return { helper, compiler, backend, frontend, original, env: childEnvironment };
}

async function lockOutput(helper: string, path: string, timeout: number) {
    const child = spawn(helper, ["--lock", path], { stdio: ["pipe", "pipe", "inherit"], windowsHide: true });
    const active = new Promise<void>((resolve, reject) => {
        child.once("error", reject);
        child.once("exit", code => reject(new Error("Output lock exited before readiness with status " + code)));
        child.stdout.once("data", chunk => {
            if (String(chunk).trim() === "locked") resolve();
            else reject(new Error("Unexpected output from lock helper"));
        });
    });
    const timer = setTimeout(() => child.kill(), timeout * 1000);
    try {
        await active;
    } catch (error) {
        clearTimeout(timer);
        child.kill();
        throw error;
    }
    return async () => {
        clearTimeout(timer);
        assert.equal(child.exitCode, null, "Output lock ended before the build finished");
        assert.equal(child.signalCode, null, "Output lock timed out");
        const exited = once(child, "exit");
        child.stdin.end();
        const [status] = await exited;
        assert.equal(status, 0, "Output lock did not release normally");
    };
}

function caseDistinctDirectories(root: string) {
    const caseRoot = join(root, "case-sensitive");
    newDirectory(caseRoot);
    const caseSetup = spawnSync("fsutil", ["file", "setCaseSensitiveInfo", caseRoot, "enable"], {
        encoding: "utf8", windowsHide: true, timeout: 5_000,
    });
    if (caseSetup.status !== 0) {
        writeFileSync(join(root, "case-sensitive-setup.log"),
            (caseSetup.stdout ?? "") + (caseSetup.stderr ?? "") + (caseSetup.error ?? ""));
        console.error("Case-distinct SDK control unavailable on this host");
        return;
    }
    const selected = join(caseRoot, "SDK");
    const shadow = join(caseRoot, "sdk");
    newDirectory(selected);
    newDirectory(shadow);
    return { selected, shadow };
}

async function linkGuardControl(root: string, msvc: string, timeout: number, env: NodeJS.ProcessEnv, transcript?: string) {
    const left = join(root, "left");
    const right = join(root, "right");
    newDirectory(left);
    newDirectory(right);
    const alias = join(root, "alias");
    symlinkSync(right, alias, "junction");
    const selected = join(right, "uuid.lib");
    const replacement = join(root, "replacement.lib");
    const unlisted = join(right, "unlisted.lib");
    writeFileSync(selected, "selected input");
    writeFileSync(replacement, "replacement input");
    writeFileSync(unlisted, "uncovered input");
    const nextOutput = join(root, "next.exe");
    const priorOutput = join(right, "program.exe");
    writeFileSync(nextOutput, "replacement image");
    writeFileSync(priorOutput, "previous image");
    const caseDirectories = caseDistinctDirectories(root);
    const casePaths = caseDirectories
        ? [join(caseDirectories.selected, "uuid.lib"), join(caseDirectories.shadow, "uuid.lib")]
        : ["", ""];
    if (caseDirectories) for (const path of casePaths) copyFileSync(selected, path);
    const image = join(root, "guard.exe");
    const compileLogs = join(root, "compile");
    newDirectory(compileLogs);
    const compile = await capture([msvc, "/nologo", "/std:c17", "/O2", "/Gy", "/Fe" + image,
        join(repositoryRoot, "compiler", "src", "native", "payload_path.c"), join(fixtureRoot, "native-cache", "link_guard.c"),
        "/link", "/OPT:REF"], compileLogs, timeout, env, root);
    assert.ok(validBuild(compile), readFileSync(compile.stdout, "utf8") + readFileSync(compile.stderr, "utf8"));
    const logs = join(root, "probe");
    newDirectory(logs);
    const run = await capture([image, left + ";" + right, selected, join(left, "uuid.lib"), replacement,
        join(alias, "uuid.lib"), unlisted, alias, ...casePaths, nextOutput, priorOutput,
        ...(transcript ? [transcript] : [])], logs, timeout, env, root);
    const stdout = readFileSync(run.stdout, "utf8");
    assert.ok(validBuild(run), stdout + readFileSync(run.stderr, "utf8"));
    assert.match(stdout, /Guarded output directory rename failed with Win32 error 32/);
    assert.equal(readFileSync(priorOutput, "utf8"), "replacement image");
    assert.match(stdout, /Mutation denial, file identity, shadow selection, uncovered input, junction rejection and concurrent cleanup passed/);
    if (caseDirectories) assert.match(stdout, /Case-distinct SDK file identities passed/);
    console.error(stdout.trim());
}

function stackReserve(image: string) {
    const pe = readFileSync(image);
    const header = pe.readUInt32LE(0x3c);
    assert.equal(pe.readUInt32LE(header), 0x4550);
    assert.equal(pe.readUInt16LE(header + 24), 0x20b);
    return pe.readBigUInt64LE(header + 24 + 72);
}

async function stagedLibraries(root: string, compiler: string, msvc: string, timeout: number, env: NodeJS.ProcessEnv) {
    newDirectory(root);
    const librarian = join(dirname(msvc), "lib.exe");
    for (const kind of ["explicit", "package"]) {
        const fixture = join(root, kind);
        newDirectory(join(fixture, "src"));
        const manifest = join(fixture, "package.toml");
        const library = join(fixture, "input.lib");
        const object = join(fixture, "input.obj");
        const native = join(fixture, "input.c");
        const image = join(fixture, "program.exe");
        const cache = join(fixture, "cache");
        const linkDirectory = join(cache, "links");
        const flags = kind === "explicit" ? ["--link-input", library] : [];
        const assets = kind === "package" ? '[native-assets.windows-x64]\nlink-inputs = ["input.lib"]\n' : "";
        writeFileSync(manifest, `manifest-version = 1
${assets}[package]
name = "staged-library-cache"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = ""
`);
        writeFileSync(join(fixture, "src", "main.zeo"), `extern C fn library_value() -> i32;
fn main() -> i32 {
    // SAFETY: The fixture supplies a matching C function with no pointer arguments.
    unsafe { return library_value(); }
}
`);
        const createLibrary = async (value: number, output = library, symbol = "library_value") => {
            writeFileSync(native, `int ${symbol}(void) { return ${value}; }\n`);
            const compileLogs = join(fixture, "compile-library-" + value);
            newDirectory(compileLogs);
            const compile = await capture([msvc, "/nologo", "/c", "/Fo" + object, native], compileLogs, timeout, env, fixture);
            assert.ok(validBuild(compile), readFileSync(compile.stderr, "utf8"));
            const libraryLogs = join(fixture, "archive-library-" + value);
            newDirectory(libraryLogs);
            const archive = await capture([librarian, "/nologo", "/out:" + output, object], libraryLogs, timeout, env, fixture);
            assert.ok(validBuild(archive), readFileSync(archive.stderr, "utf8"));
        };
        const build = async (name: string, expected: number, work: number[], options: {
            clean?: boolean; cacheDir?: string; env?: NodeJS.ProcessEnv; output?: string;
            loose?: "default" | "executable"; profile?: "shipping";
        } = {}) => {
            console.error(`Staged ${kind} library ${name}`);
            const logs = join(fixture, name);
            newDirectory(logs);
            const program = options.clean ? join(fixture, "clean.exe") : options.output ?? image;
            const input = options.loose
                ? [join(fixture, "src", "main.zeo"), ...(options.loose === "executable" ? ["--kind", "executable"] : [])]
                : [manifest, "--target", "fixture"];
            const result = await capture([compiler, "build", ...input, "--runtime-root", repositoryRoot,
                "--profile", options.profile ?? "iteration", ...(options.profile ? ["--lto", "off"] : []),
                "--runtime-checks", "on", "--linker", "system", "--explain",
                ...(options.clean ? ["--no-cache"] : ["--cache-dir", options.cacheDir ?? cache]), ...flags, "-o", program],
                logs, timeout, options.env ?? env, fixture);
            assert.ok(validBuild(result), readFileSync(result.stderr, "utf8"));
            const trace = await readTrace(result.stderr);
            assert.ok(trace?.success);
            assert.deepEqual([trace.object_hits, trace.object_misses, trace.link_hits, trace.link_misses], work,
                readFileSync(result.stderr, "utf8"));
            const oracle = join(logs, "run");
            newDirectory(oracle);
            const observed = await capture([program], oracle, timeout, env, fixture);
            assert(!observed.timedOut && !observed.interrupted && !observed.launchError);
            assert.equal(observed.exit, expected, observed.stderr);
        };
        const records = (directory = linkDirectory) => files(directory).filter(path => path.endsWith(".meta"));
        const validateRecord = (meta: string) => {
            const libs = readFileSync(meta.replace(/\.meta$/, ".libs"), "utf8");
            assert.match(libs, /[\\/]ws2_32\.lib\r?$/im);
            assert.match(libs, /[\\/]delayimp\.lib\r?$/im);
            assert.doesNotMatch(libs, /(?:explicit-|library-\d+-input\.lib)/i);
        };
        await createLibrary(42);
        const initialLibrary = digest(library);
        await build("cold", 42, [0, 1, 0, 1]);
        const [initialRecord] = records();
        assert(initialRecord, "Missing link metadata after the cold build");
        validateRecord(initialRecord);
        const initialImage = digest(image);
        await build("warm", 42, [1, 0, 1, 0]);
        assert.equal(digest(image), initialImage);
        await createLibrary(43);
        assert.notEqual(digest(library), initialLibrary);
        await build("changed-library", 43, [1, 0, 0, 1]);
        const record = records().find(path => path !== initialRecord);
        assert(record, "Changed library did not create a new link record");
        validateRecord(record);
        await build("clean-changed-library", 43, [0, 1, 0, 1], { clean: true });
        await build("warm-changed-library", 43, [1, 0, 1, 0]);
        writeFileSync(record, "corrupt link metadata\n");
        await build("corrupt-metadata", 43, [1, 0, 0, 1]);
        validateRecord(record);
        await build("warm-after-corrupt-metadata", 43, [1, 0, 1, 0]);
        unlinkSync(record);
        await build("missing-metadata", 43, [1, 0, 0, 1]);
        assert(existsSync(record), "Missing metadata was not restored");
        validateRecord(record);
        await build("warm-after-missing-metadata", 43, [1, 0, 1, 0]);
        if (kind !== "explicit") continue;

        const pdb = record.replace(/\.meta$/, ".pdb");
        const pdbMetadata = () => {
            const fields = readFileSync(record, "utf8").trimEnd().split(/\r?\n/);
            assert.equal(fields[3], "1");
            assert.equal(fields[4], digest(pdb));
            return fields;
        };
        const invalidFlag = pdbMetadata();
        invalidFlag[3] = "2";
        writeFileSync(record, invalidFlag.join("\n") + "\n");
        await build("invalid-pdb-flag", 43, [1, 0, 0, 1]);
        const falseAbsence = pdbMetadata();
        falseAbsence[3] = "0";
        falseAbsence[4] = "-";
        writeFileSync(record, falseAbsence.join("\n") + "\n");
        unlinkSync(pdb);
        await build("missing-required-pdb-with-absent-flag", 43, [1, 0, 0, 1]);
        pdbMetadata();
        unlinkSync(pdb);
        await build("missing-required-pdb", 43, [1, 0, 0, 1]);
        pdbMetadata();
        await build("warm-after-pdb-repair", 43, [1, 0, 1, 0]);

        const shipping = { profile: "shipping", cacheDir: join(fixture, "shipping-cache") } as const;
        await build("cold-without-pdb", 43, [0, 1, 0, 1], shipping);
        const [shippingRecord] = records(join(shipping.cacheDir, "links"));
        assert(shippingRecord, "Missing shipping link record");
        const noPdb = readFileSync(shippingRecord, "utf8").trimEnd().split(/\r?\n/);
        assert.deepEqual(noPdb.slice(3, 5), ["0", "-"]);
        assert(!existsSync(shippingRecord.replace(/\.meta$/, ".pdb")));
        noPdb[4] = pdbMetadata()[4];
        writeFileSync(shippingRecord, noPdb.join("\n") + "\n");
        await build("contradictory-pdb-digest", 43, [1, 0, 0, 1], shipping);
        assert.deepEqual(readFileSync(shippingRecord, "utf8").split(/\r?\n/).slice(3, 5), ["0", "-"]);
        await build("warm-without-pdb", 43, [1, 0, 1, 0], shipping);

        const looseCache = join(fixture, "loose-cache");
        const loose = { loose: "default", cacheDir: looseCache } as const;
        await build("cold-loose-source", 43, [0, 1, 0, 1], loose);
        const defaultStack = stackReserve(image);
        await build("warm-loose-source", 43, [1, 0, 1, 0], loose);
        const explicitExecutable = { ...loose, loose: "executable" } as const;
        await build("loose-source-explicit-stack", 43, [1, 0, 0, 1], explicitExecutable);
        assert.equal(stackReserve(image), 8_388_608n);
        assert.notEqual(defaultStack, stackReserve(image));
        assert.equal(records(join(looseCache, "links")).length, 2);
        await build("warm-loose-source-explicit-stack", 43, [1, 0, 1, 0], explicitExecutable);
        await build("warm-loose-source-default-stack", 43, [1, 0, 1, 0], loose);
        assert.equal(stackReserve(image), defaultStack);

        const shadowDirectory = join(fixture, "shadow-library");
        newDirectory(shadowDirectory);
        const ws2 = env.LIB!.split(";").map(path => join(path, "ws2_32.lib")).find(existsSync);
        assert(ws2, "MSVC setup did not supply ws2_32.lib");
        const caseDirectories = caseDistinctDirectories(fixture);
        const alternate = caseDirectories?.shadow ?? join(fixture, "alternate-library");
        if (caseDirectories) {
            copyFileSync(ws2, join(caseDirectories.selected, "ws2_32.lib"));
        } else {
            newDirectory(alternate);
        }
        copyFileSync(ws2, join(alternate, "ws2_32.lib"));
        const roots = [shadowDirectory, ...(caseDirectories ? [caseDirectories.selected] : []), env.LIB];
        const searched = { ...env, LIB: roots.join(";") };
        const searchCache = join(fixture, "search-cache");
        const search = { env: searched, cacheDir: searchCache };
        const priorImage = digest(image);
        const priorRecord = records(join(looseCache, "links")).find(path =>
            readFileSync(path, "utf8").split(/\r?\n/)[1] === priorImage);
        assert(priorRecord, "Missing record for the executable being replaced");
        const priorPdb = priorRecord.replace(/\.meta$/, ".pdb");
        const priorPdbDigest = digest(priorPdb);
        await build("cold-before-shadow", 43, [0, 1, 0, 1], search);
        assert.notEqual(digest(image), priorImage);
        assert.equal(digest(priorPdb), priorPdbDigest);
        await build("warm-before-shadow", 43, [1, 0, 1, 0], search);
        const [searchRecord] = records(join(searchCache, "links"));
        assert(searchRecord, "Missing pre-shadow link record");
        const searchFields = readFileSync(searchRecord, "utf8").split(/\r?\n/);
        assert.equal(searchFields[1], digest(image));
        assert.equal(searchFields[3], "1");
        assert.equal(searchFields[4], digest(searchRecord.replace(/\.meta$/, ".pdb")));
        if (caseDirectories) {
            const implicit = readFileSync(searchRecord.replace(/\.meta$/, ".libs"), "utf8").replaceAll("\\", "/");
            assert(implicit.includes(caseDirectories.selected.replaceAll("\\", "/") + "/ws2_32.lib"));
        }
        const originalMetadata = digest(searchRecord);
        const parked = join(fixture, "empty-search-root");
        renameSync(shadowDirectory, parked);
        symlinkSync(alternate, shadowDirectory, "junction");
        await build("new-implicit-junction-shadow", 43, [1, 0, 0, 1], search);
        assert.equal(digest(searchRecord), originalMetadata);
        renameSync(shadowDirectory, join(fixture, "parked-junction"));
        renameSync(parked, shadowDirectory);
        await build("warm-after-junction-removed", 43, [1, 0, 1, 0], search);
        copyFileSync(ws2, join(shadowDirectory, "ws2_32.lib"));
        await build("new-implicit-shadow", 43, [1, 0, 0, 1], search);
        await build("warm-after-shadow", 43, [1, 0, 1, 0], search);

        const guardedCache = join(fixture, "guarded-cache");
        const guardedLinks = join(guardedCache, "links");
        newDirectory(guardedLinks);
        const guardedImage = join(fixture, "guarded.exe");
        const guarded = {
            env: { ...env, LIB: guardedLinks + ";" + env.LIB }, cacheDir: guardedCache, output: guardedImage,
        };
        assert(!existsSync(guardedImage));
        await build("cold-guarded-link-cache", 43, [0, 1, 0, 1], guarded);
        assert.equal(records(guardedLinks).length, 0);
        await build("warm-guarded-link-cache", 43, [1, 0, 0, 1], guarded);
        assert.equal(records(guardedLinks).length, 0);

        const unlisted = join(shadowDirectory, "unlisted.lib");
        await createLibrary(1, unlisted, "uncovered_value");
        writeFileSync(join(fixture, "extra.c"), `#pragma comment(lib, "unlisted.lib")
extern int uncovered_value(void);
int extra(void) { return uncovered_value(); }
`);
        const original = readFileSync(manifest, "utf8");
        writeFileSync(manifest, original.replace("manifest-version = 1\n", 'manifest-version = 1\ncommon-sources = ["extra.c"]\n'));
        writeFileSync(join(fixture, "src", "main.zeo"), `extern C fn library_value() -> i32;
extern C fn extra() -> i32;
fn main() -> i32 {
    // SAFETY: Both fixture-built C functions match these signatures and take no pointers.
    unsafe { return library_value() + extra(); }
}
`);
        const uncoveredCache = join(fixture, "uncovered-cache");
        const uncovered = { env: searched, cacheDir: uncoveredCache };
        await build("cold-uncovered-implicit-library", 44, [0, 2, 0, 1], uncovered);
        await build("warm-uncovered-implicit-library", 44, [2, 0, 0, 1], uncovered);
        assert.equal(files(join(uncoveredCache, "links")).filter(path => path.endsWith(".meta")).length, 0);

        writeFileSync(manifest, original.replace('kind = "executable"', 'kind = "shared-library"'));
        writeFileSync(join(fixture, "src", "main.zeo"), `extern C fn library_value() -> i32;
export C fn answer() -> i32 {
    // SAFETY: The fixture supplies a matching C function with no pointer arguments.
    unsafe { return library_value(); }
}
`);
        const sharedCache = join(fixture, "shared-cache");
        for (const [name, compiles] of [["shared-cold", 1], ["shared-unchanged", 0]] as const) {
            const logs = join(fixture, name);
            newDirectory(logs);
            const dll = join(fixture, "program.dll");
            const result = await capture([compiler, "build", manifest, "--target", "fixture", "--runtime-root", repositoryRoot,
                "--profile", "iteration", "--linker", "system", "--cache-dir", sharedCache, ...flags, "-o", dll],
            logs, timeout, env, fixture);
            assert.ok(validBuild(result), readFileSync(result.stderr, "utf8"));
            const trace = await readTrace(result.stderr);
            assert.ok(trace?.success && statSync(dll).size > 0);
            assert.deepEqual([trace.object_misses, trace.link_hits, trace.link_misses], [compiles, 0, 1]);
            assert.equal(files(join(sharedCache, "links")).filter(path => path.endsWith(".meta")).length, 0);
        }
    }
}

async function main(): Promise<number> {
    const config = cli("tests/compiler/native_cache_test.ts --compiler PATH --output DIR [--timeout SECONDS] " +
        "[--staged-libraries-only | --link-guard-only [--link-transcript PATH]]", {
        compiler: { type: "string" }, output: { type: "string" }, timeout: { type: "string", default: "60" },
        "staged-libraries-only": { type: "boolean" },
        "link-guard-only": { type: "boolean" },
        "link-transcript": { type: "string" },
    });
    if (!config) return 0;
    if (process.platform !== "win32" || process.arch !== "x64") {
        throw new UsageError("This test requires an x64 Windows host and the configured MSVC toolchain");
    }
    const compiler = resolve(config.required("compiler"));
    const root = resolve(config.required("output"));
    const runtime = repositoryRoot;
    const timeout = integer(config.required("timeout"));
    if (timeout < 1 || timeout > 2_147_483) throw new UsageError("invalid timeout");
    const cl = spawnSync("where.exe", ["cl.exe"], { encoding: "utf8", windowsHide: true });
    assert.equal(cl.status, 0, cl.stderr);
    const msvc = cl.stdout.split(/\r?\n/)[0];
    assert.ok(msvc);
    const env = traceEnvironment(true, false, false);
    for (const key of Object.keys(env)) {
        if (["CC", "ZEO_CACHE_MAX_BYTES", "ZEO_CACHE_MAX_ENTRIES"].includes(key.toUpperCase())) delete env[key];
    }
    env.VSLANG = "1033";
    assert.ok(env.INCLUDE, "Run with the configured MSVC INCLUDE environment");
    assert.ok(env.LIB, "Run with the configured MSVC LIB environment");

    newDirectory(root);
    const transcript = config.values["link-transcript"];
    await linkGuardControl(join(root, "link-guard"), msvc, timeout, env, transcript ? resolve(transcript) : undefined);
    if (config.flags.has("link-guard-only")) return 0;
    await stagedLibraries(join(root, "staged-libraries"), compiler, msvc, timeout, env);
    if (config.flags.has("staged-libraries-only")) return 0;
    for (const dir of ["src/app", "native/left", "native/right", "native/include", "extra-include", "extra-lib"]) {
        newDirectory(join(root, dir));
    }
    const manifest = join(root, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
common-sources = ["native/left/left_probe.c", "native/right/value.c"]
[package]
name = "native-cache-test"
version = "0.1.0"
source-root = "src"
[c.windows-x64]
include-dirs = ["native/include"]
[targets.fixture]
kind = "executable"
root-module = "app"
`);
    writeFileSync(join(root, "src/app/main.zeo"), `extern C fn left() -> i32;
extern C fn right() -> i32;
fn main() -> i32 { unsafe { return left() + right(); } }
`);
    const local = join(root, "native/left/local_value.h");
    const nested = join(root, "native/left/nested_value.h");
    const shadow = join(root, "native/right/search_value.h");
    const leftSource = join(root, "native/left/left_probe.c");
    writeFileSync(leftSource, '#include "local_value.h"\nint left(void) { return LEFT; }\n');
    writeFileSync(local, '#include "nested_value.h"\n#define LEFT NESTED\n');
    writeFileSync(nested, "#define NESTED 20\n");
    writeFileSync(join(root, "native/right/value.c"),
        '#define HEADER "search_value.h"\n#include HEADER\nint right(void) { return RIGHT; }\n');
    writeFileSync(join(root, "native/include/search_value.h"), "#define RIGHT 22\n");

    const cache = join(root, "cache");
    const executable = join(root, "program.exe");
    const build = async (label: string, expected: number, options: {
        flags?: string[]; env?: NodeJS.ProcessEnv; noCache?: boolean; cacheDir?: string; failure?: RegExp; image?: string;
    } = {}) => {
        console.error("Native cache regression " + label);
        const directory = join(root, label);
        newDirectory(directory);
        const image = options.image ?? (options.noCache ? join(directory, "clean.exe") : executable);
        const result = await capture([compiler, "build", manifest, "--target", "fixture",
            "--profile", "iteration", "--linker", "system",
            "--runtime-root", runtime,
            ...(options.noCache ? ["--no-cache"] : ["--cache-dir", options.cacheDir ?? cache]),
            "--timings", ...(options.flags ?? []), "-o", image], directory, timeout, options.env ?? env, root);
        const trace = await readTrace(result.stderr);
        assert.ok(trace, result.stderr);
        if (options.failure) {
            assert.equal(result.timedOut, false, result.stderr);
            assert.equal(result.launchError, undefined, result.stderr);
            assert.equal(result.exit, 1, result.stderr);
            assert.match(readFileSync(result.stderr, "utf8"), options.failure);
            return trace;
        }
        assert.ok(validBuild(result), result.stderr);
        const run = join(directory, "run");
        newDirectory(run);
        const observed = await capture([image], run, timeout, env, root);
        assert.equal(observed.timedOut, false, observed.stderr);
        assert.equal(observed.launchError, undefined, observed.stderr);
        assert.equal(observed.exit, expected, observed.stderr);
        return trace;
    };
    const preprocessed = (trace: Awaited<ReturnType<typeof build>>) => trace.phases.preprocess.child_samples;
    const linked = (trace: Awaited<ReturnType<typeof build>>) => [trace.link_hits, trace.link_misses];
    const proofDirectory = join(cache, "object-closures");

    const cold = await build("cold", 42);
    assert.equal(preprocessed(cold), 6);
    assert.deepEqual(linked(cold), [0, 1]);
    const proofs = readdirSync(proofDirectory).filter(name => name.startsWith("msvc-") && name.endsWith(".proof"));
    assert.equal(proofs.length, 1, "Only the closed quoted include chain should yield a proof");
    const proof = join(proofDirectory, proofs[0]);
    const coldDigest = digest(executable);
    utimesSync(executable, 1_700_000_000, 1_700_000_000);
    const preserved = statSync(executable).mtimeMs;
    const warm = await build("warm", 42);
    assert.equal(preprocessed(warm), 4);
    assert.equal(warm.object_misses, 0);
    assert.deepEqual(linked(warm), [1, 0]);
    assert.equal(statSync(executable).mtimeMs, preserved);
    assert.equal(digest(executable), coldDigest);

    writeFileSync(proof, Buffer.alloc(statSync(proof).size, 0x30));
    const damagedProof = await build("damaged-proof", 42);
    assert.equal(preprocessed(damagedProof), 6);
    assert.equal(damagedProof.object_misses, 0);
    assert.notEqual(readFileSync(proof, "utf8"), "0".repeat(statSync(proof).size));
    writeFileSync(executable, "incorrect output\n");
    const repaired = await build("repair-output", 42);
    assert.deepEqual(linked(repaired), [1, 0]);
    assert.equal(digest(executable), coldDigest);
    unlinkSync(executable);
    assert.deepEqual(linked(await build("restore-output", 42)), [1, 0]);
    assert.equal(digest(executable), coldDigest);

    const toolEnv = { ...env, INCLUDE: env.INCLUDE + ";" + join(root, "extra-include") };
    const changedEnvironment = await build("changed-toolchain-environment", 42, { env: toolEnv });
    assert.equal(preprocessed(changedEnvironment), 6);
    assert.ok(changedEnvironment.object_misses > 0);
    assert.equal(preprocessed(await build("warm-toolchain-environment", 42, { env: toolEnv })), 4);
    assert.equal(preprocessed(await build("explicit-compiler-replays", 42, { env: { ...env, CC: msvc } })), 6);

    writeFileSync(nested, "#define NESTED 21\n");
    const header = await build("edited-transitive-header", 43);
    assert.equal(preprocessed(header), 6);
    assert.equal(header.object_misses, 1);
    assert.equal(preprocessed(await build("warm-edited-header", 43)), 4);
    const nativeObjects = join(cache, "native-objects");
    const currentMeta = readdirSync(nativeObjects).filter(name => name.endsWith(".meta"));
    const currentProofs = readdirSync(proofDirectory).filter(name => name.startsWith("msvc-") && name.endsWith(".proof"));
    const provenDigests = new Set(currentProofs.map(name => readFileSync(join(proofDirectory, name), "utf8").split("\n")[1]));
    for (const name of currentMeta) {
        if (provenDigests.has(readFileSync(join(nativeObjects, name), "utf8").split("\n")[0])) {
            writeFileSync(join(nativeObjects, name.replace(/\.meta$/, ".obj")), "incorrect object\n");
        }
    }
    const repairedObject = await build("damaged-object", 43);
    assert.equal(preprocessed(repairedObject), 6);
    assert.equal(repairedObject.object_misses, 1);
    writeFileSync(shadow, "#define RIGHT 23\n");
    const shadowed = await build("new-quoted-shadow", 44);
    assert.equal(preprocessed(shadowed), 4);
    assert.equal(shadowed.object_misses, 1);
    await build("clean-shadowed-control", 44, { noCache: true });

    const flags = ["--runtime-checks", "off"];
    const changedFlags = await build("changed-flags", 44, { flags });
    assert.equal(preprocessed(changedFlags), 6);
    assert.ok(changedFlags.object_misses > 0);
    assert.deepEqual(linked(changedFlags), [0, 1]);
    assert.equal(preprocessed(await build("warm-new-flags", 44, { flags })), 4);
    await build("clean-new-flags-control", 44, { flags, noCache: true });

    writeFileSync(join(root, "native/include/nested_value.h"), "#define NESTED 24\n");
    unlinkSync(nested);
    assert.equal(preprocessed(await build("removed-local-sibling", 47)), 6);
    await build("clean-external-sibling", 47, { noCache: true });
    writeFileSync(nested, "#define NESTED 21\n");
    assert.equal(preprocessed(await build("local-sibling-reappears", 44)), 6);
    assert.equal(preprocessed(await build("warm-returned-sibling", 44)), 4);
    await build("clean-returned-sibling", 44, { noCache: true });

    writeFileSync(leftSource, '#include "local_value.h"\nint left(void) { return LEFT + 1; }\n');
    assert.equal((await build("proof-eligible-source-edit", 45)).object_misses, 1);
    assert.equal(preprocessed(await build("warm-source-edit", 45)), 4);
    await build("clean-source-edit", 45, { noCache: true });
    const originalManifest = readFileSync(manifest, "utf8");
    writeFileSync(leftSource, '#include "local_value.h"\n#ifndef BIAS\n#define BIAS 0\n#endif\nint left(void) { return LEFT + BIAS; }\n');
    const withBias = (value: string) => originalManifest.replace('include-dirs = ["native/include"]',
        'include-dirs = ["native/include"]\ndefines = { BIAS = "' + value + '" }');
    writeFileSync(manifest, withBias("0"));
    await build("native-flag-baseline", 44);
    assert.equal((await build("warm-native-flag-baseline", 44)).object_misses, 0);
    const fixedSource = digest(leftSource);
    writeFileSync(manifest, withBias("4"));
    assert.ok((await build("native-flag-changes-result", 48)).object_misses > 0);
    assert.equal(digest(leftSource), fixedSource);
    await build("warm-native-flag", 48);
    await build("clean-native-flag", 48, { noCache: true });
    writeFileSync(manifest, originalManifest);

    const libEnv = { ...env, LIB: join(root, "extra-lib") + ";" + env.LIB };
    await build("unshadowed-library", 44, { env: libEnv });
    assert.deepEqual(linked(await build("warm-unshadowed-library", 44, { env: libEnv })), [1, 0]);
    const beforeShadow = digest(executable);
    const badLibrary = join(root, "extra-lib", "ws2_32.lib");
    writeFileSync(badLibrary, "this is not a library\n");
    const linkError = /LNK1107|invalid or corrupt file/i;
    await build("shadowed-library-cache", 44, { env: libEnv, failure: linkError });
    assert.equal(digest(executable), beforeShadow);
    await build("shadowed-library-clean", 44, { env: libEnv, noCache: true, failure: linkError });
    unlinkSync(badLibrary);
    await build("removed-library-shadow", 44, { env: libEnv });

    const libCache = join(root, "lib-record-cache");
    await build("complete-library-record", 44, { env: libEnv, cacheDir: libCache });
    assert.deepEqual(linked(await build("warm-complete-library-record", 44, { env: libEnv, cacheDir: libCache })), [1, 0]);
    const records = files(join(libCache, "links")).filter(path => path.endsWith(".libs"));
    assert.equal(records.length, 1);
    const record = records[0];
    const lines = readFileSync(record, "utf8").trimEnd().split(/\r?\n/);
    assert.ok(lines.slice(1).some(line => /delayimp\.lib$/i.test(line)));
    writeFileSync(record, lines[0] + "\n");
    const delayShadow = join(root, "extra-lib", "delayimp.lib");
    writeFileSync(delayShadow, "this is not a library\n");
    const publishedBeforeTruncation = digest(executable);
    await build("truncated-library-record-with-shadow", 44, { env: libEnv, cacheDir: libCache, failure: linkError });
    assert.equal(digest(executable), publishedBeforeTruncation);
    await build("clean-truncated-library-shadow-control", 44, { env: libEnv, noCache: true, failure: linkError });
    unlinkSync(delayShadow);
    assert.deepEqual(linked(await build("repair-truncated-library-record", 44, { env: libEnv, cacheDir: libCache })), [0, 1]);
    const linkMeta = record.replace(/\.libs$/, ".meta");
    writeFileSync(linkMeta, readFileSync(linkMeta, "utf8").split("\n").slice(0, 5).join("\n") + "\n");
    assert.deepEqual(linked(await build("replace-legacy-link-metadata", 44, { env: libEnv, cacheDir: libCache })), [0, 1]);
    unlinkSync(record);
    assert.deepEqual(linked(await build("replace-missing-library-record", 44, { env: libEnv, cacheDir: libCache })), [0, 1]);
    assert.deepEqual(linked(await build("warm-repaired-library-record", 44, { env: libEnv, cacheDir: libCache })), [1, 0]);

    const isolated = await isolatedTools(root, msvc, timeout, env);
    const forwarderBin = join(root, "forwarder");
    newDirectory(forwarderBin);
    const forwarder = join(forwarderBin, "cl.exe");
    copyFileSync(isolated.helper, forwarder);
    const forwarderEnv = { ...env, CC: forwarder, ZEO_TEST_REAL_CL: msvc };
    const forwarderCache = join(root, "forwarder-cache");
    const forwardedCold = await build("standalone-compiler-cold", 44, { env: forwarderEnv, cacheDir: forwarderCache });
    const forwardedWarm = await build("standalone-compiler-warm", 44, {
        env: forwarderEnv, cacheDir: forwarderCache, flags: ["--incremental-link"],
    });
    for (const trace of [forwardedCold, forwardedWarm]) {
        assert.equal(trace.object_hits, 0);
        assert.equal(trace.object_misses, 3);
        assert.equal(preprocessed(trace), 6);
        assert.deepEqual(linked(trace), [0, 1]);
    }
    assert.equal(forwardedWarm.frontend_cache_hits, 1);
    for (const dir of ["objects", "native-objects", "object-closures", "links", "incremental-links"]) {
        assert.equal(files(join(forwarderCache, dir)).length, 0, dir);
    }
    await build("standalone-compiler-clean", 44, { env: forwarderEnv, noCache: true });
    const isolatedEnv = { ...isolated.env, ZEO_TEST_HEADER: nested };
    const isolatedCache = join(root, "isolated-cache");
    const changedInputs = /native C inputs changed during the build/;
    const beforeRace = digest(executable);
    writeFileSync(nested, "#define NESTED 20\n");
    await build("header-aba-during-preprocessing", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "header-aba" }, cacheDir: isolatedCache, failure: changedInputs,
    });
    assert.equal(digest(executable), beforeRace);
    for (const dir of ["objects", "native-objects", "object-closures"]) {
        assert.deepEqual(readdirSync(join(isolatedCache, dir)), [], "Rejected build populated " + dir);
    }
    await build("isolated-control", 43, { env: isolatedEnv, cacheDir: isolatedCache });
    const postReplayCache = join(root, "post-replay-cache");
    const beforePostReplay = digest(executable);
    await build("header-edit-after-live-replay", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "post-replay-header-edit" },
        cacheDir: postReplayCache, failure: changedInputs,
    });
    assert.equal(digest(executable), beforePostReplay);
    assert.match(readFileSync(nested, "utf8"), /21/);
    assert.equal(files(join(postReplayCache, "object-closures")).length, 0);
    assert.equal(files(join(postReplayCache, "native-objects")).length, 0);
    writeFileSync(nested, "#define NESTED 20\n");
    await build("clean-post-replay-control", 43, { env: isolatedEnv, noCache: true });

    const beforeFinalEdit = digest(executable);
    const incremental = ["--incremental-link"];
    await build("header-edit-after-object-selection", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "link-edit" }, cacheDir: isolatedCache,
        flags: incremental, failure: changedInputs,
    });
    assert.equal(digest(executable), beforeFinalEdit);
    assert.match(readFileSync(nested, "utf8"), /21/);
    writeFileSync(nested, "#define NESTED 20\n");
    assert.equal(preprocessed(await build("restored-after-final-rejection", 43, { env: isolatedEnv, cacheDir: isolatedCache })), 4);
    const beforeRemoval = digest(executable);
    await build("header-removed-after-object-selection", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "link-remove" }, cacheDir: isolatedCache,
        flags: incremental, failure: changedInputs,
    });
    assert.equal(digest(executable), beforeRemoval);
    writeFileSync(nested, "#define NESTED 20\n");

    const backendCache = join(root, "backend-cache");
    const beforeBackend = digest(executable);
    const backendDigest = digest(isolated.backend);
    await build("changed-backend-during-compilation", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "backend-edit" }, cacheDir: backendCache, failure: changedInputs,
    });
    assert.notEqual(digest(isolated.backend), backendDigest);
    assert.equal(digest(executable), beforeBackend);
    assert.deepEqual(readdirSync(join(backendCache, "objects")), []);
    assert.deepEqual(readdirSync(join(backendCache, "native-objects")), []);
    copyFileSync(join(isolated.original, "c2.dll"), isolated.backend);
    assert.equal(digest(isolated.backend), backendDigest);
    const restoredBackend = await build("restored-backend-must-compile", 43, { env: isolatedEnv, cacheDir: backendCache });
    assert.equal(restoredBackend.object_misses, 3);
    const previousTool = digest(isolated.compiler);
    appendFileSync(isolated.compiler, "fixture revision B");
    assert.notEqual(digest(isolated.compiler), previousTool);
    const changedTool = await build("changed-resolved-compiler", 43, { env: isolatedEnv, cacheDir: backendCache });
    assert.equal(changedTool.object_misses, 3);
    assert.equal(preprocessed(await build("warm-changed-resolved-compiler", 43, { env: isolatedEnv, cacheDir: backendCache })), 4);
    await build("clean-changed-resolved-compiler", 43, { env: isolatedEnv, noCache: true });

    const frontendCache = join(root, "frontend-cache");
    const rightCpp = join(root, "native/right/value.cpp");
    writeFileSync(rightCpp, 'extern "C" int right(void) { return 23; }\n');
    writeFileSync(manifest, originalManifest.replace("native/right/value.c", "native/right/value.cpp"));
    await build("cpp-frontend-control", 43, { env: isolatedEnv, cacheDir: frontendCache });
    const warmCpp = await build("warm-cpp-frontend", 43, { env: isolatedEnv, cacheDir: frontendCache });
    assert.equal(warmCpp.object_misses, 0);
    assert.equal(preprocessed(warmCpp), 4);
    const frontendA = readFileSync(isolated.frontend);
    appendFileSync(isolated.frontend, "fixture frontend revision");
    assert.equal((await build("changed-cpp-frontend", 43, { env: isolatedEnv, cacheDir: frontendCache })).object_misses, 3);
    await build("clean-cpp-frontend-control", 43, { env: isolatedEnv, noCache: true });
    writeFileSync(isolated.frontend, frontendA);
    const explicitFrontend = join(root, "explicit-frontend-cache");
    const explicitEnv = { ...isolatedEnv, CC: isolated.compiler };
    const beforeFrontendRace = digest(executable);
    await build("cpp-frontend-edit-during-final-replay", 43, {
        env: { ...explicitEnv, ZEO_TEST_MUTATION: "post-replay-frontend-edit" },
        cacheDir: explicitFrontend, failure: changedInputs,
    });
    assert.notDeepEqual(readFileSync(isolated.frontend), frontendA);
    assert.equal(digest(executable), beforeFrontendRace);
    assert.equal(managedCacheFiles(explicitFrontend).filter(path => /\.(?:obj|proof)$/.test(path)).length, 0);
    writeFileSync(isolated.frontend, frontendA);
    assert.equal((await build("restored-explicit-cpp-frontend", 43, { env: explicitEnv, cacheDir: explicitFrontend })).object_misses, 3);
    writeFileSync(manifest, originalManifest);

    // Size the name so it fits at the original sibling location but exceeds
    // cl's path limit after both private staging directory names are added.
    const stageOverhead = 2 * (".zeo-build-".length + 32) + 3;
    const longStemBytes = 272 - Buffer.byteLength(root) - stageOverhead - ".c".length;
    assert.ok(longStemBytes >= 8 && longStemBytes < 240, "Use a shorter output directory for the long-path controls");
    const stem = "p".repeat(longStemBytes);
    const longSource = join(root, "native/left", stem + ".c");
    const savedLeft = readFileSync(leftSource);
    writeFileSync(longSource, savedLeft);
    writeFileSync(manifest, originalManifest.replace("left_probe.c", stem + ".c"));
    const longSourceCache = join(root, "long-source-cache");
    await build("long-source-replays", 43, { cacheDir: longSourceCache });
    assert.equal(preprocessed(await build("warm-long-source-replays", 43, { cacheDir: longSourceCache })), 6);
    assert.equal(files(join(longSourceCache, "object-closures")).length, 0);
    await build("clean-long-source-control", 43, { noCache: true });
    writeFileSync(manifest, originalManifest);
    writeFileSync(join(root, "native/left", stem + ".h"), "#define NESTED 20\n");
    writeFileSync(local, '#include "' + stem + '.h"\n#define LEFT NESTED\n');
    const longHeaderCache = join(root, "long-header-cache");
    await build("long-nested-header-replays", 43, { cacheDir: longHeaderCache });
    assert.equal(preprocessed(await build("warm-long-nested-header-replays", 43, { cacheDir: longHeaderCache })), 6);
    assert.equal(files(join(longHeaderCache, "object-closures")).length, 0);
    await build("clean-long-nested-header-control", 43, { noCache: true });
    writeFileSync(local, '#include "nested_value.h"\n#define LEFT NESTED\n');

    const slotCache = join(root, "slot-cache");
    await build("incremental-slot-control", 43, { flags: incremental, cacheDir: slotCache });
    const links = join(slotCache, "links");
    const pdbs = readdirSync(links).filter(name => /^slot-.*\.pdb$/.test(name));
    assert.equal(pdbs.length, 1);
    const pdb = join(links, pdbs[0]);
    const slotObjects = files(join(slotCache, "incremental-links")).filter(path => basename(path) === "native_0000.obj");
    assert.equal(slotObjects.length, 1);
    const slotObject = slotObjects[0];
    const oldObject = readFileSync(slotObject);
    const oldPair = [digest(executable), digest(pdb)];
    const unlock = await lockOutput(isolated.helper, executable, timeout);
    try {
        writeFileSync(nested, "#define NESTED 21\n");
        await build("locked-incremental-output", 44, {
            flags: incremental, cacheDir: slotCache, failure: /could not read, stage or publish the native build files/,
        });
        assert.deepEqual([digest(executable), digest(pdb)], oldPair);
    } finally {
        await unlock();
    }
    const unlockPdb = await lockOutput(isolated.helper, pdb, timeout);
    try {
        await build("locked-incremental-pdb", 44, {
            flags: incremental, cacheDir: slotCache, failure: /could not read, stage or publish the native build files/,
        });
        assert.deepEqual([digest(executable), digest(pdb)], oldPair);
    } finally {
        await unlockPdb();
    }
    await build("unlocked-incremental-output", 44, { flags: incremental, cacheDir: slotCache });
    const newObject = digest(slotObject);
    writeFileSync(slotObject, oldObject);
    assert.notEqual(digest(slotObject), newObject);
    await build("rebuild-corrupt-incremental-slot", 44, { flags: incremental, cacheDir: slotCache });
    assert.equal(digest(slotObject), newObject);
    await build("clean-incremental-slot-control", 44, { noCache: true });

    for (const [limit, options] of [
        ["entry", { ZEO_CACHE_MAX_ENTRIES: "1" }],
        ["byte", { ZEO_CACHE_MAX_BYTES: "1" }],
    ] as const) {
        const limited = join(root, "limited-" + limit);
        for (const [i, include] of [env.INCLUDE, toolEnv.INCLUDE].entries()) {
            await build("prune-" + limit + "-" + i, 44, {
                cacheDir: limited, env: { ...env, INCLUDE: include, ...options },
            });
            const records = managedCacheFiles(limited);
            if (limit === "entry") assert.ok(records.length <= 1);
            else assert.ok(records.reduce((size, path) => size + statSync(path).size, 0) <= 1);
        }
    }
    assert.ok(files(join(slotCache, "object-closures")).length > 0);
    const archivedImage = join(root, "archived-slot-output.exe");
    await build("archive-incremental-image", 44, { flags: incremental, cacheDir: slotCache, image: archivedImage });
    const slotPdbs = files(links).filter(path => /^slot-.*\.pdb$/i.test(basename(path)));
    assert.equal(slotPdbs.length, 2);
    const symbols = slotPdbs.map(path => [path, digest(path)] as const);
    const archivedDigest = digest(archivedImage);
    await build("prune-managed-cache-with-published-slots", 44, { cacheDir: slotCache,
        image: join(root, "prune-output.exe"), env: { ...env, ZEO_CACHE_MAX_BYTES: "1", ZEO_CACHE_MAX_ENTRIES: "1" } });
    assert.ok(managedCacheFiles(slotCache).length <= 1);
    assert.ok(managedCacheFiles(slotCache).reduce((size, path) => size + statSync(path).size, 0) <= 1);
    assert.equal(digest(archivedImage), archivedDigest);
    for (const [path, hash] of symbols) assert.ok(existsSync(path) && digest(path) === hash, path);
    return 0;
}

await runCli(import.meta.main, main);

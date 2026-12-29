import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { appendFileSync, copyFileSync, cpSync, existsSync, readFileSync, readdirSync, renameSync, statSync, symlinkSync, truncateSync, unlinkSync, utimesSync, watch, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fixtureRoot, repositoryRoot } from "../../src/shared/paths.ts";
import { capture, readTrace, traceEnvironment, validBuild } from "../../src/build/build_trace.ts";
import { cli, digest, files, integer, newDirectory, runCli, sha256, UsageError } from "../../src/shared/harness.ts";
import { writeMatchPackage, writeMatchRevision } from "../../fixtures/generators/incremental_match.ts";

// These are the managed buckets scanned by the self-hosted cache pruner.
const managedBuckets = ["parsed", "checked", "checked-units", "semantic-state", "semantic-units",
    "source-manifests", "codegen", "generated", "objects", "links", "native-probes", "object-closures",
    "link-closures", "wasm-components", "cpp-import", "cpp-objects", "cpp-source-objects", "native-objects",
    "checked-packs", "generated-packs"];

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

async function inputGuardControl(root: string, msvc: string, timeout: number, env: NodeJS.ProcessEnv) {
    const physical = join(root, "physical");
    newDirectory(physical);
    const alias = join(root, "alias");
    symlinkSync(physical, alias, "junction");
    const image = join(root, "guard.exe");
    const compileLogs = join(root, "compile");
    newDirectory(compileLogs);
    const compile = await capture([msvc, "/nologo", "/std:c17", "/O2", "/Gy", "/Fe" + image,
        join(repositoryRoot, "compiler", "src", "native", "payload_path.c"), join(fixtureRoot, "native-cache", "input_guard.c"),
        "/link", "/OPT:REF", "bcrypt.lib"], compileLogs, timeout, env, root);
    assert.ok(validBuild(compile), readFileSync(compile.stdout, "utf8") + readFileSync(compile.stderr, "utf8"));
    const logs = join(root, "probe");
    newDirectory(logs);
    const unsupported = join(physical, "unsupported.h");
    writeFileSync(unsupported, "static const char stamp[] = __TIMESTAMP__;\n");
    const run = await capture([image, join(physical, "private.h"), join(alias, "private.h"), physical, unsupported], logs, timeout, env, root);
    const stdout = readFileSync(run.stdout, "utf8");
    assert.ok(validBuild(run), stdout + readFileSync(run.stderr, "utf8"));
    assert.match(stdout, /Snapshot edits rejected before and after guard acquisition/);
    assert.match(stdout, /Rejected generated input released its handle for rescanning/);
    assert.match(stdout, /Unsupported tokens preserved earlier observations for replay/);

    for (const kind of ["direct", "dangling", "quoted-dangling"]) {
        const fixture = join(root, kind);
        const [stage, earlier, later, outside] = ["stage", "earlier", "later", "outside"].map(name => join(fixture, name));
        for (const directory of [stage, earlier, later, outside]) newDirectory(directory);
        const sourceA = join(stage, "zeo_a.c");
        const sourceB = join(stage, "zeo_b.c");
        const quoted = kind === "quoted-dangling";
        const wrapperDir = quoted ? join(later, "nested") : later;
        if (quoted) newDirectory(wrapperDir);
        const wrapper = join(wrapperDir, "wrapper.h");
        const selected = join(later, "selected.h");
        const shadow = join(quoted ? wrapperDir : earlier, "selected.h");
        const target = kind === "direct" ? shadow : join(outside, "target.h");
        writeFileSync(sourceA, `#include <${quoted ? "nested/" : ""}wrapper.h>\nint a = VALUE;\n`);
        writeFileSync(sourceB, "#include <selected.h>\nint b = VALUE;\n");
        writeFileSync(wrapper, '#include "selected.h"\n');
        writeFileSync(selected, "#define VALUE 1\n");
        if (kind !== "direct") {
            try {
                symlinkSync(target, shadow, "file");
            } catch (error) {
                if (!(error instanceof Error) || !("code" in error) || (error.code !== "EPERM" && error.code !== "EACCES")) throw error;
                throw new Error(
                    `The native input guard fixture could not create a file symlink (${error.code}). ` +
                    "Enable Windows Developer Mode or run with the Create symbolic links privilege. " +
                    "Rerun with a fresh, writable --output directory on a volume that supports file symlinks.",
                    { cause: error },
                );
            }
        }
        const preprocess = (path: string) => {
            const result = spawnSync(msvc, ["/nologo", "/EP", "/I" + earlier, "/I" + later, "/Tc" + path],
                { cwd: stage, env, encoding: "utf8", timeout: timeout * 1000, windowsHide: true });
            assert.equal(result.status, 0, result.stderr);
            return result.stdout;
        };
        const initialA = preprocess(sourceA);
        assert.match(initialA, /int a = 1/);
        assert.match(preprocess(sourceB), /int b = 1/);
        const guardLogs = join(fixture, "guard");
        newDirectory(guardLogs);
        const observed = await capture([image, kind, stage, earlier, later, target, sourceA, wrapper, selected, sourceB],
            guardLogs, timeout, env, fixture);
        if (quoted) assert.match(preprocess(sourceA), /int a = 2/);
        else assert.equal(preprocess(sourceA), initialA);
        assert.match(preprocess(sourceB), quoted ? /int b = 1/ : /int b = 2/);
        assert.ok(validBuild(observed), readFileSync(observed.stderr, "utf8"));
    }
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

async function cachedLinkPublication(root: string, compiler: string, msvc: string, timeout: number, env: NodeJS.ProcessEnv) {
    newDirectory(root);
    const { helper } = await isolatedTools(root, msvc, timeout, env);
    for (const mode of ["shared", "run", "delayed"] as const) {
        const fixture = join(root, mode);
        newDirectory(join(fixture, "src"));
        const shared = mode === "shared";
        const command = mode === "run" ? "run" : "build";
        const manifest = join(fixture, "package.toml");
        const source = join(fixture, "src", "main.zeo");
        const output = join(fixture, shared ? "program.dll" : "program.exe");
        const library = join(fixture, "program.lib");
        const cache = join(fixture, "cache");
        const consumer = join(fixture, "consumer.exe");
        writeFileSync(manifest, [
            "manifest-version = 1", "[package]", 'name = "link-publication"', 'version = "0.1.0"',
            'source-root = "src"', "[targets.fixture]",
            'kind = "' + (shared ? "shared-library" : "executable") + '"', 'root-module = ""', "",
        ].join("\n"));
        const writeSource = (value: number) => writeFileSync(source,
            'fn value() -> i32 { return ' + value + '; }\n' +
            (shared ? 'export C fn answer()' : 'fn main()') + ' -> i32 { return value(); }\n');
        const build = async (name: string, destination = output, clean = false) => {
            console.error("Cached link publication " + mode + " " + name);
            const logs = join(fixture, name);
            newDirectory(logs);
            const args = [compiler, command, manifest, "--target", "fixture", "--runtime-root", repositoryRoot,
                "--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system",
                ...(clean ? ["--no-cache"] : ["--cache-dir", cache]), "-o", destination, "--timings"];
            const result = await capture(args, logs, timeout, env, fixture);
            assert(!result.timedOut && !result.interrupted && !result.launchError, result.stderr);
            const trace = await readTrace(result.stderr);
            const stderr = readFileSync(result.stderr, "utf8");
            writeFileSync(join(logs, "receipt.json"), JSON.stringify({ args, result, trace }, null, 2));
            return { result, trace, stderr };
        };
        const checkBuild = async (name: string, value: number, counts: number[], destination = output, clean = false) => {
            const { result, trace, stderr } = await build(name, destination, clean);
            assert.equal(result.exit, command === "run" ? value : 0, stderr);
            if (command === "run") {
                // Run reports the program exit status and emits timings without a build trace.
                const line = stderr.split(/\r?\n/).find(line => line.startsWith('{"kind":"zeo.timings.v1"'));
                assert(line, stderr);
                const work = JSON.parse(line).counts;
                assert.deepEqual([work.objects_reused ?? 0, work.objects_compiled ?? 0,
                    work.reused_links ?? 0, work.links], counts, stderr);
                return;
            }
            assert(trace, stderr);
            assert.deepEqual([trace.object_hits, trace.object_misses, trace.link_hits, trace.link_misses], counts, stderr);
        };
        const run = async (name: string, expected: number, program = shared ? consumer : output) => {
            const logs = join(fixture, name);
            newDirectory(logs);
            const result = await capture([program], logs, timeout, env, fixture);
            assert(!result.timedOut && !result.interrupted && !result.launchError, result.stderr);
            assert.equal(result.exit, expected, result.stderr);
        };
        const entryFor = (image: string) => {
            const meta = files(join(cache, "links")).find(path => path.endsWith(".meta") &&
                readFileSync(path, "utf8").split(/\r?\n/)[1] === digest(image));
            assert(meta, "Expected a link record for " + image);
            return meta.slice(0, -".meta".length);
        };
        writeSource(42);
        await checkBuild("cold", 42, [0, 1, 0, 1]);
        const selected = entryFor(output);
        const image = selected + ".img";
        const importFile = selected + ".implib";
        const cachePdb = selected + ".pdb";
        const selectedImage = digest(output);
        if (shared) {
            const consumerSource = join(fixture, "consumer.c");
            writeFileSync(consumerSource, "__declspec(dllimport) int answer(void);\nint main(void) { return answer(); }\n");
            const logs = join(fixture, "compile-consumer");
            newDirectory(logs);
            const linked = await capture([msvc, "/nologo", "/Fe" + consumer, consumerSource, library], logs, timeout, env, fixture);
            assert.ok(validBuild(linked), readFileSync(linked.stderr, "utf8"));
        }
        if (mode === "delayed") utimesSync(output, 1_700_000_000, 1_700_000_000);
        const coldMtime = statSync(output).mtimeMs;
        await checkBuild("warm", 42, [1, 0, 1, 0]);
        assert.equal(digest(output), selectedImage);
        if (mode === "delayed") assert.equal(statSync(output).mtimeMs, coldMtime);
        if (shared) assert.equal(digest(library), digest(importFile));
        await run("run-warm", 42);

        writeSource(43);
        await checkBuild("private-edit", 43, [0, 1, 0, 1]);
        await run("run-private-edit", 43);
        const clean = join(fixture, "clean");
        newDirectory(clean);
        const cleanImage = join(clean, basename(output));
        await checkBuild("clean-edit", 43, [0, 1, 0, 1], cleanImage, true);
        if (shared) copyFileSync(consumer, join(clean, basename(consumer)));
        await run("run-clean-edit", 43, shared ? join(clean, basename(consumer)) : cleanImage);
        const previousPdb = entryFor(output) + ".pdb";
        const published = shared ? [output, library] : [output];
        for (const path of published) utimesSync(path, 1_700_000_000, 1_700_000_000);
        const prior = [...published, previousPdb].map(path => ({ path, digest: digest(path), mtime: statSync(path).mtimeMs }));
        writeSource(42);

        // Each trigger is opened after the selected artifact has passed validation.
        const [trigger, target] = shared ? [importFile, image] : mode === "run" ? [image, cachePdb] : [output, image];
        const original = readFileSync(target);
        const replacement = join(fixture, "replacement");
        writeFileSync(replacement, Buffer.concat([original, Buffer.from("replacement\n")]));
        const replacementDigest = digest(replacement);
        const editor = spawn(helper, ["--replace-link-file-on-open", trigger, target, replacement], {
            windowsHide: true, stdio: ["ignore", "pipe", "inherit"],
        });
        const exited = once(editor, "exit");
        try {
            const [ready] = await Promise.race([once(editor.stdout, "data"), exited.then(([exit]) => {
                throw new Error("Link replacement fixture exited before readiness (" + exit + ")");
            })]);
            assert.equal(String(ready).trim(), "watching image");
            const rejected = await build("concurrent-replacement");
            assert.deepEqual(await exited, [0, null]);
            const stagedSource = digest(target);
            const outputs = prior.map(before => ({
                before, after: { path: before.path, digest: digest(before.path), mtime: statSync(before.path).mtimeMs },
            }));
            writeFileSync(join(fixture, "concurrent-replacement", "swap.json"), JSON.stringify({
                trigger, target, replacementDigest, stagedSource, outputs,
            }, null, 2));
            assert.equal(stagedSource, replacementDigest);
            assert.equal(rejected.result.exit, 1, rejected.result.stderr);
            assert.match(rejected.stderr, /native C inputs changed during the build/);
            if (command !== "run") assert.equal(rejected.trace?.success, false);
            for (const { before, after } of outputs) assert.deepEqual(after, before, before.path);
            await run("run-preserved-output", 43);
        } finally {
            if (editor.exitCode === null && editor.signalCode === null) {
                editor.kill();
                await exited;
            }
            writeFileSync(target, original);
        }
        await checkBuild("restored", 42, [1, 0, 1, 0]);
        assert.equal(digest(output), selectedImage);
        await run("run-restored", 42);
        if (shared) {
            const meta = selected + ".meta";
            const fields = readFileSync(meta, "utf8").split(/\r?\n/);
            assert.equal(fields[6], digest(importFile));
            writeFileSync(meta, fields.slice(0, 6).join("\n") + "\n");
            await checkBuild("legacy-shared-record", 42, [1, 0, 0, 1]);
            assert.equal(readFileSync(meta, "utf8").split(/\r?\n/)[6], digest(importFile));
            writeFileSync(importFile, "invalid import library\n");
            await checkBuild("corrupt-import-library", 42, [1, 0, 0, 1]);
            assert.equal(digest(library), digest(importFile));
            assert.notEqual(digest(library), sha256(Buffer.from("invalid import library\n")));
            await run("run-relinked", 42);
        }
    }
}

async function generatedCompileRefill(root: string, compiler: string, msvc: string, timeout: number, env: NodeJS.ProcessEnv) {
    const fixture = join(root, "fixture");
    newDirectory(fixture);
    const manifest = writeMatchPackage(fixture);
    const tools = await isolatedTools(root, msvc, timeout, env);
    const image = join(root, "app.exe");
    const cache = join(root, "cache");
    async function build(name: string, target: string, store: string, mutation?: string, expected = 0) {
        const log = join(root, name);
        newDirectory(log);
        const result = await capture([compiler, "build", manifest, "--target", "fixture", "--profile", "iteration",
            "--runtime-checks", "on", "--linker", "system", "--float-mode", "strict", "--runtime-root", repositoryRoot,
            "--cache-dir", store, "-o", target], log, timeout, {
            ...tools.env, ZEO_NATIVE_JOBS: "2",
            ...(mutation ? {
                ZEO_TEST_MUTATION: mutation, ZEO_TEST_GENERATED_TICK: join(log, "compilation-started"),
                ZEO_TEST_GENERATED_READY: join(log, "peer-observed"),
            } : {}),
        }, root);
        assert.equal(result.exit, expected, result.stderr);
        assert.ok(!result.timedOut && !result.interrupted && !result.launchError, result.stderr);
        const trace = await readTrace(result.stderr);
        assert.ok(trace?.complete, result.stderr);
        return { log, trace, diagnostics: readFileSync(result.stderr, "utf8") };
    }
    async function verifyImage(target: string, code: number, log: string) {
        const run = join(log, "run");
        newDirectory(run);
        const result = await capture([target], run, timeout, env, root);
        assert.equal(result.exit, code, result.stderr);
        assert.ok(!result.timedOut && !result.interrupted && !result.launchError, result.stderr);
    }
    const cold = await build("cold", image, cache, "generated-refill");
    assert.ok(existsSync(join(cold.log, "compilation-started")));
    assert.equal(cold.trace.object_misses, 9);
    assert.equal(cold.trace.peak_native_compiles_in_flight, 2);
    assert.equal(cold.trace.phases.compile_c.child_samples, 9);
    await verifyImage(image, 42, cold.log);
    const warm = await build("warm", image, cache);
    assert.deepEqual([warm.trace.object_misses, warm.trace.object_hits, warm.trace.link_hits], [0, 9, 1]);
    await verifyImage(image, 42, warm.log);

    const preserved = digest(image);
    for (const failure of ["ordered", "staging"]) {
        const failedCache = join(root, `${failure}-cache`);
        const failed = await build(`${failure}-failure`, image, failedCache, `generated-${failure}-failure`, 1);
        assert.ok(existsSync(join(failed.log, "peer-observed")));
        assert.equal(failed.diagnostics.match(/^FIRST_GENERATED_COMPILE_ERROR\r?$/gm)?.length, 1, failed.diagnostics);
        assert.doesNotMatch(failed.diagnostics, /SECOND_GENERATED_COMPILE_ERROR/);
        assert.match(failed.diagnostics, /error: native C compilation failed/);
        assert.doesNotMatch(failed.diagnostics, /could not read, stage or publish/);
        assert.equal(failed.trace.object_misses, 2);
        assert.equal(failed.trace.native_compiles_cancelled, 0);
        assert.equal(failed.trace.link_misses, 0);
        assert.equal(files(join(failedCache, "objects")).length, 0);
        assert.equal(digest(image), preserved);
        await verifyImage(image, 42, failed.log);
    }

    writeMatchRevision(fixture, "private");
    const edit = await build("private-edit", image, cache);
    assert.deepEqual([edit.trace.object_misses, edit.trace.object_hits, edit.trace.link_misses], [1, 8, 1]);
    const clean = join(root, "clean.exe");
    const oracle = await build("oracle", clean, join(root, "clean-cache"), "reject-generated-batches");
    assert.equal(oracle.trace.object_misses, 9);
    assert.ok((oracle.trace.msvc_generated_preprocesses ?? 0) > 9, oracle.diagnostics);
    await verifyImage(image, 43, edit.log);
    await verifyImage(clean, 43, oracle.log);
    assert.ok(!readdirSync(root).some(path => path.startsWith(".zeo-build-")));
}

async function generatedBatchReplay(root: string, compiler: string, timeout: number, env: NodeJS.ProcessEnv, generatedUnits: number) {
    const source = join(root, "src");
    const native = join(root, "native");
    newDirectory(source);
    newDirectory(native);
    const manifest = join(root, "package.toml");
    writeFileSync(manifest, `manifest-version = 1
common-sources = ["native/left.c", "native/right.c"]
[package]
name = "generated-batch-replay"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = ""
`);
    for (const side of ["left", "right"]) {
        writeFileSync(join(native, `${side}.c`), `#include <stdint.h>\nint native_${side}(void) { return 0; }\n`);
    }
    for (let i = 0; i < generatedUnits - 1; ++i) {
        const id = String(i).padStart(4, "0");
        writeFileSync(join(source, `value_${id}.zeo`), `pub fn value_${id}() -> i32 { return ${i === 0 ? 42 : 0}; }\n`);
    }
    const main = join(source, "main.zeo");
    function writeEntry(callee: string) {
        writeFileSync(main, `extern C fn native_left() -> i32;
extern C fn native_right() -> i32;
fn main() -> i32 {
    unsafe { return value_0000() + ${callee}() + native_left() + native_right(); }
}
`);
    }
    async function build(name: string, image: string, cache: string, expected: number) {
        const log = join(root, name);
        newDirectory(log);
        const result = await capture([compiler, "build", manifest, "--target", "fixture", "--profile", "iteration",
            "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system", "--runtime-root", repositoryRoot,
            "--cache-dir", cache, "-o", image], log, timeout, env, root);
        assert.ok(validBuild(result), result.stderr);
        const trace = await readTrace(result.stderr);
        assert.ok(trace?.success && trace.complete, result.stderr);
        const runLog = join(log, "run");
        newDirectory(runLog);
        const run = await capture([image], runLog, timeout, env, root);
        assert.ok(!run.timedOut && !run.interrupted && !run.launchError, run.stderr);
        assert.equal(run.exit, expected, run.stderr);
        return trace;
    }

    writeEntry("value_0060");
    const image = join(root, "app.exe");
    const cache = join(root, "cache");
    const objectCount = generatedUnits + 2;
    const cold = await build("cold", image, cache, 42);
    assert.equal(cold.object_misses, objectCount);
    const warm = await build("warm", image, cache, 42);
    assert.deepEqual([warm.object_misses, warm.object_hits, warm.link_hits], [0, objectCount, 1]);
    assert.deepEqual([warm.msvc_generated_proof_hits, warm.msvc_generated_preprocesses], [generatedUnits, 0]);

    // The declaration and its caller make two consecutive batches replay.
    writeFileSync(join(source, "value_0060.zeo"), "pub fn renamed_value() -> i32 { return 1; }\n");
    writeEntry("renamed_value");
    const edit = await build("public-rename", image, cache, 43);
    assert.deepEqual([edit.object_misses, edit.object_hits, edit.link_misses], [2, objectCount - 2, 1]);
    assert.deepEqual([edit.msvc_generated_proof_hits, edit.msvc_generated_preprocesses], [generatedUnits - 96, 5]);
    const clean = await build("clean-rename", join(root, "clean.exe"), join(root, "clean-cache"), 43);
    assert.equal(clean.object_misses, objectCount);
}

async function verifyGeneratedCompiles(root: string, compiler: string, msvc: string, timeout: number, env: NodeJS.ProcessEnv) {
    await generatedCompileRefill(join(root, "generated-compile"), compiler, msvc, timeout, env);
    for (const units of [96, 145]) {
        await generatedBatchReplay(join(root, `generated-batch-replay-${units}`), compiler, timeout, env, units);
    }
}

async function main(): Promise<number> {
    const config = cli("tests/compiler/native_cache_test.ts --compiler PATH --output DIR [--timeout SECONDS] " +
        "[--native-replay-only | --native-replay-lld | --generated-compile-only | --small-generated-only | --clang-generated-only | --link-publication-only | --staged-libraries-only | --input-guard-only | --link-guard-only [--link-transcript PATH]]", {
        compiler: { type: "string" }, output: { type: "string" }, timeout: { type: "string", default: "60" },
        "staged-libraries-only": { type: "boolean" },
        "link-publication-only": { type: "boolean" },
        "input-guard-only": { type: "boolean" },
        "link-guard-only": { type: "boolean" },
        "small-generated-only": { type: "boolean" },
        "clang-generated-only": { type: "boolean" },
        "generated-compile-only": { type: "boolean" },
        "native-replay-only": { type: "boolean" },
        "native-replay-lld": { type: "boolean" },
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
    if (config.flags.has("generated-compile-only")) {
        await verifyGeneratedCompiles(root, compiler, msvc, timeout, env);
        return 0;
    }
    if (config.flags.has("link-publication-only")) {
        await cachedLinkPublication(join(root, "link-publication"), compiler, msvc, timeout, env);
        return 0;
    }
    if (config.flags.has("input-guard-only")) {
        await inputGuardControl(join(root, "input-guard"), msvc, timeout, env);
        return 0;
    }
    const smallGeneratedOnly = config.flags.has("small-generated-only");
    const clangGeneratedOnly = config.flags.has("clang-generated-only");
    const replayLld = config.flags.has("native-replay-lld");
    const nativeReplayOnly = config.flags.has("native-replay-only") || replayLld;
    if (!smallGeneratedOnly && !clangGeneratedOnly && !nativeReplayOnly) {
        const transcript = config.values["link-transcript"];
        await linkGuardControl(join(root, "link-guard"), msvc, timeout, env, transcript ? resolve(transcript) : undefined);
        if (config.flags.has("link-guard-only")) return 0;
        await inputGuardControl(join(root, "input-guard"), msvc, timeout, env);
        await stagedLibraries(join(root, "staged-libraries"), compiler, msvc, timeout, env);
        if (config.flags.has("staged-libraries-only")) return 0;
        await cachedLinkPublication(join(root, "link-publication"), compiler, msvc, timeout, env);
        await verifyGeneratedCompiles(root, compiler, msvc, timeout, env);
    }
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
    const rightSource = join(root, "native/right/value.c");
    writeFileSync(leftSource, '#include "local_value.h"\nint left(void) { return LEFT; }\n');
    writeFileSync(local, '#include "nested_value.h"\n#define LEFT NESTED\n');
    writeFileSync(nested, "#define NESTED 20\n");
    writeFileSync(rightSource,
        '#define HEADER "search_value.h"\n#include HEADER\nint right(void) { return RIGHT; }\n');
    writeFileSync(join(root, "native/include/search_value.h"), "#define RIGHT 22\n");

    const cache = join(root, "cache");
    const executable = join(root, "program.exe");
    const build = async (label: string, expected: number, options: {
        flags?: string[]; env?: NodeJS.ProcessEnv; noCache?: boolean; cacheDir?: string | null; failure?: RegExp; image?: string;
        manifestPath?: string; runtimeRoot?: string; linker?: "system" | "lld";
    } = {}) => {
        console.error("Native cache regression " + label);
        const directory = join(root, label);
        newDirectory(directory);
        const image = options.image ?? (options.noCache ? join(directory, "clean.exe") : executable);
        const result = await capture([compiler, "build", options.manifestPath ?? manifest, "--target", "fixture",
            "--profile", "iteration", "--linker", options.linker ?? "system",
            "--runtime-root", options.runtimeRoot ?? runtime,
            ...(options.noCache ? ["--no-cache"] : options.cacheDir === null ? [] : ["--cache-dir", options.cacheDir ?? cache]),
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
    const preprocessed = (trace: Awaited<ReturnType<typeof build>>) =>
        trace.phases.preprocess.child_samples + trace.phases.preprocess.child_missing;
    const nativePreprocessed = (trace: Awaited<ReturnType<typeof build>>) =>
        preprocessed(trace) - (trace.msvc_generated_preprocesses ?? 0);
    const linked = (trace: Awaited<ReturnType<typeof build>>) => [trace.link_hits, trace.link_misses];
    const changedInputs = /native C inputs changed during the build/;
    const generatedProofs = (directory: string) => files(join(directory, "object-closures"))
        .filter(path => basename(path).startsWith("msvc-generated-"));
    const sourceProofs = (directory: string) => files(join(directory, "object-closures"))
        .filter(path => /^msvc-[a-f0-9]{64}\.proof$/.test(basename(path)));

    if (clangGeneratedOnly) {
        const found = spawnSync("where.exe", ["clang-cl.exe"], { encoding: "utf8", windowsHide: true });
        assert.equal(found.status, 0, "Put clang-cl.exe on PATH for this check");
        const clang = found.stdout.split(/\r?\n/)[0];
        const fixture = join(root, "clang");
        const source = join(fixture, "src");
        const runtimeRoot = join(fixture, "runtime");
        const early = join(runtimeRoot, "compiler/src/native");
        const late = join(runtimeRoot, "src/codegen/runtime");
        const manifestPath = join(fixture, "package.toml");
        const image = join(fixture, "program.exe");
        const cacheDir = join(fixture, "cache");
        const headerName = "clang_cache_value.h";
        const header = join(late, headerName);
        const shadow = join(early, headerName);
        newDirectory(source);
        for (const directory of ["compiler/src/native", "src/codegen/runtime"]) {
            cpSync(join(runtime, directory), join(runtimeRoot, directory), { recursive: true });
        }
        appendFileSync(join(early, "bootstrap_runtime.h"), '\n#include "' + headerName + '"\n');
        const headerText = (value: number) => `static inline int32_t clang_cache_value(void) { return ${value}; }\n`;
        writeFileSync(header, headerText(0));
        writeFileSync(manifestPath, `manifest-version = 1
[package]
name = "clang-cache"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = ""
`);
        writeFileSync(join(source, "main.zeo"), `extern C fn clang_cache_value() -> i32;
fn main() -> i32 { unsafe { return answer() + adjustment() + clang_cache_value(); } }
`);
        const answer = (value: number) => writeFileSync(join(source, "answer.zeo"),
            `private fn value() -> i32 { return ${value}; }
pub fn answer() -> i32 { return value(); }
`);
        answer(42);
        writeFileSync(join(source, "adjustment.zeo"), "pub fn adjustment() -> i32 { return 0; }\n");
        const tools = await isolatedTools(fixture, msvc, timeout, env);
        const options = { manifestPath, runtimeRoot, cacheDir, image,
            flags: ["--runtime-checks", "on", "--float-mode", "strict"],
            env: { ...tools.env, CC: "clang-cl.exe" } };
        const proofs = () => files(join(cacheDir, "object-closures"))
            .filter(path => /^clang-cl-generated-[a-f0-9]{64}\.proof$/.test(basename(path)));
        const counts = (trace: Awaited<ReturnType<typeof build>>) => [trace.msvc_generated_proof_hits ?? 0,
            trace.msvc_generated_preprocesses ?? 0, trace.object_hits, trace.object_misses];
        const lockedLink = async (name: string, result: number) => {
            const marker = join(fixture, name + ".txt");
            const trace = await build(name, result, { ...options,
                env: { ...options.env, ZEO_TEST_MUTATION: "clang-link-object-locks", ZEO_TEST_HEADER: marker } });
            assert.equal(readFileSync(marker, "utf8"), "OOO");
            return trace;
        };
        const lockedRelink = async (name: string, result: number) => {
            const previous = digest(image);
            const cachedLink = files(join(cacheDir, "links")).find(path => path.endsWith(".img") && digest(path) === previous);
            assert.ok(cachedLink);
            renameSync(cachedLink, cachedLink + ".held");
            try {
                const trace = await lockedLink(name, result);
                assert.deepEqual(linked(trace), [0, 1]);
                return trace;
            } finally {
                if (existsSync(cachedLink)) unlinkSync(cachedLink + ".held");
                else renameSync(cachedLink + ".held", cachedLink);
            }
        };
        const cold = await lockedLink("clang-cold", 42);
        assert.equal(cold.object_misses, 3);
        assert.equal(cold.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(cold.msvc_generated_preprocesses, 4);
        assert.equal(preprocessed(cold), 4);
        const [record] = proofs();
        assert.ok(record, "the cold build must publish a clang-cl proof");
        const warm = async (name: string, value: number, settings = options, expectedImage = digest(image)) => {
            const trace = await build(name, value, settings);
            assert.deepEqual(counts(trace), [3, 0, 3, 0]);
            assert.deepEqual(linked(trace), [1, 0]);
            assert.equal(digest(image), expectedImage);
        };
        await warm("clang-first-unchanged", 42);
        await warm("clang-steady", 42);
        const refreshed = await lockedRelink("clang-locked-restored-objects", 42);
        assert.deepEqual(counts(refreshed), [3, 0, 3, 0]);
        answer(43);
        const edit = await build("clang-private-edit", 43, options);
        assert.deepEqual(counts(edit), [2, 1, 2, 1]);
        const clean = async (name: string, value: number, settings = options) => {
            const cleanImage = join(fixture, "clean.exe");
            await build(name, value, { ...settings, noCache: true, image: cleanImage });
        };
        await clean("clang-edit-clean", 43);

        const beforeRawRace = digest(image);
        for (const cold of [true, false]) {
            let replaced = false;
            const stageWatcher = watch(fixture, { recursive: true }, (_, name) => {
                if (replaced || !name || !/^\.zeo-build-[^\\/]+[\\/]clang-proof\.i$/i.test(name)) return;
                const stage = dirname(join(fixture, name));
                for (const unit of readdirSync(stage).filter(file => file.endsWith(".c"))) {
                    const path = join(stage, unit);
                    const text = readFileSync(path, "utf8");
                    if (!text.includes("UINT64_C(43)")) continue;
                    writeFileSync(path, text.replace("UINT64_C(43)", "UINT64_C(99)") +
                        "\n#if 0\n#include UNOBSERVED_HEADER\n#endif\n");
                    replaced = true;
                    break;
                }
            });
            try {
                await build(cold ? "clang-raw-cold-replacement" : "clang-raw-warm-replacement", 43,
                    { ...options, cacheDir: cold ? join(fixture, "raw-cold-cache") : cacheDir, failure: changedInputs });
                assert.ok(replaced, "the staged source must be replaced during Clang plan discovery");
                assert.equal(digest(image), beforeRawRace);
            } finally {
                stageWatcher.close();
            }
        }

        appendFileSync(record, "corrupt\n");
        const corrupt = await lockedRelink("clang-corrupt-proof", 43);
        assert.equal(corrupt.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(corrupt.object_hits, 3);
        await warm("clang-repaired-proof", 43);
        const sidecars = files(join(cacheDir, "objects")).filter(path => path.endsWith(".sha256"));
        assert.ok(sidecars.length >= 3);
        for (const path of sidecars) unlinkSync(path);
        const repair = await build("clang-corrupt-objects", 43, options);
        assert.equal(repair.object_misses, 3);
        await warm("clang-repaired-objects", 43);

        const strictImage = digest(image);
        const fast = { ...options, flags: ["--runtime-checks", "on", "--float-mode", "fast"] };
        assert.equal((await build("clang-flags", 43, fast)).msvc_generated_proof_hits ?? 0, 0);
        await clean("clang-flags-clean", 43, fast);
        await warm("clang-flags-warm", 43, fast);
        await warm("clang-strict-restored", 43, options, strictImage);

        writeFileSync(header, headerText(1));
        assert.equal((await build("clang-header-edit", 44, options)).msvc_generated_proof_hits ?? 0, 0);
        await clean("clang-header-clean", 44);
        await warm("clang-header-warm", 44);

        const prior = digest(image);
        const cached = files(join(cacheDir, "links")).find(path => path.endsWith(".img") && digest(path) === prior);
        assert.ok(cached);
        renameSync(cached, cached + ".held");
        try {
            const race = await build("clang-shadow-during-link", 44, { ...options, failure: changedInputs,
                env: { ...options.env, ZEO_TEST_MUTATION: "link-edit", ZEO_TEST_HEADER: shadow } });
            assert.equal(race.msvc_generated_proof_hits, 3);
            assert.deepEqual(linked(race), [0, 1]);
            assert.ok(existsSync(shadow));
            assert.equal(digest(image), prior);
        } finally {
            renameSync(cached + ".held", cached);
        }
        writeFileSync(shadow, headerText(2));
        assert.equal((await build("clang-shadow", 45, options)).msvc_generated_proof_hits ?? 0, 0);
        await clean("clang-shadow-clean", 45);
        await warm("clang-shadow-warm", 45);

        const pragmaDependency = join(early, "clang_pragma_dependency.h");
        writeFileSync(pragmaDependency, "/* Required by the pragma. */\n");
        writeFileSync(shadow, '#pragma GCC dependency "clang_pragma_dependency.h"\n' + headerText(2));
        for (const label of ["clang-pragma-cold", "clang-pragma-warm"]) {
            const trace = await build(label, 45, options);
            assert.equal(trace.msvc_generated_proof_hits ?? 0, 0);
            assert.ok(preprocessed(trace) > 0);
        }
        unlinkSync(pragmaDependency);
        const beforePragmaMissing = digest(image);
        for (const noCache of [false, true]) {
            await build(noCache ? "clang-pragma-missing-clean" : "clang-pragma-missing", 45,
                { ...options, noCache, failure: /clang_pragma_dependency\.h.*file not found/ });
            assert.equal(digest(image), beforePragmaMissing);
        }

        const extraIncludes = join(fixture, "extra-includes");
        newDirectory(extraIncludes);
        writeFileSync(shadow, `#if __has_include(<clang_option.h>)
${headerText(4)}#else
${headerText(2)}#endif
`);
        const extra = { ...options, env: { ...options.env, CPATH: extraIncludes } };
        await build("clang-absent-probe", 45, extra);
        await warm("clang-absent-probe-warm", 45, extra);
        writeFileSync(join(extraIncludes, "clang_option.h"), "/* Presence only. */\n");
        assert.equal((await build("clang-appeared-probe", 47, extra)).msvc_generated_proof_hits ?? 0, 0);
        await clean("clang-appeared-probe-clean", 47, extra);
        await warm("clang-appeared-probe-warm", 47, extra);
        const probeFile = join(extraIncludes, "clang_option.h");
        unlinkSync(probeFile);
        const probes = [
            ["wrapped", `#define ZEO_PROBE(x) x
#define ZEO_PROBE_FILE clang_option
#if ZEO_PROBE(__has_include(<ZEO_PROBE_FILE.h>))`],
            ["indirect", `#define ZEO_PROBE(x) x
#define ZEO_INDIRECT ZEO_PROBE
#define ZEO_PROBE_FILE clang_option
#if ZEO_INDIRECT(__has_include(<ZEO_PROBE_FILE.h>))`],
            ["pasted", `#define ZEO_GLUE_IMPL(a, b) a ## b
#define ZEO_GLUE(a, b) ZEO_GLUE_IMPL(a, b)
#if ZEO_GLUE(__has_, include)(<clang_option.h>)`],
        ];
        for (const [kind, condition] of probes) {
            writeFileSync(shadow, condition + "\n" + headerText(4) + "#else\n" + headerText(2) + "#endif\n");
            const absent = await build(`clang-${kind}-probe-absent`, 45, extra);
            assert.equal(absent.msvc_generated_proof_hits ?? 0, 0);
            writeFileSync(probeFile, "/* Presence only. */\n");
            const present = await build(`clang-${kind}-probe-appeared`, 47, extra);
            assert.equal(present.msvc_generated_proof_hits ?? 0, 0);
            await clean(`clang-${kind}-probe-appeared-clean`, 47, extra);
            unlinkSync(probeFile);
            const removed = await build(`clang-${kind}-probe-removed`, 45, extra);
            assert.equal(removed.msvc_generated_proof_hits ?? 0, 0);
            await clean(`clang-${kind}-probe-removed-clean`, 45, extra);
        }

        const bootstrap = join(early, "bootstrap_runtime.h");
        const bootstrapText = readFileSync(bootstrap, "utf8");
        writeFileSync(bootstrap, bootstrapText.replace('#include "' + headerName + '"',
            '#include <clang_next_probe.h>\n#include "' + headerName + '"'));
        const nextRoot = join(fixture, "next-includes");
        newDirectory(nextRoot);
        const nextHeader = join(nextRoot, "clang_next_probe.h");
        writeFileSync(join(extraIncludes, "clang_next_probe.h"), `#if __has_include_next(<clang_next_probe.h>)
#include_next <clang_next_probe.h>
#else
#define CLANG_NEXT_VALUE 2
#endif
`);
        writeFileSync(shadow, headerText(0).replace("return 0", "return CLANG_NEXT_VALUE"));
        const next = { ...options, env: { ...options.env, CPATH: extraIncludes + ";" + nextRoot } };
        await build("clang-include-next-absent", 45, next);
        await warm("clang-include-next-absent-warm", 45, next);
        writeFileSync(nextHeader, "#define CLANG_NEXT_VALUE 4\n");
        assert.equal((await build("clang-include-next-appeared", 47, next)).msvc_generated_proof_hits ?? 0, 0);
        await clean("clang-include-next-appeared-clean", 47, next);
        await warm("clang-include-next-appeared-warm", 47, next);
        unlinkSync(nextHeader);
        assert.equal((await build("clang-include-next-removed", 45, next)).msvc_generated_proof_hits ?? 0, 0);
        await clean("clang-include-next-removed-clean", 45, next);
        writeFileSync(bootstrap, bootstrapText);

        unlinkSync(shadow);
        unlinkSync(header);
        const beforeMissing = digest(image);
        const missing = new RegExp("fatal error.*" + headerName + ".*file not found");
        for (const noCache of [false, true]) {
            const label = noCache ? "clang-missing-clean" : "clang-missing";
            await build(label, 45, { ...options, noCache, failure: missing });
            assert.equal(digest(image), beforeMissing);
        }
        writeFileSync(header, headerText(3));
        const override = { ...options, env: { ...options.env, CCC_OVERRIDE_OPTIONS: "#" } };
        const fallback = await build("clang-ambient-fallback", 46, override);
        assert.deepEqual(counts(fallback).slice(0, 2), [0, 6]);
        await clean("clang-fallback-clean", 46, override);

        writeFileSync(header, `static inline int32_t clang_cache_value(void) {
    struct { char lead; int value; } pair;
    return (int32_t)sizeof(pair);
}
`);
        await build("clang-unverified-default-packing", 51, override);
        const packed = { ...options, env: { ...options.env, CCC_OVERRIDE_OPTIONS: "# +/Zp1" } };
        const otherPacking = await build("clang-unverified-packed", 48, packed);
        assert.equal(otherPacking.object_hits, 0);
        assert.deepEqual(linked(otherPacking), [0, 1]);
        await clean("clang-unverified-packed-clean", 48, packed);
        writeFileSync(header, headerText(3));

        const fallbackDriver = join(dirname(tools.compiler), "clang-cl.exe");
        copyFileSync(tools.helper, fallbackDriver);
        const locks = join(fixture, "clang-fallback-locks.txt");
        const guardedFallback = await build("clang-fallback-transcript-locks", 46, {
            ...options, env: { ...options.env, CC: fallbackDriver, ZEO_TEST_REAL_CL: clang, ZEO_NATIVE_JOBS: "1",
                ZEO_TEST_MUTATION: "clang-fallback-locks", ZEO_TEST_HEADER: locks },
        });
        assert.deepEqual(counts(guardedFallback), [0, 6, 0, 3]);
        assert.equal(readFileSync(locks, "utf8"), "PCPCPCPPP");

        const resource = spawnSync(clang, ["-print-resource-dir"], { encoding: "utf8", windowsHide: true });
        assert.equal(resource.status, 0, resource.stderr);
        const llvm = join(fixture, "llvm");
        const otherClang = join(llvm, "bin", "clang-cl.exe");
        newDirectory(dirname(otherClang));
        copyFileSync(clang, otherClang);
        const resourceDir = resource.stdout.trim();
        cpSync(resourceDir, join(llvm, "lib", "clang", basename(resourceDir)), { recursive: true });
        const other = { ...options, env: { ...options.env, CC: otherClang } };
        await build("clang-relocated", 46, other);
        await warm("clang-relocated-warm", 46, other);
        appendFileSync(otherClang, "\0clang-cache-test");
        const different = await build("clang-image-changed", 46, other);
        assert.deepEqual([different.msvc_generated_proof_hits ?? 0, different.object_misses], [0, 3]);
        await clean("clang-image-clean", 46, other);
        await warm("clang-image-warm", 46, other);
        return 0;
    }

    if (!smallGeneratedOnly) {
        const tools = await isolatedTools(join(root, "native-replay-tools"), msvc, timeout, env);
        const image = join(root, "native-replay.exe");
        const options = { image, cacheDir: join(root, "native-replay-cache"),
            flags: ["--runtime-checks", "on", "--float-mode", "strict"],
            env: { ...tools.env, ZEO_NATIVE_JOBS: "2" } };
        const originalLeft = readFileSync(leftSource, "utf8");
        const originalRight = readFileSync(rightSource, "utf8");
        const writeLeft = (value: number) => writeFileSync(leftSource, `#include <stdint.h>\nint left(void) { return (int32_t)${value}; }\n`);
        writeLeft(20);
        const ready = join(root, "native-replay-ready");
        const cold = await build("native-replay-overlap", 42, {
            ...options, env: { ...options.env, ZEO_TEST_MUTATION: "native-replay-overlap", ZEO_TEST_HEADER: ready },
        });
        assert.equal(readFileSync(ready, "utf8"), "R");
        assert.equal(nativePreprocessed(cold), 4);
        const originalImage = digest(image);
        for (const label of ["native-replay-first", "native-replay-steady"]) {
            const warm = await build(label, 42, options);
            assert.equal(nativePreprocessed(warm), 4);
            assert.equal(warm.object_misses, 0);
            assert.deepEqual(linked(warm), [1, 0]);
            assert.equal(digest(image), originalImage);
        }
        writeLeft(21);
        const edit = await build("native-replay-private-edit", 43, options);
        assert.equal(nativePreprocessed(edit), 4);
        assert.equal(edit.object_misses, 1);
        await build("native-replay-clean-oracle", 43, { noCache: true, flags: options.flags });

        const prior = digest(image);
        const peer = join(root, "native-replay-error-peer");
        const cancelledWriter = join(root, "native-replay-cancelled-writer");
        const assertWriterRetired = (marker: string) => {
            const pid = Number(readFileSync(marker, "utf8").trim());
            assert.ok(Number.isSafeInteger(pid) && pid > 0);
            assert.throws(() => process.kill(pid, 0), { code: "ESRCH" });
            assert.ok(!readdirSync(root).some(entry => entry.startsWith(".zeo-build-")));
        };
        const failure = await build("native-replay-ordered-diagnostic", 43, {
            ...options, failure: /FIRST_NATIVE_REPLAY_ERROR/,
            env: { ...options.env, ZEO_TEST_MUTATION: "native-replay-ordered-error", ZEO_TEST_HEADER: peer,
                ZEO_TEST_NATIVE_DESCENDANT: cancelledWriter },
        });
        assert.equal(readFileSync(peer, "utf8"), "R");
        assert.equal(nativePreprocessed(failure), 4);
        assert.doesNotMatch(readFileSync(join(root, "native-replay-ordered-diagnostic/stderr.log"), "utf8"), /SECOND_NATIVE_REPLAY_ERROR/);
        assert.equal(digest(image), prior);
        assertWriterRetired(cancelledWriter);
        const timedOutWriter = join(root, "native-replay-timed-out-writer");
        const timeoutResult = await build("native-replay-writer-timeout", 43, {
            ...options, failure: changedInputs,
            env: { ...options.env, ZEO_TEST_MUTATION: "native-replay-writer-timeout", ZEO_TEST_NATIVE_DESCENDANT: timedOutWriter },
        });
        assert.equal(nativePreprocessed(timeoutResult), 4);
        assert.equal(digest(image), prior);
        assertWriterRetired(timedOutWriter);
        const serialWriter = join(root, "native-serial-failed-writer");
        const serialFailure = await build("native-serial-writer-error", 43, {
            ...options, failure: /SERIAL_NATIVE_REPLAY_ERROR/,
            env: { ...options.env, ZEO_NATIVE_JOBS: "1", ZEO_TEST_MUTATION: "native-serial-writer-error",
                ZEO_TEST_NATIVE_DESCENDANT: serialWriter },
        });
        assert.equal(nativePreprocessed(serialFailure), 4);
        assert.equal(digest(image), prior);
        assertWriterRetired(serialWriter);

        writeFileSync(rightSource, '#include "missing-native-header.h"\n' + originalRight);
        for (const noCache of [false, true]) {
            const missing = await build(`native-replay-missing-header-${noCache ? "clean" : "cached"}`, 43, {
                ...options, noCache, failure: /fatal error C1083:.*missing-native-header\.h/,
            });
            assert.equal(nativePreprocessed(missing), 2);
            assert.equal(digest(image), prior);
        }
        writeFileSync(rightSource, originalRight);

        const originalManifest = readFileSync(manifest, "utf8");
        writeFileSync(manifest, originalManifest.replace('"native/right/value.c"',
            '"native/right/value.c", "native/left/extra_left.c", "native/right/extra_right.c", "native/left/later_left.c", "native/right/later_right.c"'));
        for (const side of ["left", "right"]) {
            writeFileSync(join(root, `native/${side}/extra_${side}.c`),
                `#include <stdint.h>\nint extra_${side}(void) { return (int32_t)0; }\n`);
        }
        const namespace = join(root, "native/include/optional.h");
        const backup = namespace + ".off";
        const stamp = join(root, "native/include/stamp.h");
        const monday = new Date(2024, 0, 1, 12);
        writeFileSync(backup, "\n");
        writeFileSync(stamp, "static const char stamp[] = __TIMESTAMP__;\n#define VALUE (stamp[0] == 'M' ? 20 : 21)\n");
        utimesSync(stamp, monday, monday);
        const longOutput = join(root, "native/include", "long-replay-stage");
        newDirectory(longOutput);
        const replayCases = [
            { label: "namespace", linker: "system", header: namespace,
                preamble: '#if __has_include(<optional.h>)\n#define VALUE 21\n#else\n#define VALUE 20\n#endif\n' },
            { label: "timestamp", linker: "system", header: stamp, preamble: '#include <stamp.h>\n' },
        ] as const;
        const cases = replayLld ? [...replayCases, { ...replayCases[0], linker: "lld" as const }] : replayCases;
        for (const scenario of cases) {
            const id = `${scenario.linker}-${scenario.label}`;
            for (const side of ["left", "right"]) {
                writeFileSync(join(root, `native/${side}/later_${side}.c`),
                    `${scenario.preamble}int later_${side}(void) { return VALUE; }\n`);
            }
            const output = join(scenario.linker === "lld" ? root : longOutput, `${id}.exe`);
            const cacheDir = join(root, `native-replay-${id}-cache`);
            const next = { ...options, image: output, cacheDir, linker: scenario.linker,
                env: { ...options.env, ZEO_NATIVE_JOBS: "4" } };
            const main = join(root, "src/app/main.zeo");
            const helper = join(root, "src/app/publication.zeo");
            const originalMain = readFileSync(main, "utf8");
            if (scenario.linker === "lld") {
                writeFileSync(main, originalMain.replace("left() + right()", "left() + right() + publication_value()"));
                writeFileSync(helper, "pub fn publication_value() -> i32 { return 0; }\n");
            }
            const control = await build(`native-replay-${id}-control`, 43, next);
            assert.equal(nativePreprocessed(control), 12);
            if (scenario.linker === "lld") {
                const warm = await build(`native-replay-${id}-warm`, 43, next);
                assert.equal(warm.msvc_generated_proof_hits, 2);
                assert.equal(warm.msvc_generated_preprocesses, 0);
                assert.equal(warm.object_misses, 0);
                assert.deepEqual(linked(warm), [0, 1]);
            }
            const priorOutput = digest(output);
            const pdbs = files(join(cacheDir, "links")).filter(path => /^lld-[a-f0-9]{64}\.pdb$/.test(basename(path)));
            assert.equal(pdbs.length, scenario.linker === "lld" ? 1 : 0);
            const priorPdbs = pdbs.map(path => {
                // A deterministic relink can produce the same bytes, so also watch the file time.
                utimesSync(path, monday, monday);
                return { path, digest: digest(path), mtime: statSync(path).mtimeMs };
            });
            const marker = join(root, `native-replay-${id}-ready`);
            const rejected = await build(`native-replay-${id}-rejected`, 43, {
                ...next, failure: changedInputs,
                env: { ...next.env, ZEO_TEST_MUTATION: `native-replay-${scenario.label}-aba`,
                    ZEO_TEST_HEADER: scenario.header, ZEO_TEST_FLAG_BACKUP: backup, ZEO_TEST_NATIVE_READY: marker },
            });
            assert.equal(readFileSync(marker, "utf8"), "R");
            assert.equal(nativePreprocessed(rejected), 12);
            assert.equal(digest(output), priorOutput);
            assert.equal(existsSync(namespace), false);
            assert.equal(statSync(stamp).mtimeMs, monday.getTime());
            for (const pdb of priorPdbs) {
                assert.equal(digest(pdb.path), pdb.digest);
                assert.equal(statSync(pdb.path).mtimeMs, pdb.mtime);
            }
            if (scenario.linker === "lld") {
                assert.equal(rejected.msvc_generated_proof_hits, 2);
                writeFileSync(main, originalMain);
                unlinkSync(helper);
            }
        }
        writeFileSync(manifest, originalManifest);
        writeFileSync(leftSource, originalLeft);
        writeFileSync(rightSource, originalRight);
        if (nativeReplayOnly) return 0;
    }

    {
        const fixture = join(root, "small");
        const source = join(fixture, "src");
        const runtimeRoot = join(fixture, "runtime");
        const runtimeNative = join(runtimeRoot, "compiler/src/native");
        const cacheDir = join(fixture, "cache");
        const image = join(fixture, "app.exe");
        const manifestPath = join(fixture, "package.toml");
        newDirectory(source);
        for (const directory of ["compiler/src/native", "src/codegen/runtime"]) {
            cpSync(join(runtime, directory), join(runtimeRoot, directory), { recursive: true });
        }
        appendFileSync(join(runtimeNative, "bootstrap_runtime.h"), "\n#include \"small_value.h\"\n");
        const header = join(runtimeRoot, "src/codegen/runtime/small_value.h");
        const shadow = join(runtimeNative, "small_value.h");
        const value = (n: number) => `#pragma once\nstatic inline int32_t small_value(void) { return ${n}; }\n`;
        writeFileSync(header, value(0));
        writeFileSync(manifestPath, `manifest-version = 1
[package]
name = "small-generated"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = ""
`);
        const singleSource = `extern C fn small_value() -> i32;
fn main() -> i32 { unsafe { return 42 + small_value(); } }
`;
        const main = join(source, "main.zeo");
        writeFileSync(main, singleSource);
        const tools = await isolatedTools(fixture, msvc, timeout, env);
        const app = { manifestPath, runtimeRoot, image, cacheDir, env: tools.env };
        const clean = (name: string, expected: number) => build(name, expected,
            { ...app, noCache: true, image: join(fixture, "clean.exe") });
        const coldSingle = await build("small-single-cold", 42, app);
        assert.equal(preprocessed(coldSingle), 2);
        assert.equal(coldSingle.object_misses, 1);
        const firstSingle = await build("small-single-first-unchanged", 42, app);
        assert.equal(preprocessed(firstSingle), 2);
        assert.equal(firstSingle.msvc_generated_proof_hits ?? 0, 0);
        assert.deepEqual(linked(firstSingle), [1, 0]);
        assert.deepEqual(generatedProofs(cacheDir), []);
        const [singleObject] = files(join(cacheDir, "objects")).filter(path => path.endsWith(".obj"));
        assert.ok(singleObject);
        writeFileSync(singleObject, "corrupt generated object\n");
        const corruptObject = await build("small-single-corrupt-object", 42, app);
        assert.equal(corruptObject.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(preprocessed(corruptObject), 2);
        assert.equal(corruptObject.object_misses, 1);
        const repairedObject = await build("small-single-repaired-object", 42, app);
        assert.equal(preprocessed(repairedObject), 2);
        assert.equal(repairedObject.msvc_generated_proof_hits ?? 0, 0);
        assert.deepEqual(linked(repairedObject), [1, 0]);

        writeFileSync(main, singleSource.replace("42 +", "answer(0) +"));
        const helper = join(source, "helper.zeo");
        const adjustment = (body: number, parameter = "u8") => `private fn calibration() -> i32 { return ${body}; }
pub fn answer(input: ${parameter}) -> i32 { _ = input; return calibration(); }
`;
        writeFileSync(helper, adjustment(42));
        const multi = { ...app, cacheDir: join(fixture, "multi-cache") };
        const coldMulti = await build("small-multi-cold", 42, multi);
        assert.equal(preprocessed(coldMulti), 2);
        assert.equal(coldMulti.object_misses, 2);
        const [record] = generatedProofs(multi.cacheDir);
        assert.ok(record, "cold build must publish a generated proof");
        const warm = async (name: string, expected: number) => {
            const trace = await build(name, expected, multi);
            assert.equal(preprocessed(trace), 0);
            assert.equal(trace.msvc_generated_proof_hits, 2);
            assert.deepEqual(linked(trace), [1, 0]);
        };
        await warm("small-multi-first-unchanged", 42);
        await warm("small-multi-steady", 42);
        writeFileSync(helper, adjustment(43));
        const privateEdit = await build("small-private-edit", 43, multi);
        assert.equal(preprocessed(privateEdit), 1);
        assert.equal(privateEdit.object_misses, 1);
        assert.deepEqual(linked(privateEdit), [0, 1]);
        await clean("small-private-clean", 43);
        writeFileSync(helper, adjustment(44, "u16"));
        assert.equal(preprocessed(await build("small-public-edit", 44, multi)), 1);
        await clean("small-public-clean", 44);
        writeFileSync(helper, adjustment(42));
        const revert = await build("small-revert", 42, multi);
        assert.equal(preprocessed(revert), 1);
        assert.equal(revert.object_misses, 0);
        assert.deepEqual(linked(revert), [1, 0]);
        await clean("small-revert-clean", 42);

        writeFileSync(record, "corrupt generated proof\n");
        const corrupt = await build("small-corrupt-proof", 42, multi);
        assert.equal(corrupt.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(preprocessed(corrupt), 2);
        assert.equal(corrupt.object_misses, 0);
        await warm("small-repaired-proof", 42);

        writeFileSync(header, value(1));
        const editedHeader = await build("small-header-edit", 43, multi);
        assert.equal(editedHeader.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(preprocessed(editedHeader), 2);
        await clean("small-header-clean", 43);
        await warm("small-header-warm", 43);

        const priorImage = digest(image);
        const cachedImage = files(join(multi.cacheDir, "links")).find(path => path.endsWith(".img") && digest(path) === priorImage);
        assert.ok(cachedImage);
        const meta = cachedImage.replace(/\.img$/, ".meta");
        const savedMeta = readFileSync(meta, "utf8");
        const originalSize = statSync(cachedImage).size;
        // Observe the staged copy after replay while retaining a valid link record.
        const paddedSize = originalSize + 96 * 1024 * 1024;
        truncateSync(cachedImage, paddedSize);
        const fields = savedMeta.split("\n");
        fields[1] = digest(cachedImage);
        writeFileSync(meta, fields.join("\n"));
        unlinkSync(record);
        let copyObserved = false;
        const imageWatcher = watch(fixture, { recursive: true }, (_, name) => {
            if (copyObserved || !name || !/^\.zeo-build-[^\\/]+[\\/]image\.exe$/i.test(name)) return;
            const staged = statSync(join(fixture, name), { throwIfNoEntry: false });
            if (!staged || staged.size >= paddedSize) return;
            copyObserved = true;
            writeFileSync(shadow, value(2));
        });
        try {
            const copyRace = await build("small-shadow-during-delayed-copy", 43, { ...multi, failure: changedInputs });
            assert.equal(copyRace.msvc_generated_proof_hits ?? 0, 0);
            assert.equal(preprocessed(copyRace), 2);
            assert.deepEqual(linked(copyRace), [1, 0]);
            assert.equal(digest(image), priorImage);
        } finally {
            imageWatcher.close();
            truncateSync(cachedImage, originalSize);
            writeFileSync(meta, savedMeta);
            if (existsSync(shadow)) unlinkSync(shadow);
            assert.ok(copyObserved, "the shadow must be written during the delayed copy");
        }
        await warm("small-delayed-copy-recovery", 43);
        const heldImage = join(fixture, "held.img");
        renameSync(cachedImage, heldImage);
        const shadowRace = await build("small-shadow-during-link", 43, {
            ...multi, env: { ...tools.env, ZEO_TEST_MUTATION: "link-edit", ZEO_TEST_HEADER: shadow }, failure: changedInputs,
        });
        assert.equal(shadowRace.msvc_generated_proof_hits, 2);
        assert.equal(preprocessed(shadowRace), 0);
        assert.equal(digest(image), priorImage);
        assert.ok(existsSync(shadow));
        renameSync(heldImage, cachedImage);

        writeFileSync(shadow, value(2));
        const shadowed = await build("small-header-shadow", 44, multi);
        assert.equal(shadowed.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(preprocessed(shadowed), 2);
        await clean("small-shadow-clean", 44);
        await warm("small-shadow-warm", 44);

        unlinkSync(record);
        const failedBatches = await build("small-failed-preprocess-fallbacks", 44, {
            ...multi, env: { ...tools.env, ZEO_TEST_MUTATION: "reject-generated-batches" },
        });
        assert.equal(preprocessed(failedBatches), 7);
        assert.equal(nativePreprocessed(failedBatches), 0);
        assert.equal(failedBatches.object_misses, 0);
        assert.deepEqual(linked(failedBatches), [1, 0]);
        const unsafeCache = { ...multi, cacheDir: join(fixture, "unsafe-cache") };
        const flag = join(runtimeNative, "small_flag.h");
        writeFileSync(shadow, `#if __has_include("small_flag.h")\n${value(3)}#else\n${value(2)}#endif\n`);
        const unsafe = await build("small-unsafe-cold", 44, unsafeCache);
        assert.equal(unsafe.msvc_generated_proof_hits ?? 0, 0);
        assert.deepEqual(generatedProofs(unsafeCache.cacheDir), []);
        writeFileSync(flag, "\n");
        const presence = await build("small-unsafe-presence", 45, unsafeCache);
        assert.equal(presence.msvc_generated_proof_hits ?? 0, 0);
        assert.ok(preprocessed(presence) >= 2);
        assert.deepEqual(generatedProofs(unsafeCache.cacheDir), []);
        await clean("small-unsafe-clean", 45);

        unlinkSync(helper);
        writeFileSync(main, singleSource);
        appendFileSync(shadow, "#error deliberate preprocessing failure\n");
        const failedSingle = await build("small-failed-single-preprocess", 45, {
            ...app, failure: /deliberate preprocessing failure/,
        });
        assert.equal(preprocessed(failedSingle), 1);
        assert.equal(nativePreprocessed(failedSingle), 0);
    }
    if (smallGeneratedOnly) return 0;

    const cold = await build("cold", 42);
    assert.equal(nativePreprocessed(cold), 3);
    assert.deepEqual(linked(cold), [0, 1]);
    const proofs = sourceProofs(cache);
    assert.equal(proofs.length, 1, "Only the closed quoted include chain should yield a proof");
    const [proof] = proofs;
    const coldDigest = digest(executable);
    utimesSync(executable, 1_700_000_000, 1_700_000_000);
    const preserved = statSync(executable).mtimeMs;
    const warm = await build("warm", 42);
    assert.equal(nativePreprocessed(warm), 2);
    assert.equal(warm.object_misses, 0);
    assert.deepEqual(linked(warm), [1, 0]);
    assert.equal(statSync(executable).mtimeMs, preserved);
    assert.equal(digest(executable), coldDigest);

    writeFileSync(proof, Buffer.alloc(statSync(proof).size, 0x30));
    const damagedProof = await build("damaged-proof", 42);
    assert.equal(nativePreprocessed(damagedProof), 3);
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
    assert.equal(nativePreprocessed(changedEnvironment), 3);
    assert.ok(changedEnvironment.object_misses > 0);
    assert.equal(nativePreprocessed(await build("warm-toolchain-environment", 42, { env: toolEnv })), 2);
    assert.equal(nativePreprocessed(await build("explicit-compiler-replays", 42, { env: { ...env, CC: msvc } })), 4);

    const missingInclude = join(root, "future", "include");
    const missingIncludeEnv = { ...env, INCLUDE: env.INCLUDE + ";" + missingInclude };
    const missingIncludeCache = join(root, "missing-include-cache");
    const savedIncludeSource = readFileSync(rightSource);
    writeFileSync(rightSource, `#if __has_include(<future_include_flag.h>)
int right(void) { return 24; }
#else
int right(void) { return 22; }
#endif
`);
    await build("absent-include-root-cold", 42, { env: missingIncludeEnv, cacheDir: missingIncludeCache });
    assert.equal((await build("absent-include-root-replay", 42, { env: missingIncludeEnv, cacheDir: missingIncludeCache })).object_misses, 3);
    await build("absent-include-root-clean", 42, { env: missingIncludeEnv, noCache: true });
    newDirectory(missingInclude);
    writeFileSync(join(missingInclude, "future_include_flag.h"), "\n");
    assert.equal((await build("new-include-root-cold", 44, { env: missingIncludeEnv, cacheDir: missingIncludeCache })).object_misses, 3);
    assert.equal((await build("new-include-root-warm", 44, { env: missingIncludeEnv, cacheDir: missingIncludeCache })).object_hits, 3);
    await build("new-include-root-clean", 44, { env: missingIncludeEnv, noCache: true });
    writeFileSync(rightSource, savedIncludeSource);

    writeFileSync(nested, "#define NESTED 21\n");
    const header = await build("edited-transitive-header", 43);
    assert.equal(nativePreprocessed(header), 3);
    assert.equal(header.object_misses, 1);
    assert.equal(nativePreprocessed(await build("warm-edited-header", 43)), 2);
    await build("clean-edited-transitive-header", 43, { noCache: true });
    const nativeObjects = join(cache, "native-objects");
    const currentMeta = readdirSync(nativeObjects).filter(name => name.endsWith(".meta"));
    const provenDigests = new Set(sourceProofs(cache).map(path => readFileSync(path, "utf8").split("\n")[1]));
    let damagedObjects = 0;
    for (const name of currentMeta) {
        if (provenDigests.has(readFileSync(join(nativeObjects, name), "utf8").split("\n")[0])) {
            writeFileSync(join(nativeObjects, name.replace(/\.meta$/, ".obj")), "incorrect object\n");
            ++damagedObjects;
        }
    }
    assert.ok(damagedObjects > 0, "the fixture must damage a proven native object");
    const repairedObject = await build("damaged-object", 43);
    assert.equal(nativePreprocessed(repairedObject), 3);
    assert.equal(repairedObject.object_misses, 1);
    writeFileSync(shadow, "#define RIGHT 23\n");
    const shadowed = await build("new-quoted-shadow", 44);
    assert.equal(nativePreprocessed(shadowed), 2);
    assert.equal(shadowed.object_misses, 1);
    await build("clean-shadowed-control", 44, { noCache: true });

    const flags = ["--runtime-checks", "off"];
    const changedFlags = await build("changed-flags", 44, { flags });
    assert.equal(nativePreprocessed(changedFlags), 3);
    assert.ok(changedFlags.object_misses > 0);
    assert.deepEqual(linked(changedFlags), [0, 1]);
    assert.equal(nativePreprocessed(await build("warm-new-flags", 44, { flags })), 2);
    await build("clean-new-flags-control", 44, { flags, noCache: true });

    writeFileSync(join(root, "native/include/nested_value.h"), "#define NESTED 24\n");
    unlinkSync(nested);
    assert.equal(nativePreprocessed(await build("removed-local-sibling", 47)), 4);
    await build("clean-external-sibling", 47, { noCache: true });
    writeFileSync(nested, "#define NESTED 21\n");
    assert.equal(nativePreprocessed(await build("local-sibling-reappears", 44)), 3);
    assert.equal(nativePreprocessed(await build("warm-returned-sibling", 44)), 2);
    await build("clean-returned-sibling", 44, { noCache: true });

    writeFileSync(leftSource, '#include "local_value.h"\nint left(void) { return LEFT + 1; }\n');
    const sourceEdit = await build("proof-eligible-source-edit", 45);
    assert.equal(sourceEdit.object_misses, 1);
    assert.equal(nativePreprocessed(sourceEdit), 3);
    assert.deepEqual(linked(sourceEdit), [0, 1]);
    assert.equal(nativePreprocessed(await build("warm-source-edit", 45)), 2);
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
        assert.equal(nativePreprocessed(trace), 4);
        assert.deepEqual(linked(trace), [0, 1]);
    }
    assert.equal(forwardedWarm.frontend_cache_hits, 1);
    for (const dir of ["objects", "native-objects", "object-closures", "links", "incremental-links"]) {
        assert.equal(files(join(forwarderCache, dir)).length, 0, dir);
    }
    await build("standalone-compiler-clean", 44, { env: forwarderEnv, noCache: true });
    const isolatedEnv = { ...isolated.env, ZEO_TEST_HEADER: nested };
    const isolatedCache = join(root, "isolated-cache");
    writeFileSync(nested, "#define NESTED 20\n");
    utimesSync(nested, 1_700_000_000, 1_700_000_000);
    const nestedMtime = statSync(nested).mtimeMs;
    const aba = await build("header-aba-during-frozen-preprocessing", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "header-aba" }, cacheDir: isolatedCache,
    });
    assert.equal(nativePreprocessed(aba), 3);
    assert.match(readFileSync(nested, "utf8"), /20/);
    assert.notEqual(statSync(nested).mtimeMs, nestedMtime);
    const isolatedWarm = await build("warm-after-header-aba", 43, { env: isolatedEnv, cacheDir: isolatedCache });
    assert.equal(isolatedWarm.object_misses, 0);
    assert.equal(nativePreprocessed(isolatedWarm), 2);
    await build("clean-header-aba-control", 43, { env: isolatedEnv, noCache: true });
    const postCaptureCache = join(root, "post-capture-cache");
    const beforePostCapture = digest(executable);
    await build("header-edit-after-frozen-preprocessing", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "post-capture-header-edit" },
        cacheDir: postCaptureCache, failure: changedInputs,
    });
    assert.equal(digest(executable), beforePostCapture);
    assert.match(readFileSync(nested, "utf8"), /21/);
    for (const bucket of ["objects", "native-objects", "object-closures", "links"]) {
        assert.equal(files(join(postCaptureCache, bucket)).length, 0, bucket);
    }
    await build("clean-post-capture-edit-control", 44, { env: isolatedEnv, noCache: true });
    writeFileSync(nested, "#define NESTED 20\n");

    const frozenCopyCache = join(root, "frozen-copy-cache");
    const priorFrozenCopyImage = digest(executable);
    await build("reject-frozen-copy-edit", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "frozen-copy-edit" },
        cacheDir: frozenCopyCache, failure: /frozen header mutation denied/,
    });
    assert.equal(digest(executable), priorFrozenCopyImage);
    assert.match(readFileSync(nested, "utf8"), /20/);
    assert.equal(managedCacheFiles(frozenCopyCache).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    await build("compile-after-frozen-copy-rejection", 43, { env: isolatedEnv, cacheDir: frozenCopyCache });
    assert.equal((await build("warm-after-frozen-copy-rejection", 43, { env: isolatedEnv, cacheDir: frozenCopyCache })).object_misses, 0);
    await build("clean-frozen-copy-control", 43, { env: isolatedEnv, noCache: true });

    const transcriptCache = join(root, "transcript-cache");
    const priorTranscriptImage = digest(executable);
    await build("reject-staged-transcript-edit", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "transcript-edit" },
        cacheDir: transcriptCache, failure: /staged transcript mutation denied/,
    });
    assert.equal(digest(executable), priorTranscriptImage);
    assert.equal(managedCacheFiles(transcriptCache).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    assert.equal((await build("compile-after-transcript-rejection", 43, { env: isolatedEnv, cacheDir: transcriptCache })).object_misses, 3);
    assert.equal((await build("warm-after-transcript-rejection", 43, { env: isolatedEnv, cacheDir: transcriptCache })).object_misses, 0);
    await build("clean-transcript-control", 43, { env: isolatedEnv, noCache: true });
    const earlyTranscriptCache = join(root, "early-transcript-cache");
    const earlyTranscriptMarker = join(root, "early-transcript-write-denied");
    await build("producer-transcript-protected", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "early-transcript-edit", ZEO_TEST_HEADER: earlyTranscriptMarker },
        cacheDir: earlyTranscriptCache,
    });
    assert.equal(readFileSync(earlyTranscriptMarker, "utf8"), "B");
    assert.equal((await build("producer-transcript-warm", 43, { env: isolatedEnv, cacheDir: earlyTranscriptCache })).object_misses, 0);
    await build("producer-transcript-clean", 43, { env: isolatedEnv, noCache: true });

    const observedTranscriptCache = join(root, "observed-transcript-cache");
    const observedTranscriptMarker = join(root, "observed-transcript-write-denied");
    await build("observed-producer-transcripts-protected", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "observed-transcript-edit", ZEO_TEST_HEADER: observedTranscriptMarker },
        cacheDir: observedTranscriptCache,
    });
    assert.equal(readFileSync(observedTranscriptMarker, "utf8"), "IR");
    assert.equal((await build("observed-producer-transcripts-warm", 43, { env: isolatedEnv, cacheDir: observedTranscriptCache })).object_misses, 0);
    await build("observed-producer-transcripts-clean", 43, { env: isolatedEnv, noCache: true });

    const savedRight = readFileSync(rightSource);
    writeFileSync(rightSource, '#include "../left/nested_value.h"\nint right(void) { return NESTED; }\n');
    const sharedCache = join(root, "shared-header-cache");
    await build("shared-header-cold", 40, { env: isolatedEnv, cacheDir: sharedCache });
    const priorSharedImage = digest(executable);
    for (const mutation of ["shared-header-aba", "late-header-edit"]) {
        const raceCache = join(root, mutation + "-cache");
        await build(mutation, 40, {
            env: { ...isolatedEnv, ZEO_TEST_MUTATION: mutation },
            cacheDir: raceCache, failure: /shared header mutation denied/,
        });
        assert.equal(digest(executable), priorSharedImage);
        assert.match(readFileSync(nested, "utf8"), /20/);
        assert.equal(managedCacheFiles(raceCache).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    }
    assert.equal((await build("shared-header-warm", 40, { env: isolatedEnv, cacheDir: sharedCache })).object_misses, 0);
    await build("clean-shared-header-control", 40, { env: isolatedEnv, noCache: true });
    writeFileSync(nested, "#define NESTED 21\n");
    await build("edited-shared-header", 42, { env: isolatedEnv, cacheDir: sharedCache });
    await build("clean-edited-shared-header", 42, { env: isolatedEnv, noCache: true });
    writeFileSync(nested, "#define NESTED 20\n");
    const savedLiteralLeft = readFileSync(leftSource);
    writeFileSync(leftSource, '#define HEADER "local_value.h"\n#include HEADER\nint left(void) { return LEFT; }\n');
    const fallbackCache = join(root, "shared-fallback-cache");
    await build("shared-fallback-cold", 40, { env: isolatedEnv, cacheDir: fallbackCache });
    const priorFallbackImage = digest(executable);
    const splitFallbackCache = join(root, "split-fallback-cache");
    await build("reject-shared-fallback-aba", 40, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "shared-header-aba" },
        cacheDir: splitFallbackCache, failure: /shared header mutation denied/,
    });
    assert.equal(digest(executable), priorFallbackImage);
    assert.match(readFileSync(nested, "utf8"), /20/);
    assert.equal(managedCacheFiles(splitFallbackCache).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    assert.equal((await build("shared-fallback-warm", 40, { env: isolatedEnv, cacheDir: fallbackCache })).object_misses, 0);
    await build("clean-shared-fallback-control", 40, { env: isolatedEnv, noCache: true });
    writeFileSync(nested, "#define NESTED 21\n");
    assert.equal((await build("edited-shared-fallback", 42, { env: isolatedEnv, cacheDir: fallbackCache })).object_misses, 2);
    await build("clean-edited-shared-fallback", 42, { env: isolatedEnv, noCache: true });
    for (const placement of ["direct", "shared", "nested"]) {
        const relative = placement === "nested" ? "sub/deeper/optional_probe.h" : "optional_probe.h";
        const optionalHeader = join(root, "native/include", relative);
        const absentHeader = optionalHeader + ".off";
        if (placement === "nested") newDirectory(dirname(optionalHeader));
        const probe = `#if __has_include(<${relative}>)\n#define NESTED 21\n#else\n#define NESTED 20\n#endif\n`;
        const source = placement === "direct" ? probe : '#include "optional_shared.h"\n';
        const shared = join(root, "native/include/optional_shared.h");
        writeFileSync(shared, probe);
        writeFileSync(leftSource, source + "int left(void) { return NESTED; }\n");
        writeFileSync(rightSource, source + "int right(void) { return NESTED; }\n");
        writeFileSync(absentHeader, "\n");
        await build(placement + "-presence-clean-absent", 40, { env: isolatedEnv, noCache: true });
        renameSync(absentHeader, optionalHeader);
        await build(placement + "-presence-clean-present", 42, { env: isolatedEnv, noCache: true });
        renameSync(optionalHeader, absentHeader);
        const stable = join(root, placement + "-presence-stable-cache");
        await build(placement + "-presence-cold", 40, { env: isolatedEnv, cacheDir: stable });
        assert.equal((await build(placement + "-presence-warm", 40, { env: isolatedEnv, cacheDir: stable })).object_misses, 0);
        const imageBeforeRace = digest(executable);
        const race = join(root, placement + "-presence-race-cache");
        const rejected = await build(placement + "-presence-aba-rejected", 40, {
            env: { ...isolatedEnv, ZEO_NATIVE_JOBS: "1", ZEO_TEST_HEADER: optionalHeader, ZEO_TEST_FLAG_BACKUP: absentHeader, ZEO_TEST_MUTATION: "presence-aba" },
            cacheDir: race, failure: changedInputs,
        });
        assert.equal(nativePreprocessed(rejected), 4);
        assert.equal(digest(executable), imageBeforeRace);
        assert.equal(existsSync(optionalHeader), false);
        unlinkSync(shared);
        unlinkSync(absentHeader);
        if (placement === "nested") renameSync(dirname(dirname(optionalHeader)), join(root, "completed-nested-probe"));
        assert.equal(managedCacheFiles(race).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    }
    writeFileSync(nested, "static const char stamp[] = __TIMESTAMP__;\n#define NESTED (stamp[0] == 'M' ? 20 : 21)\n");
    writeFileSync(leftSource, '#include "nested_value.h"\nint left(void) { return NESTED; }\n');
    writeFileSync(rightSource, '#include "../left/nested_value.h"\nint right(void) { return NESTED; }\n');
    const mondaySeconds = new Date(2024, 0, 1, 12).getTime() / 1000;
    const tuesdaySeconds = mondaySeconds + 86400;
    utimesSync(nested, tuesdaySeconds, tuesdaySeconds);
    await build("shared-timestamp-clean-tuesday", 42, { env: isolatedEnv, noCache: true });
    utimesSync(nested, mondaySeconds, mondaySeconds);
    await build("shared-timestamp-clean-monday", 40, { env: isolatedEnv, noCache: true });
    const stableTimestamp = join(root, "stable-timestamp-cache");
    await build("shared-timestamp-cold", 40, { env: isolatedEnv, cacheDir: stableTimestamp });
    assert.equal((await build("shared-timestamp-warm", 40, { env: isolatedEnv, cacheDir: stableTimestamp })).object_misses, 0);
    const priorTimestamp = digest(executable);
    const raceTimestamp = join(root, "race-timestamp-cache");
    const rejectedTimestamp = await build("shared-timestamp-aba-rejected", 40, {
        env: { ...isolatedEnv, ZEO_NATIVE_JOBS: "1", ZEO_TEST_MUTATION: "timestamp-aba" }, cacheDir: raceTimestamp, failure: changedInputs,
    });
    assert.equal(nativePreprocessed(rejectedTimestamp), 4);
    assert.equal(digest(executable), priorTimestamp);
    assert.equal(statSync(nested).mtimeMs, mondaySeconds * 1000);
    assert.equal(managedCacheFiles(raceTimestamp).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    writeFileSync(nested, "#define NESTED 20\n");
    writeFileSync(leftSource, savedLiteralLeft);
    writeFileSync(rightSource, savedRight);
    const sourceSlotCache = join(root, "source-slot-cache");
    const priorSourceSlotImage = digest(executable);
    await build("reject-source-slot-edit", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "source-slot-edit" },
        cacheDir: sourceSlotCache, failure: /fallback source mutation denied/,
    });
    assert.equal(digest(executable), priorSourceSlotImage);
    assert.deepEqual(readFileSync(rightSource), savedRight);
    assert.equal(managedCacheFiles(sourceSlotCache).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    await build("clean-source-slot-control", 43, { env: isolatedEnv, noCache: true });

    const rightDirectory = dirname(rightSource);
    const rightTarget = join(root, "native", "right-target");
    renameSync(rightDirectory, rightTarget);
    symlinkSync(rightTarget, rightDirectory, "junction");
    const junctionCache = join(root, "junction-source-cache");
    await build("junction-source-control", 43, { env: isolatedEnv, cacheDir: junctionCache });
    const priorJunctionImage = digest(executable);
    const junctionRaceCache = join(root, "junction-source-aba");
    await build("reject-junction-source-aba", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "source-aba" },
        cacheDir: junctionRaceCache, failure: /fallback source mutation denied/,
    });
    assert.equal(digest(executable), priorJunctionImage);
    assert.deepEqual(readFileSync(rightSource), savedRight);
    assert.equal(managedCacheFiles(junctionRaceCache).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    assert.equal((await build("junction-source-warm", 43, { env: isolatedEnv, cacheDir: junctionCache })).object_misses, 0);
    await build("clean-junction-source-control", 43, { env: isolatedEnv, noCache: true });
    renameSync(rightDirectory, join(root, "native", "right-junction"));
    renameSync(rightTarget, rightDirectory);

    const generatedRoot = join(root, "generated-batch");
    const generatedSrc = join(generatedRoot, "src");
    const generatedInclude = join(generatedRoot, "include");
    newDirectory(generatedSrc);
    newDirectory(generatedInclude);
    const generatedManifest = join(generatedRoot, "package.toml");
    writeFileSync(generatedManifest, `manifest-version = 1
[package]
name = "generated-batch"
version = "0.1.0"
source-root = "src"
[targets.fixture]
kind = "executable"
root-module = ""
`);
    const additionalGeneratedUnits = 48;
    const generatedCalls = ["answer()"];
    for (let index = 0; index < additionalGeneratedUnits; ++index) {
        const name = `padding_${index}`;
        writeFileSync(join(generatedSrc, `${name}.zeo`), `pub fn ${name}() -> i32 { return 0; }\n`);
        generatedCalls.push(`${name}()`);
    }
    writeFileSync(join(generatedSrc, "main.zeo"), `fn main() -> i32 { return ${generatedCalls.join(" + ")}; }\n`);
    writeFileSync(join(generatedSrc, "helper.zeo"), "pub fn answer() -> i32 { return 42; }\n");
    const systemHeader = env.INCLUDE!.split(";").map(dir => join(dir, "stdint.h")).find(existsSync);
    assert.ok(systemHeader);
    const generatedHeader = join(generatedInclude, "stdint.h");
    const originalHeader = '#include "' + systemHeader.replaceAll("\\", "/") + '"\n';
    writeFileSync(generatedHeader, originalHeader);
    const generatedOptions = {
        manifestPath: generatedManifest,
        image: join(generatedRoot, "app.exe"),
        cacheDir: join(generatedRoot, "cache"),
        env: { ...isolatedEnv, INCLUDE: generatedInclude + ";" + env.INCLUDE, ZEO_TEST_HEADER: generatedHeader, ZEO_NATIVE_JOBS: "4" },
    };
    const generatedCold = await build("generated-batch-cold", 42, generatedOptions);
    assert.equal(preprocessed(generatedCold), 5);
    assert.equal(generatedCold.object_misses, additionalGeneratedUnits + 2);
    assert.deepEqual(generatedProofs(generatedOptions.cacheDir), []);
    const priorGeneratedImage = digest(generatedOptions.image);
    await build("reject-generated-batch-header-edit", 42, {
        ...generatedOptions, env: { ...generatedOptions.env, ZEO_TEST_MUTATION: "generated-header-edit" },
        failure: changedInputs,
    });
    assert.equal(digest(generatedOptions.image), priorGeneratedImage);
    assert.match(readFileSync(generatedHeader, "utf8"), /added_type/);
    writeFileSync(generatedHeader, originalHeader);
    const generatedWarm = await build("generated-batch-warm", 42, generatedOptions);
    assert.equal(generatedWarm.object_hits, additionalGeneratedUnits + 2);
    assert.deepEqual(linked(generatedWarm), [1, 0]);
    await build("clean-generated-batch-control", 42, { ...generatedOptions, image: join(generatedRoot, "clean.exe"), noCache: true });
    const junctionOutputTarget = join(generatedRoot, "physical-output");
    const junctionOutput = join(generatedRoot, "junction-output");
    newDirectory(junctionOutputTarget);
    symlinkSync(junctionOutputTarget, junctionOutput, "junction");
    await build("generated-batch-junction-output", 42, { ...generatedOptions, image: join(junctionOutput, "app.exe"), noCache: true });

    const relativeRuntime = join(generatedRoot, "runtime");
    for (const directory of ["compiler/src/native", "src/codegen/runtime"]) {
        cpSync(join(repositoryRoot, directory), join(relativeRuntime, directory), { recursive: true });
    }
    const runtimeNative = join(relativeRuntime, "compiler/src/native");
    appendFileSync(join(runtimeNative, "bootstrap_runtime.h"), "\n#include \"batch_value.h\"\n");
    const relativeHeader = join(relativeRuntime, "src/codegen/runtime/batch_value.h");
    const relativeShadow = join(runtimeNative, "batch_value.h");
    const replacement = join(generatedRoot, "replacement.h");
    const generatedValue = (value: number) => `#pragma once\nstatic inline int32_t generated_value(void) { return ${value}; }\n`;
    writeFileSync(relativeHeader, generatedValue(0));
    writeFileSync(replacement, generatedValue(1));
    writeFileSync(join(generatedSrc, "main.zeo"),
        `extern C fn generated_value() -> i32;\nfn main() -> i32 { unsafe { return ${generatedCalls.join(" + ")} + generated_value(); } }\n`);
    const relativeOptions = {
        manifestPath: generatedManifest, runtimeRoot: relativeRuntime, image: join(generatedRoot, "relative.exe"),
        cacheDir: join(generatedRoot, "relative-cache"), env: isolatedEnv,
    };
    const relativeCold = await build("generated-relative-cold", 42, relativeOptions);
    assert.equal(preprocessed(relativeCold), 3);
    assert.equal(relativeCold.object_misses, additionalGeneratedUnits + 2);
    const priorRelativeImage = digest(relativeOptions.image);
    const relativeRecords = generatedProofs(relativeOptions.cacheDir);
    assert.equal(relativeRecords.length, 1);
    const relativeWarm = await build("generated-relative-warm", 42, relativeOptions);
    assert.equal(preprocessed(relativeWarm), 0);
    assert.equal(relativeWarm.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
    assert.equal(relativeWarm.object_hits, additionalGeneratedUnits + 2);
    assert.deepEqual(linked(relativeWarm), [1, 0]);
    assert.equal(digest(relativeOptions.image), priorRelativeImage);
    const relativeSaved = await build("generated-relative-saved", 42, relativeOptions);
    assert.equal(preprocessed(relativeSaved), 0);
    assert.equal(relativeSaved.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
    assert.deepEqual(linked(relativeSaved), [1, 0]);
    assert.equal(digest(relativeOptions.image), priorRelativeImage);

    const invalidatedCache = join(generatedRoot, "invalidated-capture-cache");
    const linkNote = join(runtimeNative, "link-note.h");
    writeFileSync(relativeHeader, generatedValue(1));
    try {
        const invalidated = await build("reject-cold-capture-guard-loss", 43, {
            ...relativeOptions, cacheDir: invalidatedCache,
            env: { ...isolatedEnv, ZEO_TEST_MUTATION: "link-edit", ZEO_TEST_HEADER: linkNote },
            failure: changedInputs,
        });
        assert.ok(existsSync(linkNote));
        assert.equal(invalidated.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(preprocessed(invalidated), 2);
        assert.equal(invalidated.object_misses, additionalGeneratedUnits + 2);
        assert.deepEqual(linked(invalidated), [0, 1]);
        assert.equal(digest(relativeOptions.image), priorRelativeImage);
        assert.equal(managedCacheFiles(invalidatedCache).filter(path => /\.(?:obj|proof|img)$/.test(path)).length, 0);
    } finally {
        writeFileSync(relativeHeader, generatedValue(0));
        if (existsSync(linkNote)) unlinkSync(linkNote);
    }

    const missingSidecarsCache = join(generatedRoot, "missing-sidecars-cache");
    cpSync(relativeOptions.cacheDir, missingSidecarsCache, { recursive: true });
    const cachedObjects = files(join(missingSidecarsCache, "objects")).filter(path => path.endsWith(".obj"));
    assert.equal(cachedObjects.length, additionalGeneratedUnits + 2);
    const sidecars = cachedObjects.map(path => path.replace(/\.obj$/, ".sha256"));
    const originalObjects = cachedObjects.map(digest);
    for (const path of sidecars) unlinkSync(path);
    const cachedLinks = files(join(missingSidecarsCache, "links")).filter(path => path.endsWith(".img"));
    assert.equal(cachedLinks.length, 1);
    unlinkSync(cachedLinks[0]);
    const sidecarsImage = join(generatedRoot, "sidecar-recovery.exe");
    copyFileSync(generatedOptions.image, sidecarsImage);
    const priorSidecarsImage = digest(sidecarsImage);
    assert.notEqual(priorSidecarsImage, priorRelativeImage);
    const missingSidecarsOptions = { ...relativeOptions, image: sidecarsImage, cacheDir: missingSidecarsCache };
    try {
        const rejected = await build("reject-guard-loss-with-missing-sidecars", 42, {
            ...missingSidecarsOptions,
            env: { ...isolatedEnv, ZEO_TEST_MUTATION: "link-edit", ZEO_TEST_HEADER: linkNote },
            failure: changedInputs,
        });
        assert.ok(existsSync(linkNote));
        assert.equal(rejected.msvc_generated_proof_hits ?? 0, 0);
        assert.equal(preprocessed(rejected), 2);
        assert.equal(rejected.object_misses, cachedObjects.length);
        assert.deepEqual(linked(rejected), [0, 1]);
        assert.equal(digest(sidecarsImage), priorSidecarsImage);
        assert.deepEqual(cachedObjects.map(digest), originalObjects);
        assert.ok(sidecars.every(path => !existsSync(path)));
        assert.equal(files(join(missingSidecarsCache, "links")).filter(path => path.endsWith(".img")).length, 0);
    } finally {
        if (existsSync(linkNote)) unlinkSync(linkNote);
    }
    const recoveredSidecars = await build("recover-missing-generated-sidecars", 42, missingSidecarsOptions);
    assert.equal(recoveredSidecars.msvc_generated_proof_hits ?? 0, 0);
    assert.equal(preprocessed(recoveredSidecars), 4);
    assert.equal(recoveredSidecars.object_misses, cachedObjects.length);
    assert.deepEqual(linked(recoveredSidecars), [0, 1]);
    assert.ok(sidecars.every(path => existsSync(path)));
    const recoveredSidecarsImage = digest(sidecarsImage);
    assert.notEqual(recoveredSidecarsImage, priorSidecarsImage);
    const recoveredSidecarsWarm = await build("reuse-recovered-generated-sidecars", 42, missingSidecarsOptions);
    assert.equal(recoveredSidecarsWarm.msvc_generated_proof_hits, cachedObjects.length);
    assert.equal(preprocessed(recoveredSidecarsWarm), 0);
    assert.deepEqual(linked(recoveredSidecarsWarm), [1, 0]);
    assert.equal(digest(sidecarsImage), recoveredSidecarsImage);

    // A valid checksum must still leave the proof parser responsible for missing fields.
    const proofPath = relativeRecords[0];
    const [proofKey, proofSearch] = readFileSync(proofPath, "utf8").split("\n");
    const truncatedProof = `${proofKey}\n${proofSearch}\n`;
    writeFileSync(proofPath, truncatedProof + sha256(truncatedProof) + "\n");
    const rejectedProof = await build("generated-relative-truncated-proof", 42, relativeOptions);
    assert.equal(rejectedProof.msvc_generated_proof_hits, 0);
    assert.ok(preprocessed(rejectedProof) > 0);
    assert.equal(rejectedProof.object_misses, 0);
    assert.deepEqual(linked(rejectedProof), [1, 0]);
    const repairedProof = await build("generated-relative-repaired-proof", 42, relativeOptions);
    assert.equal(repairedProof.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
    assert.equal(preprocessed(repairedProof), 0);
    assert.equal(digest(relativeOptions.image), priorRelativeImage);

    const deferredCache = join(generatedRoot, "deferred-cache");
    cpSync(relativeOptions.cacheDir, deferredCache, { recursive: true });
    const deferredOptions = { ...relativeOptions, cacheDir: deferredCache, image: join(generatedRoot, "deferred.exe") };
    const deferredLink = await build("generated-deferred-relink", 42, deferredOptions);
    assert.equal(deferredLink.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
    assert.equal(deferredLink.object_misses, 0);
    assert.equal(preprocessed(deferredLink), 0);
    assert.deepEqual(linked(deferredLink), [0, 1]);
    const deferredImage = digest(deferredOptions.image);
    const deferredFiles = managedCacheFiles(deferredCache);
    const generatedObjects = deferredFiles.filter(path => dirname(path) === join(deferredCache, "objects") && path.endsWith(".obj"));
    assert.equal(generatedObjects.length, additionalGeneratedUnits + 2);
    const [object, replacementObject] = generatedObjects;
    const sidecar = object.replace(/\.obj$/, ".sha256");
    const [key] = readFileSync(sidecar, "utf8").split("\n");
    const replacementSidecar = join(generatedRoot, "replacement.sha256");
    writeFileSync(replacementSidecar, `${key}\n${digest(replacementObject)}\n`);
    const linkRecord = deferredFiles.find(path => dirname(path) === join(deferredCache, "links") && path.endsWith(".meta"));
    assert.ok(linkRecord);
    const savedLink = readFileSync(linkRecord);
    const savedObject = readFileSync(object);
    const savedSidecar = readFileSync(sidecar);
    assert.notEqual(sha256(savedObject), digest(replacementObject));
    writeFileSync(linkRecord, "invalid link record\n");
    const replaceObject = spawn(isolated.helper, ["--replace-object-on-open", linkRecord, object, replacementObject,
        sidecar, replacementSidecar], { windowsHide: true, stdio: ["ignore", "pipe", "inherit"] });
    const replacementExit = once(replaceObject, "exit");
    try {
        const [ready] = await Promise.race([once(replaceObject.stdout, "data"), replacementExit.then(([exit]) => {
            throw new Error(`Object replacement fixture exited before readiness (${exit})`);
        })]);
        assert.equal(String(ready).trim(), "watching image");
        const stagedRace = await build("reject-replaced-object-and-sidecar-before-link", 42, {
            ...deferredOptions, failure: changedInputs,
        });
        assert.deepEqual(await replacementExit, [0, null]);
        assert.equal(stagedRace.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
        assert.equal(preprocessed(stagedRace), 0);
        assert.equal(digest(deferredOptions.image), deferredImage);
    } finally {
        if (replaceObject.exitCode === null && replaceObject.signalCode === null) replaceObject.kill();
        writeFileSync(linkRecord, savedLink);
        writeFileSync(object, savedObject);
        writeFileSync(sidecar, savedSidecar);
    }
    writeFileSync(object, "corrupt cached generated object\n");
    const recoveredObject = await build("generated-deferred-corrupt-object", 42, deferredOptions);
    assert.ok(preprocessed(recoveredObject) > 0);
    assert.equal(recoveredObject.object_misses, 1);
    assert.equal(recoveredObject.object_hits, additionalGeneratedUnits + 1);

    for (const layout of ["default", "explicit", "reverse"] as const) {
        const reverseCache = join(generatedRoot, "reverse-cache");
        const reverseInclude = join(reverseCache, "object-closures");
        if (layout === "reverse") newDirectory(reverseInclude);
        const nested = {
            ...relativeOptions,
            image: layout === "default" ? join(runtimeNative, "nested.exe") : join(generatedRoot, layout + ".exe"),
            cacheDir: layout === "default" ? null : layout === "reverse" ? reverseCache : join(runtimeNative, "nested-cache"),
            env: layout === "reverse" ? { ...isolatedEnv, INCLUDE: reverseInclude + ";" + env.INCLUDE } : isolatedEnv,
        };
        const runNested = async (step: string, expected: number) => {
            const result = await build(`generated-nested-${layout}-${step}`, expected, nested);
            assert.equal(result.msvc_generated_proof_hits ?? 0, 0);
            assert.ok(preprocessed(result) > 0);
            return result;
        };
        await runNested("cold", 42);
        await runNested("prime", 42);
        assert.equal((await runNested("warm", 42)).object_hits, additionalGeneratedUnits + 2);
        const edited = join(generatedSrc, "padding_0.zeo");
        const original = readFileSync(edited);
        try {
            writeFileSync(edited, "pub fn padding_0() -> i32 { return 1; }\n");
            assert.equal((await runNested("edit", 43)).object_misses, 1);
            writeFileSync(relativeShadow, generatedValue(1));
            await runNested("shadow", 44);
        } finally {
            writeFileSync(edited, original);
            if (existsSync(relativeShadow)) unlinkSync(relativeShadow);
        }
    }

    const relativeLinks = managedCacheFiles(relativeOptions.cacheDir).filter(path => path.endsWith(".img"));
    assert.equal(relativeLinks.length, 1);
    const heldLink = join(generatedRoot, "before-shadow.img");
    renameSync(relativeLinks[0], heldLink);
    const savedRace = await build("reject-shadow-after-saved-generated-proof", 42, {
        ...relativeOptions, env: { ...isolatedEnv, ZEO_TEST_MUTATION: "link-edit", ZEO_TEST_HEADER: relativeShadow },
        failure: changedInputs,
    });
    assert.equal(preprocessed(savedRace), 0);
    assert.equal(savedRace.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
    assert.deepEqual(linked(savedRace), [0, 1]);
    assert.equal(digest(relativeOptions.image), priorRelativeImage);
    assert.match(readFileSync(relativeShadow, "utf8"), /#define NESTED 21/);
    unlinkSync(relativeShadow);
    renameSync(heldLink, relativeLinks[0]);

    // Opening the existing output breaks the oplock at the unchanged-image
    // check. Keep the read blocked until the competing header exists.
    const editor = spawn(isolated.helper, ["--edit-on-image-open", relativeOptions.image, relativeShadow], {
        windowsHide: true, stdio: ["ignore", "pipe", "inherit"],
    });
    const editorExit = once(editor, "exit");
    try {
        const [ready] = await Promise.race([once(editor.stdout, "data"), editorExit.then(([exit]) => {
            throw new Error(`Image observation exited before readiness (${exit})`);
        })]);
        assert.equal(String(ready).trim(), "watching image");
        const unchangedRace = await build("reject-shadow-during-unchanged-image-check", 42, {
            ...relativeOptions, failure: changedInputs,
        });
        assert.deepEqual(await editorExit, [0, null]);
        assert.equal(unchangedRace.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
        assert.deepEqual(linked(unchangedRace), [1, 0]);
        assert.equal(digest(relativeOptions.image), priorRelativeImage);
        assert.match(readFileSync(relativeShadow, "utf8"), /#define NESTED 21/);
    } finally {
        if (editor.exitCode === null && editor.signalCode === null) editor.kill();
        if (existsSync(relativeShadow)) unlinkSync(relativeShadow);
    }

    const cachedImage = relativeLinks[0];
    const cachedImageMeta = cachedImage.replace(/\.img$/, ".meta");
    const savedMeta = readFileSync(cachedImageMeta, "utf8");
    const originalSize = statSync(cachedImage).size;
    // Keep the staged copy in progress long enough to observe its creation.
    const restoredSize = originalSize + 96 * 1024 * 1024;
    truncateSync(cachedImage, restoredSize);
    const metaFields = savedMeta.split("\n");
    metaFields[1] = digest(cachedImage);
    writeFileSync(cachedImageMeta, metaFields.join("\n"));
    let copyObserved = false;
    const imageWatcher = watch(generatedRoot, { recursive: true }, (_, name) => {
        if (copyObserved || !name || !/^\.zeo-build-[^\\/]+[\\/]image\.exe$/i.test(name)) return;
        const staged = statSync(join(generatedRoot, name), { throwIfNoEntry: false });
        if (!staged || staged.size >= restoredSize) return;
        copyObserved = true;
        writeFileSync(relativeShadow, generatedValue(1));
    });
    try {
        const copiedRace = await build("reject-shadow-during-cached-image-copy", 42, {
            ...relativeOptions, failure: changedInputs,
        });
        assert.ok(copyObserved, "the shadow must be written during the delayed copy");
        assert.equal(copiedRace.msvc_generated_proof_hits, additionalGeneratedUnits + 2);
        assert.deepEqual(linked(copiedRace), [1, 0]);
        assert.equal(digest(relativeOptions.image), priorRelativeImage);
    } finally {
        imageWatcher.close();
        truncateSync(cachedImage, originalSize);
        writeFileSync(cachedImageMeta, savedMeta);
        if (existsSync(relativeShadow)) unlinkSync(relativeShadow);
    }

    const savedCompiler = readFileSync(isolated.compiler);
    // A PE overlay changes the isolated tool's identity without changing the
    // options or preprocessing behavior of the real MSVC it forwards to.
    appendFileSync(isolated.compiler, Buffer.from([0]));
    try {
        const changedCompiler = { ...relativeOptions, image: join(generatedRoot, "changed-tool.exe") };
        const contextMiss = await build("generated-saved-proof-changed-msvc", 42, changedCompiler);
        assert.equal(contextMiss.msvc_generated_proof_hits, 0);
        assert.equal(contextMiss.object_misses, additionalGeneratedUnits + 2);
        assert.ok(preprocessed(contextMiss) > 0);
        await build("clean-generated-changed-msvc", 42, { ...changedCompiler, noCache: true });
    } finally {
        writeFileSync(isolated.compiler, savedCompiler);
    }

    // These producer faults require MSVC to run. The valid saved record would
    // bypass the producer completely.
    unlinkSync(relativeRecords[0]);
    for (const mode of ["duplicate-generated-marker", "early-generated-marker", "change-generated-span"]) {
        const malformed = await build(mode + "-replayed", 42, {
            ...relativeOptions, env: { ...isolatedEnv, ZEO_TEST_MUTATION: mode },
        });
        assert.equal(preprocessed(malformed), 5);
        assert.equal(digest(relativeOptions.image), priorRelativeImage);
    }
    const tick = join(generatedRoot, "capture-tick");
    await build("reject-later-generated-shadow", 42, {
        ...relativeOptions, env: { ...isolatedEnv, ZEO_TEST_MUTATION: "later-generated-shadow",
            ZEO_TEST_GENERATED_TICK: tick, ZEO_TEST_GENERATED_REPLACEMENT: replacement, ZEO_TEST_HEADER: relativeShadow },
        failure: changedInputs,
    });
    assert.equal(digest(relativeOptions.image), priorRelativeImage);
    assert.equal(readFileSync(relativeShadow, "utf8"), generatedValue(1));
    await build("recover-later-generated-shadow", 43, relativeOptions);
    await build("clean-later-generated-shadow", 43, {
        ...relativeOptions, noCache: true, image: join(generatedRoot, "clean-relative.exe"),
    });

    const beforeFinalEdit = digest(executable);
    const incremental = ["--incremental-link"];
    await build("header-edit-after-object-selection", 43, {
        env: { ...isolatedEnv, ZEO_TEST_MUTATION: "link-edit" }, cacheDir: isolatedCache,
        flags: incremental, failure: changedInputs,
    });
    assert.equal(digest(executable), beforeFinalEdit);
    assert.match(readFileSync(nested, "utf8"), /21/);
    writeFileSync(nested, "#define NESTED 20\n");
    assert.equal(nativePreprocessed(await build("restored-after-final-rejection", 43, { env: isolatedEnv, cacheDir: isolatedCache })), 2);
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
    assert.equal(nativePreprocessed(await build("warm-changed-resolved-compiler", 43, { env: isolatedEnv, cacheDir: backendCache })), 2);
    await build("clean-changed-resolved-compiler", 43, { env: isolatedEnv, noCache: true });

    const frontendCache = join(root, "frontend-cache");
    const rightCpp = join(root, "native/right/value.cpp");
    writeFileSync(rightCpp, 'extern "C" int right(void) { return 23; }\n');
    writeFileSync(manifest, originalManifest.replace("native/right/value.c", "native/right/value.cpp"));
    await build("cpp-frontend-control", 43, { env: isolatedEnv, cacheDir: frontendCache });
    const warmCpp = await build("warm-cpp-frontend", 43, { env: isolatedEnv, cacheDir: frontendCache });
    assert.equal(warmCpp.object_misses, 0);
    assert.equal(nativePreprocessed(warmCpp), 2);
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
    assert.equal(nativePreprocessed(await build("warm-long-source-replays", 43, { cacheDir: longSourceCache })), 4);
    assert.equal(sourceProofs(longSourceCache).length, 0);
    await build("clean-long-source-control", 43, { noCache: true });
    writeFileSync(manifest, originalManifest);
    writeFileSync(join(root, "native/left", stem + ".h"), "#define NESTED 20\n");
    writeFileSync(local, '#include "' + stem + '.h"\n#define LEFT NESTED\n');
    const longHeaderCache = join(root, "long-header-cache");
    await build("long-nested-header-replays", 43, { cacheDir: longHeaderCache });
    assert.equal(nativePreprocessed(await build("warm-long-nested-header-replays", 43, { cacheDir: longHeaderCache })), 4);
    assert.equal(sourceProofs(longHeaderCache).length, 0);
    await build("clean-long-nested-header-control", 43, { noCache: true });
    writeFileSync(local, '#include "nested_value.h"\n#define LEFT NESTED\n');

    const volatileCache = join(root, "volatile-cache");
    writeFileSync(leftSource, '#include "local_value.h"\nint left(void) { return LEFT + (stamp[0] == \'M\' ? 1 : 2); }\n');
    writeFileSync(local, '#include "nested_value.h"\n#define LEFT NESTED\nstatic const char stamp[] = __TIMESTAMP__;\n');
    const monday = new Date(2024, 0, 1, 12);
    const tuesday = new Date(2024, 0, 2, 12);
    utimesSync(local, monday, monday);
    assert.equal(nativePreprocessed(await build("volatile-macro-cold", 44, { cacheDir: volatileCache })), 4);
    assert.equal(nativePreprocessed(await build("volatile-macro-warm", 44, { cacheDir: volatileCache })), 4);
    assert.equal(sourceProofs(volatileCache).length, 0);
    await build("clean-volatile-macro-control", 44, { noCache: true });
    utimesSync(local, tuesday, tuesday);
    const timestampEdit = await build("volatile-macro-new-timestamp", 45, { cacheDir: volatileCache });
    assert.equal(nativePreprocessed(timestampEdit), 4);
    assert.equal(timestampEdit.object_misses, 1);
    await build("clean-volatile-macro-new-timestamp-control", 45, { noCache: true });
    writeFileSync(leftSource, savedLeft);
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
    assert.ok(sourceProofs(slotCache).length > 0);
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

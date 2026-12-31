import assert from "node:assert/strict";
import { accessSync, closeSync, constants, existsSync, lstatSync, mkdirSync, openSync, readFileSync, readSync,
    readdirSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { availableParallelism, cpus, release, totalmem } from "node:os";
import { basename, delimiter, dirname, join, resolve } from "node:path";
import { cli, command, digest, files, nativeCompiler, newDirectory, now, relativePath, runCli, sha256, UsageError, utc } from "../shared/harness.ts";
import type { CommandResult } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { countOption, exeSuffix, repo, textOption, windows } from "../shared/specialty.ts";
import { copyRuntimeTree, legacyRuntime, runtime } from "../shared/runtime_inputs.ts";
import { parseTrace } from "../build/build_trace.ts";
import { packageStageDeadline } from "./self_build_packages.ts";

const manifest = "compiler/package.toml";
const lock = "compiler/package.lock";
const identitySource = "compiler/src/build_identity/build_identity.zeo";
const guideSource = "compiler/src/driver/guide.zeo";
const source = "source";
const packages = "packages";
const cache = "cache";
const binary = "bin/zeo-dev" + exeSuffix;
const mode = ["--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system"];
const packageArgs = [source + "/" + manifest, "--target", "zeo-dev", "--locked", "--package-cache", packages];
const checkCache = "check-cache";
export const checkArgs = ["check", ...packageArgs, "--cache-dir", checkCache, "--explain", "--diagnostic-format=json"];
export const buildArgs = ["build", ...packageArgs, "--runtime-root", source, "--cache-dir", cache, "-o", binary,
    ...mode, "--timings", "--explain"];
export const archiveConfig = ["-c", "core.autocrlf=false", "-c", "core.eol=lf"];
const smokeSource = "fn main() -> i32 { return 6 * 7; }\n";

type Identity = { version: string; manifest_parser: string; language_surface: string };
type Scenario = {
    name: string; expected: Identity; edits: Record<string, string>;
};
type Step = (name: string, args: string[], deadline: number, env?: NodeJS.ProcessEnv) => Promise<CommandResult>;

function replaceOne(text: string, from: string, to: string) {
    assert.equal(text.split(from).length, 2, "Self-build edit anchor changed: " + from);
    return text.replace(from, to);
}

export function scenarios(identity: string, guide: string, sourceDigest: string, editCycle = false): Scenario[] {
    const version = identity.match(/^pub const VERSION: Text = "([^"]+)";$/m)?.[1];
    const parser = identity.match(/^const MANIFEST_PARSER: Text = "([0-9a-f]+)";$/m)?.[1];
    const surface = identity.match(/^const LANGUAGE_SURFACE: Text = "([0-9a-f]+)";$/m)?.[1];
    assert(version && parser && surface, "Self-build identity declarations changed");
    const [baseline, privateEdit, publicEdit] = ["baseline", "private", "public"]
        .map(name => sha256(sourceDigest + ":" + name).slice(0, 12));
    assert.equal(new Set([baseline, privateEdit, publicEdit, parser, surface]).size, 5, "Self-build markers collide");
    const oldParser = `const MANIFEST_PARSER: Text = "${parser}";`;
    const parserEdit = (marker: string) => replaceOne(identity, oldParser, `const MANIFEST_PARSER: Text = "${marker}";`);
    const cleanTree = { [identitySource]: editCycle ? identity : parserEdit(baseline), [guideSource]: guide };
    const baselineIdentity = { version, manifest_parser: editCycle ? parser : baseline, language_surface: surface };
    const privateIdentity = { ...baselineIdentity, manifest_parser: privateEdit };
    const privateTree = { ...cleanTree, [identitySource]: parserEdit(privateEdit) };
    const iteration = [
        { name: "fresh", expected: baselineIdentity, edits: cleanTree },
        { name: "unchanged", expected: baselineIdentity, edits: cleanTree },
        { name: "private-edit", expected: privateIdentity, edits: privateTree },
    ];
    if (editCycle) return iteration;
    const publicTree = {
        [identitySource]: replaceOne(replaceOne(privateTree[identitySource],
            "pub fn language_surface() -> Text<'static> {\n    return LANGUAGE_SURFACE;",
            "pub fn language_surface(marker: Text<'static>) -> Text<'static> {\n    return marker;"),
        "        language_surface(),", `        language_surface("${publicEdit}"),`),
        [guideSource]: replaceOne(guide, "build_identity.language_surface()", `build_identity.language_surface("${publicEdit}")`),
    };
    return [
        ...iteration,
        { name: "public-edit", expected: { ...privateIdentity, language_surface: publicEdit }, edits: publicTree },
        { name: "revert", expected: baselineIdentity, edits: cleanTree },
    ];
}

function requireStatus(name: string, result: CommandResult, expected: number | number[] = 0) {
    const exits = Array.isArray(expected) ? expected : [expected];
    const status = result.timeout ? "timed out" : result.interrupted ? "interrupted"
        : result.launch_error ? "launch failed" : exits.includes(result.exit as number) ? null : `exit ${result.exit}`;
    if (status) throw Error(`${name} ${status}; see ${name}.stderr.log and ${name}.stdout.log`);
    return result;
}

function outputDigest(path: string) {
    const stat = lstatSync(path, { throwIfNoEntry: false });
    assert(stat?.isFile() && stat.size > 0, "Expected a nonempty regular executable");
    return digest(path);
}

export function buildIdentity(stdout: string, path: string): Identity {
    const match = /^zeo ([^\r\n]+)\r?\nmanifest parser: ([0-9a-f]+)\r?\nlanguage surface: ([0-9a-f]+)\r?\nexecutable: ([^\r\n]+)\r?\n?$/.exec(stdout);
    assert(match, "Malformed compiler build identity");
    const actual = realpathSync(match[4]), expected = realpathSync(path);
    assert(windows ? actual.toLowerCase() === expected.toLowerCase() : actual === expected,
        "Build identity reported a different executable");
    return { version: match[1], manifest_parser: match[2], language_surface: match[3] };
}

export function cacheEvidence(stderr: string) {
    const lines = stderr.split(/\r?\n/);
    const records = lines.filter(line => line.startsWith('{"kind":"zeo.timings.v1"')).map(line => JSON.parse(line));
    assert.equal(records.length, 1, "Expected one zeo.timings.v1 record");
    const { success, counts, total_seconds, phases_seconds } = records[0];
    assert(success === true && counts && typeof counts === "object" && !Array.isArray(counts)
        && Object.values(counts).every(value => typeof value === "number" && Number.isSafeInteger(value) && value >= 0),
        "Invalid self-build timing counters");
    assert(typeof total_seconds === "number" && Number.isFinite(total_seconds) && total_seconds >= 0
        && phases_seconds && typeof phases_seconds === "object" && !Array.isArray(phases_seconds)
        && Object.values(phases_seconds).every(value => typeof value === "number" && Number.isFinite(value) && value >= 0),
        "Invalid self-build timing phases");
    const link = lines.find(line => /^summary: .*; link (reused|linked \((cold cache|artifact kind changed|profile changed|objects changed|inputs changed)\))$/.test(line));
    assert(counts.links > 0 || counts.reused_links > 0 || link, "Expected cache or rebuild evidence for the native link");
    const missReasons: Record<string, number> = {};
    for (const line of lines) {
        const reason = line.match(/^(?:object|specialization) .+: compiled; (input changed|profile changed|artifact kind changed)$/)?.[1];
        if (reason) missReasons[reason] = (missReasons[reason] ?? 0) + 1;
    }
    return {
        counts: counts as Record<string, number>,
        total_seconds: total_seconds as number,
        phases_seconds: phases_seconds as Record<string, number>,
        link: link?.split("; link ")[1] ?? null,
        object_miss_reasons: missReasons,
        checked_manifest_reused: lines.includes("load: reused checked source manifest;"),
    };
}

type CheckView = { mode: "production" | "tests"; prior: string; eligible: number; ineligible: number;
    eligible_hits: number; eligible_checks: number; stateful: number; resolver_ns: number; checker_ns: number };

export function checkEvidence(stdout: string): CheckView[] {
    const records = stdout.split(/\r?\n/).filter(line => line.startsWith('{"kind":"zeo.check.cache.v1",'))
        .map(line => JSON.parse(line) as CheckView);
    const views = new Set(records.map(record => record.mode));
    assert(records.length === 2 && views.has("production") && views.has("tests"),
        "Expected one production and one tests check cache record");
    return records.map(({ mode, prior, eligible, ineligible, eligible_hits, eligible_checks, stateful, resolver_ns, checker_ns }) => {
        assert(mode === "production" || mode === "tests", "Unexpected check view");
        assert([eligible, ineligible, eligible_hits, eligible_checks, stateful, resolver_ns, checker_ns]
            .every(value => Number.isSafeInteger(value) && value >= 0), "Invalid check cache record");
        assert(eligible > 0 && eligible_hits + eligible_checks > 0 && resolver_ns > 0 && checker_ns > 0,
            "Missing standalone check work");
        assert(stateful <= eligible && stateful <= eligible_checks, "Unexpected stateful check count");
        return { mode, prior, eligible, ineligible, eligible_hits, eligible_checks, stateful, resolver_ns, checker_ns };
    });
}

export async function buildTrace(stderr: string, reuse: ReturnType<typeof cacheEvidence>) {
    const trace = await parseTrace(stderr.split(/\r?\n/).filter(line => line.startsWith('{"kind":"zeo.build.trace.v1",')));
    assert(trace?.success && trace.critical_path_wall_ns > 0, "Expected successful build trace");
    const peak = trace.peak_native_compiles_in_flight;
    assert(peak !== undefined && Number.isSafeInteger(peak) && peak >= 0,
        "Expected observed native compile concurrency");
    assert.equal(trace.native_compiles_cancelled, 0, "Build cancelled native compile work");
    const countedObjects = (work: string) => ["objects", "native_source_objects", "cpp_adapter_objects", "cpp_source_objects"]
        .reduce((total, kind) => total + (reuse.counts[kind + "_" + work] ?? 0), 0);
    assert.equal(trace.object_misses, countedObjects("compiled"), "Trace and timings disagree on compiled objects");
    assert.equal(trace.object_hits, countedObjects("reused"), "Trace and timings disagree on reused objects");
    assert.equal(trace.link_misses, reuse.counts.links, "Trace and timings disagree on link invocations");
    assert.equal(trace.link_hits, reuse.counts.reused_links ?? 0, "Trace and timings disagree on link reuse");
    assert(trace.link_hits + trace.link_misses === 1 && reuse.link !== null
        && (reuse.link === "reused") === (trace.link_hits === 1), "Trace and explanation disagree on the link outcome");
    for (const [name, count, elapsed] of [["compile_c", trace.object_misses, reuse.phases_seconds.native_compile ?? 0],
        ["link", trace.link_misses, reuse.phases_seconds.link]] as const) {
        const phase = trace.phases[name];
        assert(phase && [phase.wall_ns, phase.calls, phase.child_samples, phase.child_missing]
            .every(value => Number.isSafeInteger(value) && value >= 0), "Missing or invalid trace phase " + name);
        assert(phase.calls === count && phase.child_samples + phase.child_missing === count,
            "Trace phase calls disagree with work counters for " + name);
        assert((phase.wall_ns > 0) === (count > 0) && elapsed !== undefined && elapsed >= phase.wall_ns / 1e9
            && (name === "link" || (elapsed > 0) === (count > 0)), "Trace and timings disagree on phase duration for " + name);
    }
    assert((peak > 0) === (trace.object_misses > 0) && peak <= trace.object_misses,
        "Native compile concurrency disagrees with actual work");
    return { ...trace, peak_native_compiles_in_flight: peak };
}

export function verifyEditCycleWork(name: string, trace: Awaited<ReturnType<typeof buildTrace>>,
    previous: string | null, output: string, nativeUnits: number) {
    assert.equal(trace.object_hits + trace.object_misses, nativeUnits, "Native unit count changed after " + name);
    if (name === "unchanged") {
        assert.equal(output, previous, "Unchanged build changed the output digest");
        assert(trace.object_hits > 0 && trace.link_hits > 0 && trace.object_misses === 0 && trace.link_misses === 0,
            "Unchanged build did not reuse native objects and link");
    } else {
        assert(trace.object_misses > 0 && trace.link_misses > 0 && trace.peak_native_compiles_in_flight > 0,
            "Expected native compile and link work for " + name);
        if (name === "fresh") assert.equal(trace.object_hits, 0, "Cold build reported native object reuse");
        if (name === "private-edit") assert.equal(trace.object_misses, 1, "Private edit did not compile exactly one native object");
    }
}

function verifyGuide(stdout: string, expected: Identity, name: string) {
    const value = JSON.parse(stdout);
    assert(value?.schema_version === 1 && value.topic === "overview", "Unexpected compiler guide schema");
    assert.equal(value.version, expected.version, "Unexpected guide version after " + name);
    assert.equal(value.language_surface, expected.language_surface, "Stale guide language surface after " + name);
    return value.language_surface as string;
}

function cacheState(path: string) {
    if (!existsSync(path)) return "absent";
    return readdirSync(path).length === 0 ? "empty" : "populated";
}

export type Sample = {
    name: string; expected_identity: Identity; edited_files: Record<string, string>;
    cache_before: string; toolchain_cache_before: string; output_before_sha256: string | null;
    cache_after?: string; toolchain_cache_after?: string; seconds?: number;
    build_exit?: number | null; build_timed_out?: true;
    check?: { seconds: number; exit: number | null; cache_before: string; cache_after?: string; stats?: ReturnType<typeof checkEvidence> };
    trace?: Awaited<ReturnType<typeof buildTrace>>;
    work_failure?: string;
    reuse?: ReturnType<typeof cacheEvidence>; output_sha256?: string; identity?: Identity;
    guide_language_surface?: string; smoke_exit?: number; verified: boolean;
};

export async function verifySampleOutput(directory: string, sample: Sample, execute: Step, env: NodeJS.ProcessEnv) {
    const { name, expected_identity: expected } = sample;
    const path = join(directory, binary);
    const executable = "./" + binary;
    const infoStep = name + "-build-info";
    const info = requireStatus(infoStep, await execute(infoStep, [executable, "--build-info"], 30, env));
    sample.identity = buildIdentity(info.stdout, path);
    assert.deepEqual(sample.identity, expected, "Unexpected executable identity after " + name);
    const guideStep = name + "-guide";
    const guide = requireStatus(guideStep, await execute(guideStep, [executable, "guide", "--format", "json"], 30, env));
    sample.guide_language_surface = verifyGuide(guide.stdout, expected, name);

    const probe = "probe-" + name + exeSuffix;
    const probeStep = name + "-probe-build";
    const probeEnv = { ...env, ZEO_TOOLCHAIN_CACHE_DIR: join(directory, "probe-toolchains") };
    requireStatus(probeStep, await execute(probeStep, [executable, "build", "probe.zeo", "--runtime-root", source,
        "--no-cache", "-o", probe, ...mode], 120, probeEnv));
    outputDigest(join(directory, probe));
    const runStep = name + "-probe-run";
    const run = await execute(runStep, ["./" + probe], 30, probeEnv);
    sample.smoke_exit = run.exit ?? undefined;
    requireStatus(runStep, run, 42);
    assert.equal(outputDigest(path), sample.output_sha256, "Compiler changed while being verified");
    sample.verified = true;
}

export async function runSamples(directory: string, seed: string, seedSha: string, sequence: Scenario[],
    samples: Sample[], execute: Step, timeout: number, env: NodeJS.ProcessEnv, checkpoint = () => {}, editCycle = false) {
    const path = join(directory, binary);
    const measuredCache = join(directory, cache);
    const measuredToolchainCache = env.ZEO_TOOLCHAIN_CACHE_DIR!;
    const standaloneCheckCache = join(directory, checkCache);
    const buildEnv = editCycle ? { ...env, ZEO_BUILD_TRACE: "1" } : env;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(join(directory, "probe.zeo"), smokeSource);
    const prior = samples.at(-1);
    assert(!prior || (prior.verified && prior.output_sha256), "Previous sample is not verified");
    let previous = prior?.output_sha256 ?? null;
    let nativeUnits = samples[0]?.trace ? samples[0].trace.object_hits + samples[0].trace.object_misses : undefined;
    for (const scenario of sequence) {
        const { name, expected, edits } = scenario;
        const editedFiles = Object.fromEntries(Object.entries(edits).map(([file, contents]) => [file, sha256(contents)]));
        for (const [file, contents] of Object.entries(edits)) {
            const target = join(directory, source, file);
            if (digest(target) !== editedFiles[file]) writeFileSync(target, contents);
        }
        const sample: Sample = {
            name, expected_identity: expected, edited_files: editedFiles, cache_before: cacheState(measuredCache),
            toolchain_cache_before: cacheState(measuredToolchainCache),
            output_before_sha256: existsSync(path) ? outputDigest(path) : null, verified: false,
        };
        samples.push(sample);
        assert.equal(sample.output_before_sha256, previous, "Output changed between self-build samples");
        assert.equal(sample.cache_before, previous === null ? "absent" : "populated", "Unexpected native cache state");
        if (previous === null) assert.equal(sample.toolchain_cache_before, "absent", "Toolchain cache is not fresh");

        if (editCycle) {
            const before = cacheState(standaloneCheckCache);
            assert.equal(before, previous === null ? "absent" : "populated", "Unexpected standalone check cache state");
            const step = name + "-check";
            console.log(`Self-build ${step} (${timeout}s limit)`);
            const result = await execute(step, [seed, ...checkArgs], timeout, env);
            sample.check = { seconds: result.seconds, exit: result.exit, cache_before: before };
            requireStatus(step, result);
            sample.check.stats = checkEvidence(result.stdout);
            sample.check.cache_after = cacheState(standaloneCheckCache);
            assert.equal(sample.check.cache_after, "populated", "Standalone check did not populate its cache");
            for (const view of sample.check.stats) {
                const expected = previous === null ? ["missing"] : name === "private-edit" ? ["loaded", "incompatible"] : ["loaded"];
                assert(expected.includes(view.prior), "Unexpected check cache load for " + view.mode);
                if (name === "fresh") assert.equal(view.eligible_hits, 0, "Cold check reported cache hits for " + view.mode);
                if (name === "unchanged") assert(view.eligible_hits > 0, "Unchanged check reused no definitions for " + view.mode);
            }
            assert.equal(cacheState(measuredCache), sample.cache_before, "Standalone check touched the native cache");
            assert.equal(cacheState(measuredToolchainCache), sample.toolchain_cache_before, "Standalone check touched the toolchain cache");
            console.log(`Self-build ${step} verified in ${result.seconds.toFixed(3)}s`);
            checkpoint();
        }
        console.log(`Self-build ${name} (${timeout}s limit)`);
        const build = await execute(name, [seed, ...buildArgs], timeout, buildEnv);
        sample.seconds = build.seconds;
        sample.build_exit = build.exit;
        sample.build_timed_out = build.timeout;
        requireStatus(name, build);
        sample.reuse = cacheEvidence(build.stderr);
        sample.cache_after = cacheState(measuredCache);
        sample.toolchain_cache_after = cacheState(measuredToolchainCache);
        assert.equal(sample.cache_after, "populated", "Self-build did not populate the native cache");

        sample.output_sha256 = outputDigest(path);
        if (editCycle) {
            sample.trace = await buildTrace(build.stderr, sample.reuse);
            nativeUnits ??= sample.trace.object_hits + sample.trace.object_misses;
            try {
                verifyEditCycleWork(name, sample.trace, previous, sample.output_sha256, nativeUnits);
            } catch (error) {
                if (!(error instanceof assert.AssertionError)) throw error;
                sample.work_failure = error.message;
            }
        } else {
            assert(sample.output_sha256 !== seedSha, "Self-build output is a copy of the seed");
        }
        if (name !== "unchanged") assert(sample.output_sha256 !== previous, "Stale output after " + name);
        await verifySampleOutput(directory, sample, execute, env);
        previous = sample.output_sha256;
        checkpoint();
        console.log(`Self-build ${name} output verified in ${sample.seconds.toFixed(3)}s`);
        if (sample.work_failure) console.error(`Self-build ${name} failed its work control: ${sample.work_failure}`);
    }
}

function inventory(directory: string, roots: string[]) {
    return Object.fromEntries(roots.flatMap(root => files(join(directory, root)))
        .map(path => [relativePath(directory, path), digest(path)]));
}

export function stageSeedRuntime(directory: string, sourceRuntime: string, seedRuntime: string) {
    if (sourceRuntime !== seedRuntime) {
        copyRuntimeTree(join(directory, sourceRuntime), join(directory, seedRuntime));
    }
    return inventory(directory, ["compiler", runtime, legacyRuntime]);
}

export async function verifyFinalInputs(directory: string, seed: string, seedSha: string, samples: Sample[],
    sourceHashes: Record<string, string>, packageHashes: Record<string, string>, verifyTools: () => Promise<void>) {
    assert.deepEqual(inventory(join(directory, source), ["compiler", runtime, legacyRuntime]), { ...sourceHashes, ...samples.at(-1)!.edited_files },
        "Source tree changed during the benchmark");
    assert.deepEqual(inventory(directory, [packages]), packageHashes, "Package contents changed during the benchmark");
    assert.equal(outputDigest(seed), seedSha, "Seed changed during the benchmark");
    await verifyTools();
    const failedWork = samples.find(sample => sample.work_failure);
    assert(!failedWork, failedWork?.work_failure);
}

function linuxFilesystem(directory: string) {
    const path = realpathSync(directory);
    const mounts = readFileSync("/proc/self/mountinfo", "utf8").trim().split("\n").map(line => {
        const [mount, filesystem] = line.split(" - ");
        return { path: mount.split(" ")[4].replace(/\\([0-7]{3})/g, (_, octal: string) =>
            String.fromCharCode(parseInt(octal, 8))), type: filesystem.split(" ")[0] };
    });
    return mounts.filter(m => path === m.path || path.startsWith(m.path === "/" ? "/" : m.path + "/"))
        .sort((a, b) => b.path.length - a.path.length)[0]?.type;
}

function environment(directory: string) {
    const { platform, arch } = process;
    const linux = platform === "linux";
    const wsl = linux && /microsoft|wsl/i.test(release());
    assert(((windows || linux) && arch === "x64") || (platform === "darwin" && arch === "arm64"),
        "Expected Windows x64, Linux x64 or macOS arm64");
    const filesystem = linux ? linuxFilesystem(directory) : null;
    if (wsl) assert(filesystem === "ext4" && /wsl2|microsoft-standard/i.test(release()),
        "Use a WSL2 output directory on its Linux ext4 filesystem");
    return { platform, arch, release: release(), wsl, filesystem, cpu: cpus()[0]?.model ?? null,
        logical_cpus: cpus().length, available_parallelism: availableParallelism(), memory_bytes: totalmem() };
}

function tool(name: string) {
    const filename = windows && !/\.exe$/i.test(name) ? name + ".exe" : name;
    const dirs = /[/\\]/.test(name) ? [""] : (process.env.PATH ?? "").split(delimiter).filter(Boolean);
    for (const directory of dirs) {
        const path = resolve(directory, filename);
        if (!statSync(path, { throwIfNoEntry: false })?.isFile()) continue;
        try {
            accessSync(path, constants.X_OK);
            return path;
        } catch {
            continue;
        }
    }
    throw Error("Required executable unavailable: " + basename(filename));
}

const nativeEnvNames = [
    "PATH", "CC", "CXX", "INCLUDE", "EXTERNAL_INCLUDE", "LIB", "LIBPATH", "VCINSTALLDIR", "VCToolsInstallDir",
    "VCToolsVersion", "WindowsSdkDir", "WindowsSDKVersion", "UCRTVersion", "UniversalCRTSdkDir", "VSCMD_ARG_TGT_ARCH",
    "CPATH", "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH", "OBJC_INCLUDE_PATH", "LIBRARY_PATH", "COMPILER_PATH", "GCC_EXEC_PREFIX",
    "SDKROOT", "DEVELOPER_DIR", "MACOSX_DEPLOYMENT_TARGET", "IPHONEOS_DEPLOYMENT_TARGET", "TVOS_DEPLOYMENT_TARGET",
    "WATCHOS_DEPLOYMENT_TARGET", "XROS_DEPLOYMENT_TARGET", "CFLAGS", "CPPFLAGS", "CXXFLAGS", "LDFLAGS", "RCFLAGS",
    "CL", "_CL_", "LINK", "_LINK_", "CCC_OVERRIDE_OPTIONS", "SOURCE_DATE_EPOCH", "LC_ALL", "LC_CTYPE", "LANG",
    "HOME", "CFFIXED_USER_HOME", "LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH", "CCACHE_DISABLE",
];

export function buildEnvironment(parent: NodeJS.ProcessEnv, scratch: string) {
    const temp = join(scratch, "tmp");
    const overrides = { ZEO_TOOLCHAIN_CACHE_DIR: join(scratch, "toolchains"), ZEO_BUILD_TRACE: "0",
        ZEO_BUILD_TRACE_PROGRESS: "0", ZEO_BUILD_TRACE_RESOURCES: "0",
        TMPDIR: temp, TMP: temp, TEMP: temp, CCACHE_DISABLE: "1" };
    const excluded = new Set([...Object.keys(overrides), "ZEO_CACHE_MAX_BYTES", "ZEO_CACHE_MAX_ENTRIES",
        "ZEO_NATIVE_JOBS", "ZEO_NATIVE_COMPILE_CHILD"]);
    const env = Object.fromEntries(Object.entries(parent).filter(([key]) => !excluded.has(key.toUpperCase())));
    return { ...env, ...overrides };
}

export function nativeEnvironmentFingerprint(env: NodeJS.ProcessEnv) {
    const lookup = windows ? Object.fromEntries(Object.entries(env).map(([key, value]) => [key.toUpperCase(), value])) : env;
    const fingerprints = nativeEnvNames.map(name => {
        const value = lookup[windows ? name.toUpperCase() : name];
        return [name, value === undefined ? null : sha256(value)] as const;
    });
    return { sha256: sha256(JSON.stringify(fingerprints)), variables: Object.fromEntries(fingerprints) };
}

export function directNativeTool(path: string) {
    const underlying = realpathSync(path);
    assert(!/^(ccache|sccache|clcache|distcc|icecc)(\.exe)?$/i.test(basename(underlying)),
        "Select a native driver executable instead of a compiler cache or distributed wrapper");
    const header = Buffer.alloc(4);
    const descriptor = openSync(underlying, "r");
    try {
        readSync(descriptor, header);
    } finally {
        closeSync(descriptor);
    }
    assert(/^(4d5a|7f454c46|(?:cffaedfe|feedfacf|cefaedfe|feedface|cafebabe|bebafeca|cafebabf|bfbafeca))/.test(header.toString("hex")),
        "Select a native tool binary instead of a script wrapper");
    return path;
}

export async function appleCompiler(selected: string, resolveShim: (name: string) => Promise<string>) {
    const isShim = (path: string) => ["/usr/bin/cc", "/usr/bin/clang", "/usr/bin/gcc"].includes(path);
    const canonical = isShim(selected) ? selected : realpathSync(selected);
    const shim = isShim(canonical) ? canonical : null;
    return shim ? resolveShim(basename(shim)) : selected;
}

export function configureBenchmarkCompiler(env: NodeJS.ProcessEnv, compiler: string, useWindowsDiscovery: boolean) {
    const override = Object.keys(env).find(key => (useWindowsDiscovery ? key.toUpperCase() : key) === "CC");
    if (useWindowsDiscovery && override === undefined) return true;
    if (override !== undefined && override !== "CC") delete env[override];
    env.CC = compiler;
    return false;
}

async function prepareTools(execute: Step, env: NodeJS.ProcessEnv) {
    const selected = directNativeTool(tool(nativeCompiler()));
    const probe = async (name: string, args: string[], exits: number | number[] = 0) =>
        requireStatus(name, await execute(name, args, 30, env), exits);
    const xcrun = process.platform === "darwin" ? tool("xcrun") : null;
    let sdk: unknown = null;
    if (xcrun) {
        env.SDKROOT = (await probe("sdk-path", [xcrun, "--sdk", "macosx", "--show-sdk-path"])).stdout.trim();
        sdk = { macos: (await probe("sdk-version", [xcrun, "--sdk", "macosx", "--show-sdk-version"])).stdout.trim() };
    }
    const resolveCompiler = (step: string) => xcrun
        ? appleCompiler(selected, async name => (await probe(step, [xcrun, "--find", name])).stdout.trim())
        : Promise.resolve(selected);
    const cc = directNativeTool(await resolveCompiler("cc-path"));
    if (windows) assert(/^(cl|clang-cl)\.exe$/i.test(basename(cc)) && env.VSCMD_ARG_TGT_ARCH === "x64",
        "Configure the MSVC x64 SDK and select cl or clang-cl");
    const useDiscoveredMsvc = configureBenchmarkCompiler(env, cc, windows);
    const ccInfo = await probe("cc-version", [cc, windows && /^cl\.exe$/i.test(basename(cc)) ? "/Bv" : "--version"], windows ? [0, 2] : 0);
    const ccVersion = (ccInfo.stdout + "\n" + ccInfo.stderr).split(/\r?\n/)
        .find(line => /\bversion\b|\bGCC\b|\bUbuntu\b|\bDebian\b|\bcc \(/i.test(line));
    assert(ccVersion, "Native compiler did not report its version");
    let linker: string, linkerVersion: string;
    if (windows) {
        const sibling = join(dirname(cc), "link.exe");
        if (useDiscoveredMsvc) assert(existsSync(sibling), "The discovered MSVC compiler needs its adjacent system linker");
        linker = directNativeTool(tool(existsSync(sibling) ? sibling : "link.exe"));
        const info = await probe("linker-version", [linker, "/?"], [0, 1100]);
        linkerVersion = (info.stdout + "\n" + info.stderr).split(/\r?\n/).find(line => /Linker Version/i.test(line)) ?? "";
        assert(env.VCToolsVersion && env.WindowsSDKVersion, "MSVC and Windows SDK versions are required");
        sdk = { msvc: env.VCToolsVersion, windows: env.WindowsSDKVersion.replace(/[\\/]+$/, "") };
    } else if (xcrun) {
        linker = directNativeTool(tool((await probe("linker-path", [xcrun, "--find", "ld"])).stdout.trim()));
        const info = await probe("linker-version", [linker, "-v"], [0, 1]);
        linkerVersion = (info.stdout + "\n" + info.stderr).split(/\r?\n/).find(line => /PROJECT:|\bversion\b/i.test(line)) ?? "";
    } else {
        linker = directNativeTool(tool((await probe("linker-path", [cc, "-print-prog-name=ld"])).stdout.trim()));
        linkerVersion = (await probe("linker-version", [linker, "--version"])).stdout.split(/\r?\n/)[0];
    }
    assert(linkerVersion, "Native linker did not report its version");
    const identities = () => ({
        cc_selection: { file: basename(selected), sha256: digest(selected) },
        cc: { file: basename(cc), sha256: digest(cc), version: ccVersion },
        linker: { file: basename(linker), sha256: digest(linker), version: linkerVersion },
    });
    const pinned = identities();
    return {
        initial: { ...pinned, sdk, node: process.version, environment: nativeEnvironmentFingerprint(env) },
        async verify() {
            assert.equal(directNativeTool(tool(nativeCompiler())), selected, "Native compiler selection changed during the benchmark");
            assert.equal(await resolveCompiler("cc-path-final"), cc, "Selected Apple compiler changed during the benchmark");
            assert.deepEqual(identities(), pinned, "Native tools changed during the benchmark");
        },
    };
}

export async function stagePackages(execute: Step, lockFile: string, packageCache: string, staged: string, env: NodeJS.ProcessEnv) {
    requireStatus("stage-packages", await execute("stage-packages", [process.execPath,
        join(import.meta.dirname, "self_build_packages.ts"), lockFile, packageCache, staged], packageStageDeadline, env));
}

type RunStatus = { status: string; failure: string | null; scratch_retained: boolean };

export async function runInScratch(output: string, report: RunStatus, paths: [string, string][], work: (scratch: string) => Promise<void>) {
    newDirectory(output);
    const scratch = join(output, "scratch");
    const reportPath = join(output, "report.json");
    try {
        mkdirSync(scratch);
        await work(scratch);
        report.status = "passed";
    } catch (error) {
        report.status = "failed";
        const message = error instanceof Error ? error.message : String(error);
        report.failure = [[scratch, "<scratch>"], ...paths, [output, "<output>"]]
            .reduce((text, [path, label]) => text.replace(new RegExp(RegExp.escape(path), windows ? "gi" : "g"), label), message);
        console.error("Self-build failed. See " + reportPath);
    } finally {
        try {
            if (!report.scratch_retained) rmSync(scratch, { recursive: true, force: true, maxRetries: 3 });
        } catch {
            report.status = "failed";
            report.failure ??= "Could not remove the owned scratch directory";
            report.scratch_retained = true;
        }
        save(reportPath, report);
    }
    if (report.status === "passed") console.log("Self-build report saved to " + reportPath);
    return Number(report.status !== "passed");
}

await runCli(import.meta.main, async () => {
    const args = cli("src/self-host/self_build.ts --seed PATH --seed-sha256 SHA256 --seed-revision COMMIT --package-cache DIR " +
        "--output DIR --notes TEXT [--timeout SECONDS] [--keep-scratch] [--trace-edit-cycle]", {
        seed: textOption, "seed-sha256": textOption, "seed-revision": textOption, "package-cache": textOption,
        output: textOption, notes: textOption, timeout: countOption(1800, 1, 86_400), "keep-scratch": { type: "boolean" },
        "trace-edit-cycle": { type: "boolean" },
    });
    if (!args) return 0;
    const seed = realpathSync(resolve(args.required("seed")));
    const seedSha = args.required("seed-sha256").toLowerCase();
    const seedRevision = args.required("seed-revision").toLowerCase();
    const packageCache = resolve(args.required("package-cache"));
    const output = resolve(args.required("output"));
    const notes = args.required("notes");
    const timeout = Number(args.required("timeout"));
    const editCycle = args.flags.has("trace-edit-cycle");
    if (!/^[0-9a-f]{64}$/.test(seedSha) || !/^[0-9a-f]{40}$/.test(seedRevision)) {
        throw new UsageError("Supply the seed SHA-256 and full source commit");
    }
    const reportPath = join(output, "report.json");
    const samples: Sample[] = [];
    const report = {
        schema: "zeo.self-build.v1", started_at: utc(), notes, samples, status: "running", failure: null as string | null,
        sequence: editCycle ? "traced edit cycle" : "five scenarios",
        build_argv: ["<seed>", ...buildArgs], check_argv: editCycle ? ["<seed>", ...checkArgs] : null,
        workers: { policy: "seed default with job overrides cleared",
            observed: editCycle ? "per-build peak native compiles in flight" : "unmeasured" },
        diagnostics: { check: editCycle ? "explain with JSON diagnostics, no build trace" : null,
            build: editCycle ? "timings, explain and build trace without progress or resource sampling" : "timings and explain" },
        runtime_checks: "on", wall_time: "seed process launch through exit and captured stream closure",
        cache_configuration: { package_store: "offline-validated snapshot", toolchain_store: "isolated", external: "direct native tools",
            limits: "seed defaults", filesystem_cache: "uncontrolled" },
        timeout_seconds: timeout, scratch_retained: args.flags.has("keep-scratch"),
        host: null as ReturnType<typeof environment> | null, tools: {} as Record<string, unknown>,
        seed: { declared_source_revision: seedRevision, sha256: seedSha, identity: null as Identity | null },
        inputs: {} as Record<string, unknown>,
    };
    return runInScratch(output, report, [[seed, "<seed>"], [packageCache, "<package-cache>"]], async scratch => {
        async function execute(name: string, argv: string[], limit: number, env?: NodeJS.ProcessEnv, cwd = scratch) {
            const start = now();
            const timedSample = argv[0] === seed && (argv[1] === "build" || argv[1] === "check");
            const progress = timedSample ? setInterval(() => console.log(`Self-build ${name} running for ${Math.floor(now() - start)}s`),
                30_000).unref() : undefined;
            const result = await command(argv, limit, env, undefined, { cwd, recordInterrupt: true })
                .finally(() => clearInterval(progress));
            writeFileSync(join(output, name + ".stdout.log"), result.stdout);
            writeFileSync(join(output, name + ".stderr.log"), result.stderr);
            return result;
        }
        report.host = environment(scratch);
        const nativeTemp = join(scratch, "tmp");
        mkdirSync(nativeTemp);
        const env = buildEnvironment(process.env, scratch);
        assert.equal(outputDigest(seed), seedSha, "Seed SHA-256 mismatch");
        const info = requireStatus("seed-build-info", await execute("seed-build-info", [seed, "--build-info"], 30, env));
        report.seed.identity = buildIdentity(info.stdout, seed);
        const fetchHelp = requireStatus("seed-fetch-help", await execute("seed-fetch-help", [seed, "fetch", "--help"], 30, env));
        assert(fetchHelp.stdout.includes("Refresh package.lock offline from installed source packages"),
            "Expected a self-hosted seed with offline fetch");

        const tools = await prepareTools(execute, env);
        report.tools = tools.initial;
        const gitTool = tool("git"), tar = tool("tar");
        const git = async (name: string, argv: string[]) =>
            requireStatus(name, await execute(name, [gitTool, ...archiveConfig, ...argv], 120, undefined, repo));
        report.tools.git = (await git("git-version", ["--version"])).stdout.trim();
        report.tools.tar = requireStatus("tar-version", await execute("tar-version", [tar, "--version"], 30))
            .stdout.split(/\r?\n/)[0];
        const ref = editCycle ? seedRevision : "HEAD";
        const revision = (await git("revision", ["rev-parse", "--verify", ref + "^{commit}"])).stdout.trim();
        const runtimeAt = async (name: string, commit: string) => {
            const result = await git(name, ["ls-tree", "-d", "--name-only", commit, "--", runtime]);
            return result.stdout.trim() === runtime ? runtime : legacyRuntime;
        };
        const sourceRuntime = await runtimeAt("source-runtime-layout", revision);
        const seedRuntime = revision === seedRevision ? sourceRuntime : await runtimeAt("seed-runtime-layout", seedRevision);
        const archive = join(scratch, "source.tar");
        await git("archive", ["archive", "--format=tar", "--output", archive, revision, "compiler", sourceRuntime]);
        mkdirSync(join(scratch, source));
        requireStatus("extract", await execute("extract", [tar, "-xf", "source.tar", "-C", source], 120));
        const sourceDir = join(scratch, source);
        const sourceHashes = inventory(sourceDir, ["compiler", sourceRuntime]);
        const stagedHashes = stageSeedRuntime(sourceDir, sourceRuntime, seedRuntime);
        await stagePackages(execute, join(sourceDir, lock), packageCache, join(scratch, packages), env);
        const packageHashes = inventory(scratch, [packages]);
        assert(Object.keys(packageHashes).length > 0, "Expected an installed package cache");
        const sourceDigest = sha256(JSON.stringify(sourceHashes));
        const sequence = scenarios(readFileSync(join(sourceDir, identitySource), "utf8"),
            readFileSync(join(sourceDir, guideSource), "utf8"), sourceDigest, editCycle);
        if (editCycle) {
            assert.deepEqual(report.seed.identity, sequence[0].expected, "Seed build identity differs from its source archive");
            assert.notEqual(report.seed.identity.manifest_parser, sequence[2].expected.manifest_parser,
                "Seed already contains the private edit marker");
        } else {
            assert(sequence.every(s => s.expected.manifest_parser !== report.seed.identity?.manifest_parser),
                "Seed already contains a benchmark marker");
        }
        report.inputs = { revision, source_archive_sha256: digest(archive), source_sha256: sourceHashes, package_sha256: packageHashes,
            runtime_path: sourceRuntime, seed_runtime_path: seedRuntime,
            source_inventory_sha256: sourceDigest, package_inventory_sha256: sha256(JSON.stringify(packageHashes)),
            manifest_sha256: sourceHashes[manifest], lock_sha256: sourceHashes[lock], probe_sha256: sha256(smokeSource),
            harness_sha256: Object.fromEntries(["self_build.ts", "self_build_packages.ts", "../build/build_trace.ts",
                "../shared/harness.ts", "../shared/report_paths.ts", "../shared/runtime_inputs.ts", "../shared/specialty.ts"]
                .map(file => [basename(file), digest(join(import.meta.dirname, file))])) };
        requireStatus("fetch", await execute("fetch", [seed, "fetch", source + "/" + manifest, "--package-cache", packages], 120, env));
        assert.equal(digest(join(sourceDir, lock)), sourceHashes[lock], "Offline fetch changed the pinned lockfile");
        save(reportPath, report);

        await runSamples(scratch, seed, seedSha, sequence, samples, execute, timeout, env, () => save(reportPath, report), editCycle);
        await verifyFinalInputs(scratch, seed, seedSha, samples, stagedHashes, packageHashes, tools.verify);
    });
});

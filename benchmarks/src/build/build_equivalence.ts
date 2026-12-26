import { existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import { cpus, machine } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { UsageError, benchmarkSignal, cli, command, digest, files, median, newDirectory, readJson, relativePath, runCli, sha256, utc } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { choiceOption, countOption, host, outputOptions, repo, requireExit, textOption, windows, writeText } from "../shared/specialty.ts";

export const LANGUAGES = ["zeo", "rust", "go"] as const;
export const CASES = ["cold", "unchanged", "private-body", "public-signature"] as const;
export const ROTATIONS = [LANGUAGES, ["rust", "go", "zeo"], ["go", "zeo", "rust"]] as const;
type Language = typeof LANGUAGES[number];
type Scenario = typeof CASES[number];
type ToolPaths = Record<"zeo" | "go" | "rustc" | "cargo" | "native", string>;
type Patch = { file: string; before: string; after: string };
type Sources = Record<string, string>;
const editNode = "node_l3_n00", layers = 8, width = 16, seed = 7;
const nativeOverrides = ["CC", "CL", "_CL_", "CFLAGS", "LINK", "_LINK_"];
const goModule = "example.com/zeo-build-equivalence";

export function hostConfig(platform = process.platform) {
    if (platform !== "linux" && platform !== "win32") throw new Error("supported hosts are Windows x64 and Linux x64");
    const windows = platform === "win32";
    const rustTarget = windows ? "x86_64-pc-windows-msvc" : "x86_64-unknown-linux-gnu";
    return { platform: windows ? "windows" : "linux", rust_target: rustTarget, rust_toolchain: "1.91.1-" + rustTarget,
        go_os: windows ? "windows" : "linux", exe_suffix: windows ? ".exe" : "", native_default: windows ? "cl" : "cc" };
}

export function stableHash(value: unknown): string {
    const canonical = (item: unknown): unknown => {
        if (Array.isArray(item)) return item.map(canonical);
        if (item === null || typeof item !== "object") return item;
        return Object.fromEntries(Object.keys(item).sort().map(key => [key, canonical((item as Record<string, unknown>)[key])]));
    };
    return sha256(JSON.stringify(canonical(value)));
}

function canonicalGraph() {
    const id = (layer: number, index: number) => `node_l${layer}_n${String(index).padStart(2, "0")}`;
    const nodes = Array.from({ length: layers * width }, (_, position) => {
        const layer = Math.floor(position / width), index = position % width;
        return { id: id(layer, index), layer, index,
            dependencies: layer === 0 ? [] : [id(layer - 1, index), id(layer - 1, (index + 5) % width)],
            multiplier: 2 * (position % 31) + 3, addend: position * 17 + 11 };
    });
    return { layers, width, nodes, root: { id: "app", dependencies: Array.from({ length: width }, (_, index) => id(layers - 1, index)) } };
}

type Graph = ReturnType<typeof canonicalGraph>;
type Node = Graph["nodes"][number];
export function oracle(graph: Graph, initial = seed): number {
    const values = new Map<string, number>();
    for (const node of graph.nodes) {
        const [left, right] = node.dependencies;
        const combined = left === undefined ? initial : (values.get(left)! + values.get(right)!) >>> 0;
        values.set(node.id, (Math.imul(combined, node.multiplier) + node.addend) >>> 0);
    }
    return graph.root.dependencies.reduce((sum, id) => (sum + values.get(id)!) >>> 0, 0);
}

const eachLanguage = <T,>(create: (language: Language) => T) =>
    Object.fromEntries(LANGUAGES.map(language => [language, create(language)])) as Record<Language, T>;
const eachCase = <T,>(create: (scenario: Scenario) => T) =>
    Object.fromEntries(CASES.map(scenario => [scenario, create(scenario)])) as Record<Scenario, T>;
const uses = (deps: string[]) => deps.map(id => `use ${id};\n`).join("");
const imports = (deps: string[]) => deps.map(id => `\t"${goModule}/${id}"\n`).join("");
const nodeCall = (language: Language, node: string, args: string | number) =>
    `${node}${language === "rust" ? "::" : "."}${language === "go" ? "Run" : "run"}(${args})`;

function renderNode(language: Language, node: Node): string {
    const deps = node.dependencies;
    const [left, right] = deps.map(id => nodeCall(language, id, "value"));
    switch (language) {
        case "zeo": {
            const expression = deps.length ? `intrinsic.num.wrapping_add(${left}, ${right})` : "value";
            return `use intrinsic;\n${uses(deps)}pub fn run(value: u32) -> u32 {\n    const combined: u32 = ${expression};\n`
                + `    return intrinsic.num.wrapping_add(intrinsic.num.wrapping_mul(combined, ${node.multiplier}), ${node.addend});\n}\n`;
        }
        case "rust": {
            const expression = deps.length ? `${left}.wrapping_add(${right})` : "value";
            return `${uses(deps)}pub fn run(value: u32) -> u32 {\n    let combined = ${expression};\n`
                + `    combined.wrapping_mul(${node.multiplier}).wrapping_add(${node.addend})\n}\n`;
        }
        case "go": {
            const importBlock = deps.length ? `import (\n${imports(deps)})\n\n` : "";
            const expression = deps.length ? `${left} + ${right}` : "value";
            return `package ${node.id}\n\n${importBlock}func Run(value uint32) uint32 {\n`
                + `\tcombined := ${expression}\n\treturn combined*${node.multiplier} + ${node.addend}\n}\n`;
        }
    }
}

function renderApp(language: Language, deps: string[], expected: number): string {
    const lines = (body: (call: string) => string) => deps.map(id => body(nodeCall(language, id, seed))).join("\n");
    switch (language) {
        case "zeo":
            return `use intrinsic;\n${uses(deps)}fn main() -> i32 {\n    var result: u32 = 0;\n`
                + `${lines(call => `    result = intrinsic.num.wrapping_add(result, ${call});`)}\n`
                + `    if result == ${expected} { return 42; }\n    return 1;\n}\n`;
        case "rust":
            return `${uses(deps)}fn main() {\n    let mut result: u32 = 0;\n`
                + `${lines(call => `    result = result.wrapping_add(${call});`)}\n`
                + `    std::process::exit(if result == ${expected} { 42 } else { 1 });\n}\n`;
        case "go":
            return `package main\n\nimport (\n${imports(deps)}\t"os"\n)\n\nfunc main() {\n\tvar result uint32\n`
                + `${lines(call => `\tresult += ${call}`)}\n\tif result == ${expected} {\n\t\tos.Exit(42)\n\t}\n\tos.Exit(1)\n}\n`;
    }
}

function rustManifest(id: string, deps: string[]): string {
    return `[package]\nname = "${id}"\nversion = "0.0.0"\nedition = "2024"\n\n[dependencies]\n`
        + deps.map(dep => `${dep} = { path = "../${dep}" }\n`).join("");
}

function rustLock(graph: Graph): string {
    const packages = [{ id: "build_equivalence_app", dependencies: graph.root.dependencies }, ...graph.nodes];
    return "# This file is automatically @generated by the benchmark generator.\nversion = 4\n"
        + packages.map(({ id, dependencies }) => {
            const list = dependencies.toSorted().map(dep => ` "${dep}",\n`).join("");
            return `\n[[package]]\nname = "${id}"\nversion = "0.0.0"\n${list ? `dependencies = [\n${list}]\n` : ""}`;
        }).join("");
}

function applyPatch(sources: Sources, { file, before, after }: Patch): void {
    const parts = sources[file].split(before);
    if (parts.length !== 2) throw new Error(`edit match count differs: ${file}: ${before}`);
    sources[file] = parts.join(after);
}

function hashSources(sources: Sources): Sources {
    return Object.fromEntries(Object.keys(sources).sort().map(path => [path, sha256(sources[path])]));
}

export function generate(output: string, cfg = hostConfig()) {
    newDirectory(output);
    const graph = canonicalGraph();
    const expected = oracle(graph);
    const { multiplier, addend } = graph.nodes.find(node => node.id === editNode)!;
    const consumers = [...graph.nodes, graph.root].filter(node => node.dependencies.includes(editNode)).map(node => node.id);
    const paths = eachLanguage(language => {
        const nodePath = (id: string) => ({ zeo: `${id}/node.zeo`, rust: `${id}/src/lib.rs`, go: `${id}/node.go` })[language];
        const appPath = { zeo: "main.zeo", rust: "app/src/main.rs", go: "app/main.go" };
        return { ...Object.fromEntries(graph.nodes.map(({ id }) => [id, nodePath(id)])), app: appPath[language] } as Sources;
    });
    const sources = eachLanguage<Sources>(language => Object.fromEntries([
        ...graph.nodes.map(node => [paths[language][node.id], renderNode(language, node)]),
        [paths[language].app, renderApp(language, graph.root.dependencies, expected)],
    ]));
    const privateEdits = {
        zeo: [`intrinsic.num.wrapping_add(intrinsic.num.wrapping_mul(combined, ${multiplier}), ${addend})`,
            `intrinsic.num.wrapping_add(${addend}, intrinsic.num.wrapping_mul(combined, ${multiplier}))`],
        rust: [`combined.wrapping_mul(${multiplier}).wrapping_add(${addend})`, `${addend}u32.wrapping_add(combined.wrapping_mul(${multiplier}))`],
        go: [`combined*${multiplier} + ${addend}`, `${addend} + combined*${multiplier}`],
    };
    const publicEdits = {
        zeo: [["run(value: u32)", "run(value: u32, adjustment: u32)"],
            [`${addend});`, `intrinsic.num.wrapping_add(${addend}, adjustment));`]],
        rust: [["run(value: u32)", "run(value: u32, adjustment: u32)"],
            [`wrapping_add(${addend})`, `wrapping_add(${addend}).wrapping_add(adjustment)`]],
        go: [["Run(value uint32)", "Run(value uint32, adjustment uint32)"],
            [` + ${addend}`, ` + ${addend} + adjustment`]],
    };
    const patches = eachLanguage(language => {
        const file = paths[language][editNode];
        const [before, after] = privateEdits[language];
        return { cold: [], unchanged: [], "private-body": [{ file, before, after }],
            "public-signature": [
                ...publicEdits[language].map(([before, after]) => ({ file, before, after })),
                ...consumers.map(id => ({ file: paths[language][id],
                    before: nodeCall(language, editNode, "value"), after: nodeCall(language, editNode, "value, 0") })),
            ],
        } satisfies Record<Scenario, Patch[]>;
    });

    for (const language of LANGUAGES) {
        for (const [relative, content] of Object.entries(sources[language])) writeText(join(output, language, relative), content);
    }
    const members = [...graph.nodes.map(node => node.id), "app"].map(id => `    "${id}",\n`).join("");
    writeText(join(output, "rust/Cargo.toml"), `[workspace]\nresolver = "3"\nmembers = [\n${members}]\n\n`
        + "[profile.dev]\nopt-level = 3\nlto = false\nincremental = true\ncodegen-units = 1\noverflow-checks = true\ndebug = 1\n");
    writeText(join(output, "rust/Cargo.lock"), rustLock(graph));
    for (const node of graph.nodes) writeText(join(output, "rust", node.id, "Cargo.toml"), rustManifest(node.id, node.dependencies));
    writeText(join(output, "rust/app/Cargo.toml"), rustManifest("build_equivalence_app", graph.root.dependencies));
    writeText(join(output, "go/go.mod"), `module ${goModule}\n\ngo 1.27\n`);
    const manifest = {
        schema: "zeo.build-equivalence-fixture.v1", graph, graph_sha256: stableHash(graph), expected_u32: expected, expected_exit: 42,
        edit_node: editNode, edit_node_direct_consumers: consumers, cases: CASES, patches,
        changed_semantic_sources: eachCase(scenario => eachLanguage(language =>
            [...new Set(patches[language][scenario].map(patch => patch.file))].sort())),
        scenario_source_sha256: eachCase(scenario => eachLanguage(language => {
            const copy = { ...sources[language] };
            for (const patch of patches[language][scenario]) applyPatch(copy, patch);
            return hashSources(copy);
        })),
        languages: eachLanguage(language => {
            const directory = join(output, language);
            const extras = files(directory).map(path => relativePath(directory, path)).filter(path => !(path in sources[language]));
            return {
                semantic_source_nodes: Object.keys(sources[language]).length, semantic_paths: paths[language],
                baseline_source_sha256: hashSources(sources[language]),
                representational_files: Object.fromEntries(extras.map(path => [path, digest(join(directory, path))])),
            };
        }),
        settings: {
            zeo: { profile: "iteration", runtime_checks: "on" },
            rust: { version: "1.91.1", opt_level: 3, lto: false, incremental: true,
                codegen_units: 1, overflow_checks: true, target: cfg.rust_target },
            go: { version: "1.27.0", compiler: "gc", GOOS: cfg.go_os, GOARCH: "amd64", GOAMD64: "v1",
                CGO_ENABLED: "0", pgo: "off", trimpath: true, buildvcs: false },
        },
        language_model_differences: [
            "Zeo modules are source directories, Rust nodes are workspace crates, and Go nodes are packages.",
            "Cargo.toml files, the Rust workspace root, and go.mod are representational files, not semantic graph nodes.",
            "Rust and Zeo spell wrapping arithmetic explicitly; Go uint32 arithmetic is defined modulo 2^32.",
            "The public edit adds a zero adjustment and updates the same two direct consumers in every language.",
        ],
    };
    writeText(join(output, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
    return manifest;
}

export function applyScenario(fixture: string, language: Language, scenario: Scenario,
    manifest = readJson<ReturnType<typeof generate>>(join(fixture, "manifest.json"))): void {
    const root = join(fixture, language);
    const sources = Object.fromEntries(Object.values(manifest.languages[language].semantic_paths)
        .map(path => [path, readFileSync(join(root, path), "utf8")]));
    const patches = manifest.patches[language][scenario];
    for (const patch of patches) applyPatch(sources, patch);
    if (stableHash(hashSources(sources)) !== stableHash(manifest.scenario_source_sha256[scenario][language])) {
        throw new Error(`${language} ${scenario} source hashes do not match manifest`);
    }
    for (const path of new Set(patches.map(patch => patch.file))) writeText(join(root, path), sources[path]);
}

export async function execute(args: string[], timeout: number, env?: NodeJS.ProcessEnv, cwd?: string) {
    const result = await command(args, timeout, env, undefined, { cwd, recordInterrupt: true });
    const { exit, seconds, stdout, stderr, timeout: timedOut, launch_error, interrupted } = result;
    return { command: args, exit, seconds, stdout: launch_error ? "" : stdout, stderr, timeout: timedOut, launch_error, interrupted };
}

export function cacheInventory(path: string) {
    const paths = files(path);
    return { exists: existsSync(path), files: paths.length, bytes: paths.reduce((total, path) => total + statSync(path).size, 0) };
}

function cleanedEnvironment(names: string[] = [], prefixes: string[] = [], ambient = process.env) {
    const env = { ...ambient }, removed: NodeJS.ProcessEnv = {};
    for (const key of Object.keys(env)) {
        const normalized = windows ? key.toUpperCase() : key;
        if (names.includes(normalized) || prefixes.some(prefix => normalized.startsWith(prefix))) {
            removed[key] = env[key];
            delete env[key];
        }
    }
    return { env, removed };
}

export function rejectCargoAncestryConfig(directory: string): void {
    const found = [];
    for (let path = resolve(directory); ; path = dirname(path)) {
        for (const file of [".cargo/config.toml", ".cargo/config"]) {
            const candidate = join(path, file);
            if (statSync(candidate, { throwIfNoEntry: false })?.isFile()) found.push(candidate);
        }
        if (path === dirname(path)) break;
    }
    if (found.length) throw new Error(`Cargo config in project ancestry is not allowed: ${found.join(", ")}`);
}

const goSettings = (cfg = hostConfig()) => ({
    GOOS: cfg.go_os, GOARCH: "amd64", GOAMD64: "v1", CGO_ENABLED: "0", GOENV: "off",
    GOTOOLCHAIN: "local", GOEXPERIMENT: "", GOFLAGS: "", GOCACHEPROG: "",
});

type BuildSpec = {
    language: Language;
    artifact: string;
    cache: string;
    command: string[];
    cwd: string;
    env: NodeJS.ProcessEnv;
    recorded_environment: { neutralized_ambient: NodeJS.ProcessEnv; [key: string]: unknown };
};

export function buildSpec(language: Language, tools: ToolPaths, fixture: string, sampleRoot: string,
    cfg = hostConfig(), ambient = process.env): BuildSpec {
    const cache = join(sampleRoot, "cache", language), artifacts = join(sampleRoot, "artifacts");
    mkdirSync(artifacts, { recursive: true });
    const base = { language, cache, cwd: join(fixture, language) };
    switch (language) {
        case "zeo": {
            const { env, removed } = cleanedEnvironment(nativeOverrides, [], ambient);
            env.CC = tools.native;
            const artifact = join(artifacts, "zeo" + cfg.exe_suffix);
            const command = [tools.zeo, "build", join(fixture, "zeo"), "-o", artifact, "--cache-dir", cache,
                "--profile", "iteration", "--runtime-checks", "on"];
            return { ...base, artifact, command, cwd: repo, env, recorded_environment: {
                CC: env.CC, CL: env.CL ?? null, _CL_: env._CL_ ?? null,
                INCLUDE: env.INCLUDE ?? null, LIB: env.LIB ?? null, neutralized_ambient: removed,
            } };
        }
        case "rust": {
            rejectCargoAncestryConfig(base.cwd);
            const { env, removed } = cleanedEnvironment([...nativeOverrides,
                "RUSTC", "RUSTDOC", "RUSTFLAGS", "RUSTDOCFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
                "CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_INCREMENTAL", "CARGO_ENCODED_RUSTFLAGS", "CARGO_CONFIG",
                "RUSTC_BOOTSTRAP", "RUSTUP_TOOLCHAIN", "RUSTUP_HOME"], ["CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_"], ambient);
            const target = join(cache, "target");
            const settings = { CARGO_TARGET_DIR: target, CARGO_INCREMENTAL: "1", CARGO_HOME: join(cache, "cargo-home"), RUSTC: tools.rustc };
            const artifact = join(target, cfg.rust_target, "debug", "build_equivalence_app" + cfg.exe_suffix);
            const command = [tools.cargo, "build", "--manifest-path", join(base.cwd, "Cargo.toml"),
                "--package", "build_equivalence_app", "--offline", "--locked", "--target", cfg.rust_target];
            return { ...base, artifact, command, env: { ...env, ...settings }, recorded_environment: {
                ...settings, target: cfg.rust_target, neutralized_ambient: removed, registry_relevance: "none; workspace has no external dependencies",
            } };
        }
        case "go": {
            const { env, removed } = cleanedEnvironment([], ["GO"], ambient);
            const settings = { ...goSettings(cfg), GOCACHE: cache, GOMODCACHE: join(sampleRoot, "cache/go-mod") };
            const artifact = join(artifacts, "go" + cfg.exe_suffix);
            const command = [tools.go, "build", "-trimpath", "-buildvcs=false", "-pgo=off", "-o", artifact, "./app"];
            return { ...base, artifact, command, env: { ...env, ...settings }, recorded_environment: {
                ...settings, neutralized_ambient: removed, module_cache_relevance: "none; module has no external dependencies",
            } };
        }
    }
}

const capture = (args: string[], env?: NodeJS.ProcessEnv) => execute(args, 30, env, repo);
export function compilerIdentity(compiler: string) {
    return { path: compiler, sha256: digest(compiler), source_version: null, source_revision: null, provenance: "unknown" };
}

function which(executable: string): string | undefined {
    const extensions = windows && !/\.(exe|com)$/i.test(executable) ? [".exe", ".com"] : [""];
    const candidates = /[\\/]/.test(executable) ? [executable]
        : (process.env.PATH ?? "").split(delimiter).filter(Boolean).map(path => join(path, executable));
    return candidates.flatMap(path => extensions.map(extension => resolve(path + extension)))
        .find(path => statSync(path, { throwIfNoEntry: false })?.isFile());
}

export async function pinnedRustVersions(rustc: string, cargo: string, target: string, probe = capture) {
    const validate = async (tool: string, path: string) => {
        const argv = [path, "-vV"];
        const version = requireExit(await probe(argv), argv);
        if (!version.stdout.startsWith(`${tool} 1.91.1 `) || !version.stdout.split(/\r?\n/).includes(`host: ${target}`)) {
            throw new Error(`${tool} is not pinned 1.91.1 with the ${target} host`);
        }
        return version;
    };
    return { rustVersion: await validate("rustc", rustc), cargoVersion: await validate("cargo", cargo) };
}

export async function exactTools(compiler: string) {
    const cfg = hostConfig(), toolchain = cfg.rust_toolchain;
    async function resolveTool(argv: string[]) {
        const result = requireExit(await capture(argv), argv);
        const path = resolve(result.stdout.trim());
        if (!statSync(path, { throwIfNoEntry: false })?.isFile()) throw new Error(`resolved tool does not exist: ${path}`);
        return { path, result };
    }
    const rustc = await resolveTool(["rustup", "which", "--toolchain", toolchain, "rustc"]);
    const cargo = await resolveTool(["rustup", "which", "--toolchain", toolchain, "cargo"]);
    const directGo = which("go");
    const go = which("mise") ? await resolveTool(["mise", "which", "go"]) : directGo ? {
        path: directGo, result: { command: ["which", "go"], exit: 0, stdout: directGo, stderr: "" },
    } : undefined;
    if (!go) throw new Error("cannot resolve go executable");
    const native = windows ? which("cl") : which(process.env.CC || "cc") ?? which("cc") ?? which("gcc");
    if (!native) throw new Error(`cannot resolve the configured ${cfg.native_default} compiler`);
    const goEnv = { ...cleanedEnvironment([], ["GO"]).env, ...goSettings() };
    const version = async (argv: string[], env?: NodeJS.ProcessEnv) => requireExit(await capture(argv, env), argv);
    const { rustVersion, cargoVersion } = await pinnedRustVersions(rustc.path, cargo.path, cfg.rust_target);
    const goVersion = await version([go.path, "version"], goEnv);
    const goSettingsReport = await version([go.path, "env", "GOOS", "GOARCH", "GOAMD64", "GOEXPERIMENT", "GOENV", "GOTOOLCHAIN"], goEnv);
    if (!/\bgo1\.27\.0\b/.test(goVersion.stdout)) throw new Error("go is not pinned 1.27.0");
    const paths = { zeo: compiler, rustc: rustc.path, cargo: cargo.path, go: go.path, native };
    return { zeo: compilerIdentity(compiler), rustc: rustVersion, cargo: cargoVersion, go: goVersion, go_env: goSettingsReport,
        resolutions: { rustc: rustc.result, cargo: cargo.result, go: go.result }, paths,
        executable_identities: Object.fromEntries(Object.entries(paths).map(([name, path]) => [name, { path: resolve(path), sha256: digest(path) }])),
    };
}

export async function checkoutIdentity(probe = capture) {
    async function git(...args: string[]) {
        const argv = ["git", ...args];
        return requireExit(await probe(argv), argv).stdout;
    }
    const revision = (await git("rev-parse", "HEAD")).trim();
    const tree = (await git("rev-parse", "HEAD^{tree}")).trim();
    const status = await git("status", "--porcelain=v1", "--untracked-files=normal");
    return { revision, tree, dirty: Boolean(status), status: status.split(/\r?\n/).filter(Boolean), status_sha256: sha256(status) };
}

async function hostEnvironment(notes: string, native: string) {
    const common = { platform: host(), machine: machine(), logical_cpus: cpus().length || null, notes,
        filesystem_cache: "not flushed; ordinary warm OS filesystem state" };
    const native_compiler = await capture([native, windows ? "/Bv" : "--version"]);
    if (windows) {
        const query = "@{cpu=(Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors); ram=(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory; disks=(Get-PhysicalDisk | Select-Object FriendlyName,MediaType,Size); volume=(Get-Volume -DriveLetter C | Select-Object FileSystemType,Size,SizeRemaining); power=(powercfg /getactivescheme)} | ConvertTo-Json -Depth 4";
        return { ...common, native_compiler, windows: await capture(["powershell", "-NoProfile", "-Command", query]) };
    }
    return { ...common, native_compiler, linux: {
        cpu: await capture(["lscpu", "--json"]), disks: await capture(["lsblk", "--json", "-o", "NAME,MODEL,ROTA,SIZE,TRAN"]),
        filesystem: await capture(["df", "-T", process.cwd()]),
        ram: existsSync("/proc/meminfo") ? readFileSync("/proc/meminfo", "utf8") : null,
        power: "unavailable; operator must describe in notes",
    } };
}

type Execution = Awaited<ReturnType<typeof execute>>;
type Sample = { language: Language; case: Scenario; sample: number; build?: Execution;
    prime?: Execution; oracle?: Execution & { expected_exit: number }; artifact?: { path: string; sha256: string; bytes: number };
    interrupted?: true; failure?: string; cache_after_prime?: ReturnType<typeof cacheInventory>;
    cache_at_timed_start?: ReturnType<typeof cacheInventory>; language_order?: readonly Language[]; order_index?: number };

export async function measureOne(language: Language, scenario: Scenario, sample: number, order: readonly Language[],
    tools: ToolPaths, sampleRoot: string, buildTimeout: number, oracleTimeout: number, run = execute, cfg = hostConfig()) {
    const fixture = join(sampleRoot, "fixture"), manifest = generate(fixture, cfg);
    const spec = buildSpec(language, tools, fixture, sampleRoot, cfg);
    const record: Sample & Record<string, unknown> = {
        language, case: scenario, sample, language_order: order, order_index: order.indexOf(language),
        fixture_manifest_sha256: digest(join(fixture, "manifest.json")), graph_sha256: manifest.graph_sha256,
        changed_semantic_sources: manifest.changed_semantic_sources[scenario][language], command: spec.command,
        cwd: spec.cwd, environment: spec.recorded_environment, cache_before_prime: cacheInventory(spec.cache),
        cache_state: scenario === "cold" ? "empty at timed start" : "independently primed persistent cache",
    };
    function failed(result: Execution, phase: string, expected = 0): boolean {
        if (result.interrupted) {
            record.interrupted = true;
            record.failure = phase + " interrupted";
        } else if (result.exit !== expected || result.timeout || result.launch_error) {
            record.failure = phase + " failed or timed out";
        }
        return Boolean(record.failure);
    }
    if (scenario !== "cold") {
        record.prime = await run(spec.command, buildTimeout, spec.env, spec.cwd);
        record.cache_after_prime = cacheInventory(spec.cache);
        if (failed(record.prime, "cache priming")) return record;
    }
    applyScenario(fixture, language, scenario, manifest);
    record.cache_at_timed_start = cacheInventory(spec.cache);
    record.build = await run(spec.command, buildTimeout, spec.env, spec.cwd);
    if (failed(record.build, "build")) return record;
    const artifact = statSync(spec.artifact, { throwIfNoEntry: false });
    if (!artifact?.isFile()) {
        record.failure = "build succeeded without publishing the expected executable";
        return record;
    }
    record.artifact = { path: spec.artifact, sha256: digest(spec.artifact), bytes: artifact.size };
    record.oracle = { ...await run([spec.artifact], oracleTimeout), expected_exit: manifest.expected_exit };
    failed(record.oracle, "executable oracle", manifest.expected_exit);
    return record;
}

export function summarize(records: Pick<Sample, "case" | "language" | "failure" | "build">[]) {
    return Object.fromEntries(CASES.flatMap(scenario => LANGUAGES.map(language => {
        const selected = records.filter(record => record.case === scenario && record.language === language);
        const durations = selected.flatMap(record => record.failure || !record.build ? [] : [record.build.seconds]);
        return [`${scenario}/${language}`, {
            observations: selected.length, successes: durations.length, failures: selected.length - durations.length,
            median_seconds: median(durations), minimum_seconds: durations.length ? Math.min(...durations) : null,
            maximum_seconds: durations.length ? Math.max(...durations) : null, raw_seconds: durations,
        }];
    })));
}

export async function runMeasurement(compiler: string, output: string, samples: number, buildTimeout: number,
    oracleTimeout: number, notes: string, cases: readonly Scenario[] = CASES, operations: {
        hostConfig: typeof hostConfig;
        exactTools: (compiler: string) => Promise<{ paths: ToolPaths }>;
        hostEnvironment: (notes: string, native: string) => Promise<unknown>;
        checkoutIdentity: () => Promise<unknown>;
        measureOne: (...args: Parameters<typeof measureOne>) => Promise<Sample>;
    } = { hostConfig, exactTools, hostEnvironment, checkoutIdentity, measureOne }) {
    const cfg = operations.hostConfig();
    if (samples < 3) throw new Error("at least three samples are required");
    if (cases.some(scenario => !CASES.includes(scenario))) throw new Error("unknown case");
    if (!statSync(compiler, { throwIfNoEntry: false })?.isFile()) throw new Error("Zeo compiler does not exist");
    newDirectory(output);
    const records: Sample[] = [];
    const report = {
        schema: "zeo.build-equivalence-report.v1", status: "partial", started_utc: utc(),
        method: {
            timing_boundary: "immediately before build process creation through process exit after executable publication",
            excluded: ["toolchain setup", "Zeo compiler construction", "fixture generation", "cache clearing",
                "warm-cache priming", "source edits", "executable oracle launch"],
            cold: "fresh generated fixture and empty isolated language build cache; OS filesystem caches not flushed",
            warm: "fresh generated fixture; independently primed persistent cache; edit outside timing; restarted compiler command",
            rotation: ROTATIONS, sequential: true, samples_per_case: samples, cases,
            build_timeout_seconds: buildTimeout, oracle_timeout_seconds: oracleTimeout,
        },
        records,
        summary: undefined as ReturnType<typeof summarize> | undefined,
        finished_utc: undefined as string | undefined,
        partial_reason: undefined as string | undefined,
    };
    const reportPath = join(output, "report.json");
    save(reportPath, report, { flush: true });
    const canonicalFixture = join(output, "canonical-fixture");
    const fixture_manifest = generate(canonicalFixture, cfg), tools = await operations.exactTools(compiler);
    const details = {
        environment: await operations.hostEnvironment(notes, tools.paths.native), tools, checkout: await operations.checkoutIdentity(),
        harness: { path: relativePath(repo, import.meta.filename), sha256: digest(import.meta.filename) },
        fixture_manifest, fixture_manifest_sha256: digest(join(canonicalFixture, "manifest.json")),
    };
    const checkpoint = () => save(reportPath, { ...report, ...details }, { flush: true });
    checkpoint();

    measure: for (const scenario of cases) {
        for (let sample = 0; sample < samples; sample++) {
            const order = ROTATIONS[sample % ROTATIONS.length];
            for (const language of order) {
                const root = join(output, "work", scenario, String(sample), language);
                let record: Sample;
                try {
                    record = await operations.measureOne(language, scenario, sample, order, tools.paths, root, buildTimeout, oracleTimeout, execute, cfg);
                } catch (error) {
                    if (!benchmarkSignal()?.aborted) throw error;
                    record = { language, case: scenario, sample, language_order: order, order_index: order.indexOf(language),
                        interrupted: true, failure: "interrupted outside child process" };
                }
                records.push(record);
                checkpoint();
                console.log(`${scenario} sample ${sample} ${language}: ${record.failure ?? "ok"}`);
                if (record.interrupted) break measure;
            }
        }
    }
    report.summary = summarize(records);
    report.finished_utc = utc();
    if (records.some(record => record.interrupted)) report.partial_reason = "operator interruption";
    else report.status = "complete";
    checkpoint();
    return report;
}

await runCli(import.meta.main, async () => {
    const [operation, ...argv] = process.argv.slice(2);
    if (operation === "--help" || operation === "-h") {
        cli("src/build/build_equivalence.ts generate|run [OPTIONS]", {}, false, [operation, ...argv]);
        return 0;
    }
    if (operation === "generate") {
        const args = cli("src/build/build_equivalence.ts generate --output DIR", { output: textOption }, false, argv);
        if (!args) return 0;
        const output = args.required("output"), manifest = generate(resolve(output));
        console.log(JSON.stringify({ manifest: join(output, "manifest.json"), graph_sha256: manifest.graph_sha256 }, null, 2));
        return 0;
    }
    if (operation !== "run") throw new UsageError("expected generate or run (see --help)");
    const args = cli("src/build/build_equivalence.ts run --compiler PATH --output DIR --notes TEXT [--samples N] [--timeout SECONDS] [--oracle-timeout SECONDS] [--cases CASE ...]", {
        ...outputOptions, samples: countOption(3, 3), timeout: countOption(300), "oracle-timeout": countOption(30),
        cases: { ...choiceOption(CASES), multiple: true },
    }, false, argv);
    if (!args) return 0;
    const report = await runMeasurement(resolve(args.required("compiler")), resolve(args.required("output")),
        Number(args.required("samples")), Number(args.required("timeout")),
        Number(args.required("oracle-timeout")), args.required("notes"), args.list("cases", [...CASES]) as Scenario[]);
    return report.status === "complete" ? Number(report.records.some(record => record.failure)) : 130;
});

import { cpSync, existsSync, lstatSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { parseTree, type Node, type ParseError } from "jsonc-parser";
import {
    bytes, capture, digest, EXE, isFile, mkdir, normalized, parents, require, ROOT, same, save, sha,
    sortedJson, type Env, WINDOWS, write,
} from "./common.ts";
import { folded, foldSource, probeEnvironment } from "./workload.ts";

type Files = Record<string, { bytes: number; sha256: string } | null>;
export type Fixtures = Record<string, Files>;
type Locations = [string, string][];
type Artifact = "c" | "native" | "proof";
type Stream = "compiler" | "diagnostic" | "test-list" | "verification-export" | "trap" | "program";
interface Diagnostics {
    diagnostics: { code?: string; severity?: string; primary?: { byte_start?: number; byte_end?: number }; related?: unknown[] }[];
}
interface Observation {
    exit: number | null;
    stdout: string | Buffer;
    stderr: string | Buffer | Diagnostics;
    files: Files;
    proofPayload?: Record<string, unknown>;
}
type Observations = Record<string, Observation>;
type Kinds = Record<string, Artifact | null>;

function parseUnique(data: Buffer) {
    const text = new TextDecoder("utf-8", { fatal: true }).decode(data);
    const errors: ParseError[] = [];
    const root = parseTree(text, errors, { disallowComments: true });
    require(root && errors.length === 0, "Invalid JSON");
    function check(node: Node) {
        if (node.type === "object") {
            const keys = new Set<string>();
            for (const property of node.children ?? []) {
                const [key, value] = property.children!;
                require(!keys.has(key.value), "duplicate JSON member " + key.value);
                keys.add(key.value);
                check(value);
            }
        } else if (node.type === "array") {
            for (const child of node.children ?? []) check(child);
        }
    }
    check(root);
    return JSON.parse(text);
}

export function inventory(root: string, exclude?: string, directories = false) {
    const files: Files = Object.create(null);
    if (!existsSync(root)) return files;
    function descend(path: string, prefix: string) {
        require(!lstatSync(path).isSymbolicLink(), "Symlink in fixture or output: " + path);
        for (const child of readdirSync(path).sort()) {
            const name = prefix + child;
            if (name === exclude) continue;
            const target = join(path, child);
            const stat = lstatSync(target);
            require(!stat.isSymbolicLink(), "Symlink in fixture or output: " + target);
            if (stat.isFile()) {
                const data = bytes(target);
                files[name] = { bytes: data.length, sha256: sha(data) };
            } else if (stat.isDirectory()) {
                if (directories) files[name + "/"] = null;
                descend(target, name + "/");
            }
        }
    }
    descend(root, "");
    return files;
}

function copyFixture(source: string, destination: string) {
    const ignored = new Set(["build", ".zeo-cache", ".zeo-packages", "__pycache__"]);
    cpSync(source, destination, { recursive: true, verbatimSymlinks: true,
        filter: path => path === source || !ignored.has(path.split(/[\\/]/).at(-1)!) });
    return inventory(destination);
}

const MANIFEST = "package.toml";
const EXECUTABLE = "app" + EXE;
const CHECKED = ["--runtime-checks", "on", "--float-mode", "strict"];
const NATIVE = [...CHECKED, "--linker", "system"];
const LOCKED = ["--locked", "--package-cache", "../packages"];
const REJECTIONS = {
    missing_module: "E0204", integer_width: "E0001", incomplete_match: "E0302", recursive_value: "E0001",
    borrowed_node: "E0302", missing_cleanup: "E0302", live_region: "E0302",
};

export function prepareFixtures(directory: string) {
    mkdir(directory);
    const sources = { valid: "tests/fixtures/test_layout", verification: "examples/verified-parity",
        probe: "tests/fixtures/compiler-prerequisites" };
    for (const [name, path] of Object.entries(sources)) copyFixture(join(ROOT, path), join(directory, name));
    const invalid = join(directory, "invalid");
    parents(join(invalid, "src/app"));
    write(join(invalid, MANIFEST), `manifest-version = 1
[package]
name = "invalid"
version = "0.1.0"
source-root = "src"
[targets.app]
kind = "executable"
root-module = "app"
`);
    write(join(invalid, "src/app/main.zeo"), '// caf\u00e9\r\nfn main() -> i32 { return "\u00e9"; }\r\n');
    mkdir(join(directory, "runtime"));
    write(join(directory, "runtime/trap.zeo"), "fn divide(x: i32) -> i32 {\n    return 42 / x;\n}\n"
        + "fn main() -> i32 {\n    return 84 / divide(0);\n}\n");
    return Object.fromEntries(readdirSync(directory).sort().map(name => [name, inventory(join(directory, name))]));
}

function run(command: string[], cwd: string, receipt: string, timeout: number, env: Env) {
    parents(receipt);
    const start = performance.now();
    const result = capture(command, { cwd, timeout, env });
    const stdout = result.stdout ?? Buffer.alloc(0);
    const stderr = result.stderr ?? Buffer.alloc(0);
    write(join(receipt, "stdout"), stdout);
    write(join(receipt, "stderr"), stderr);
    const timedOut = (result.error as NodeJS.ErrnoException | undefined)?.code === "ETIMEDOUT";
    save(join(receipt, "command.json"), { command, cwd, exit: result.status, wall_seconds: (performance.now() - start) / 1000,
        ...(timedOut ? { timeout_seconds: timeout } : result.error ? { launch_error: result.error.message } : {}) });
    return { exit: result.status, stdout, stderr };
}

function mapPaths(text: string, locations: Locations) {
    for (const [path, label] of locations) {
        const joined = path.replace(/[\\/]+$/, "").split(/[\\/]+/).map(part => RegExp.escape(part)).join("[\\\\/]+");
        const prefix = WINDOWS ? "(?:\\\\\\\\\\?\\\\)?" : "";
        text = text.replace(new RegExp(prefix + joined + "(?=[\\\\/]|$)", WINDOWS ? "gi" : "g"), () => label);
    }
    return text;
}

function normalize(data: Buffer, locations: Locations) {
    return mapPaths(utf8PreservingErrors(normalized(data)).replace(/\x1b\[[0-9;]*m/g, ""), locations);
}

function utf8PreservingErrors(data: Buffer) {
    // Preserve malformed bytes separately from literal replacement characters.
    return data.toString("latin1").replace(/[\x80-\xff]+/g, run => {
        const raw = Buffer.from(run, "latin1");
        const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
        let result = "";
        for (let offset = 0; offset < raw.length;) {
            const byte = raw[offset];
            const length = byte >= 0xf0 ? 4 : byte >= 0xe0 ? 3 : byte >= 0xc0 ? 2 : 1;
            try {
                require(length <= raw.length - offset, "Truncated UTF-8");
                result += decoder.decode(raw.subarray(offset, offset + length));
                offset += length;
            } catch {
                result += String.fromCharCode(0xdc00 + byte);
                offset++;
            }
        }
        return result;
    });
}

function diagnosticValue(value: unknown, locations: Locations, field?: string): unknown {
    if (Array.isArray(value)) return value.map(item => diagnosticValue(item, locations, field));
    if (value && typeof value === "object") {
        return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, diagnosticValue(item, locations, key)]));
    }
    if (typeof value === "string" && field && ["path", "message", "label", "notes"].includes(field)) {
        const text = mapPaths(value, locations);
        return WINDOWS && field === "path" ? text.replaceAll("\\", "/") : text;
    }
    return value;
}

function observe(result: ReturnType<typeof run>, files: Files, locations: Locations, stream: Stream): Observation {
    const { exit, stdout, stderr } = result;
    if (stream === "program") return { exit, stdout, stderr, files };
    if (stream === "trap") {
        const text = normalize(stderr, locations);
        return { exit, stdout, stderr: WINDOWS ? text.replace(/^  at .+$/gm, line => line.replaceAll("\\", "/")) : text, files };
    }
    let diagnostic: Diagnostics | undefined;
    if (stream === "diagnostic" && stderr.toString().trim()) {
        diagnostic = parseUnique(stderr);
        require(diagnostic && Array.isArray(diagnostic.diagnostics)
            && diagnostic.diagnostics.every(item => item && typeof item === "object" && !Array.isArray(item)),
        "expected a JSON diagnostics object containing records");
    }
    let out = normalize(stdout, locations);
    if (stream === "test-list") {
        out = out.replace(/(?<=\()(<fixture:[^>\n]+>[\\/][^\n]*?)(:\d+:\d+\)$)/gm,
            (_, path, position) => path.replaceAll("\\", "/") + position);
    } else if (stream === "verification-export") {
        out = out.replace(/^(exported \(unchecked\): )(\.\.[\\/]outputs[\\/]verify-[\w-]+[\\/]proof[\\/]report\.json)$/gm,
            (_, prefix, path) => prefix + path.replaceAll("\\", "/"));
    }
    return { exit, stdout: out, stderr: diagnostic
        ? diagnosticValue(diagnostic, locations) as Diagnostics : normalize(stderr, locations), files };
}

function proofPayload(output: string, files: Files, compilerSha256: string) {
    const manifestName = "proof/manifest.json";
    const reportName = "proof/report.json";
    const raw = bytes(join(output, manifestName));
    const manifest = parseUnique(raw);
    const report = parseUnique(bytes(join(output, reportName)));
    require(manifest?.zeo_executable_sha256 === compilerSha256 && same(report?.inputs, manifest)
        && report.state === "exported" && report.manifest_sha256 === sha(raw),
    "verification export provenance does not match the manifest or executable");
    delete manifest.zeo_executable_sha256;
    report.inputs = manifest;
    delete report.manifest_sha256;
    return { ...files, [manifestName]: sortedJson(manifest), [reportName]: sortedJson(report) };
}

interface Step {
    name: string;
    fixture: string;
    args: string[];
    exit?: number;
    stream?: Stream;
    artifact?: Artifact;
    expected?: string;
}

function* steps(): Iterable<Step> {
    yield { name: "valid-check", fixture: "valid", args: ["check", MANIFEST, "--target", "app"] };
    yield { name: "valid-tests", fixture: "valid", args: ["test", MANIFEST, "--list"], stream: "test-list" };
    yield { name: "valid-emit", fixture: "valid", args: ["emit-c", MANIFEST, "--target", "app", ...CHECKED], artifact: "c" };
    for (const profile of ["debug", "iteration", "shipping"]) {
        yield { name: "valid-" + profile, fixture: "valid", args: ["build", MANIFEST, "--target", "app", "--profile", profile, ...NATIVE],
            artifact: "native" };
        yield { name: "trap-" + profile, fixture: "runtime", args: ["build", "trap.zeo", "--profile", profile, ...NATIVE], artifact: "native" };
    }
    yield { name: "valid-unchecked", fixture: "valid", args: ["build", MANIFEST, "--target", "app", "--profile", "iteration",
        "--runtime-checks", "off", "--float-mode", "strict", "--linker", "system"], artifact: "native" };
    for (const name of ["check", "emit-c", "build"]) {
        const artifact = name === "emit-c" ? "c" : name === "build" ? "native" : undefined;
        yield { name: "invalid-" + name, fixture: "invalid", args: [name, MANIFEST, "--diagnostic-format=json"],
            exit: 1, stream: "diagnostic", artifact, expected: "E0301" };
        for (const [test, code] of Object.entries(REJECTIONS)) {
            yield { name: `${test}-${name}`, fixture: "probe", args: [name, `reject/${test}.zeo`, "--diagnostic-format=json"],
                exit: 1, stream: "diagnostic", artifact, expected: code };
        }
    }
    for (const [name, options] of [["laws", []], ["contracts", ["--contracts", "--total"]]] as const) {
        yield { name: "verify-" + name, fixture: "verification", args: ["verify", "export", MANIFEST, ...options],
            stream: "verification-export", artifact: "proof" };
    }
    yield { name: "verify-tests", fixture: "verification", args: ["test", MANIFEST], expected: "3 passed; 0 failed" };
    yield { name: "probe-check", fixture: "probe", args: ["check", MANIFEST, "--target", "probe", ...LOCKED] };
    yield { name: "probe-tests", fixture: "probe", args: ["test", MANIFEST, ...LOCKED], expected: "1 passed; 0 failed" };
    yield { name: "probe-emit", fixture: "probe", args: ["emit-c", MANIFEST, "--target", "probe", ...LOCKED, ...CHECKED], artifact: "c" };
    yield { name: "probe-build", fixture: "probe", args: ["build", MANIFEST, "--target", "probe", ...LOCKED,
        "--profile", "iteration", ...NATIVE], artifact: "native" };
}

function program(binary: string, cwd: string, receipt: string, timeout: number, locations: Locations,
    name: string, probe: boolean, trap: boolean, profile: string, env: Env) {
    parents(cwd);
    const args = [];
    if (probe) {
        const source = join(cwd, "source files");
        mkdir(source);
        if (name === "fold" || name === "missing-assembler") write(join(source, "module.zeo"), foldSource);
        if (name === "unknown-symbol") write(join(source, "module.zeo"), "undefined+1\n");
        args.push(name === "missing-assembler" ? "missing assembler" : "compile module");
        env = probeEnvironment(env);
    }
    const inputs = inventory(cwd);
    const result = run([binary, ...args], cwd, receipt, timeout, env);
    const output = join(cwd, "output");
    const files = inventory(probe ? output : cwd);
    const value = observe(result, files, locations, trap ? "trap" : "program");
    let expected: boolean;
    if (trap) {
        const lines = (value.stderr as string).trimEnd().split("\n");
        expected = value.exit === 101 && result.stdout.length === 0 && lines[0] === "Zeo panic: division by zero";
        if (profile === "debug") {
            expected &&= lines.length === 2 && lines[1].startsWith("  at ") && lines[1].endsWith("trap.zeo:2");
        } else expected &&= lines.length === 1;
    } else if (probe && name !== "fold") {
        const messages: Record<string, string> = { "unknown-symbol": "unknown symbol", "missing-assembler": "child spawn",
            "missing-source": "source file missing" };
        expected = value.exit === 1 && result.stdout.length === 0
            && normalized(result.stderr).equals(Buffer.from(messages[name] + "\n")) && !existsSync(output);
    } else {
        expected = value.exit === 0 && result.stdout.length === 0 && result.stderr.length === 0;
        if (probe) expected &&= same(Object.keys(files), ["module.c"]) && bytes(join(output, "module.c")).equals(folded(42));
    }
    save(join(receipt, "files.json"), files);
    return { value, expected: expected && (!probe || same(inventory(cwd, "output"), inputs)) };
}

export function runCorpus(compiler: string, directory: string, fixtures: string, inputs: Fixtures, packages: string, timeout: number,
    env: Env, adapt: (args: string[], output: string) => string[], locations: Locations) {
    mkdir(directory);
    const dependencies = inventory(packages);
    const lanePackages = join(directory, "packages");
    cpSync(packages, lanePackages, { recursive: true, verbatimSymlinks: true });
    require(same(inventory(lanePackages), dependencies), "Locked package inputs changed before execution");
    const immutable = new Map<string, [Files, string?]>([[packages, [dependencies]], [lanePackages, [dependencies]]]);
    for (const [fixture, hashes] of Object.entries(inputs)) {
        const copy = join(directory, fixture);
        const original = join(fixtures, fixture);
        require(same(copyFixture(original, copy), hashes), "Fixture bytes changed before execution: " + fixture);
        immutable.set(copy, [hashes]);
        immutable.set(original, [hashes]);
    }
    const outputs = join(directory, "outputs");
    const runtimeCases = join(directory, "runtime-cases");
    const expectedChildren = new Map([[outputs, new Set<string>()], [runtimeCases, new Set<string>()]]);
    const publications = new Map<string, Files | null>();
    const compilerSha256 = digest(compiler);
    const paths: Locations = Object.keys(inputs).map(fixture => [join(directory, fixture), `<fixture:${fixture}>`]);
    paths.push([lanePackages, "<packages>"], [outputs, "<outputs>"], ...locations);
    const results: Observations = {};
    const failures: string[] = [];
    const kinds: Kinds = {};
    for (const step of steps()) {
        let workspace = join(directory, step.fixture);
        const isTest = step.args[0] === "test";
        let stepPaths = paths;
        const testOutput = isTest ? "build/tests" : undefined;
        if (isTest) {
            const testWorkspace = join(directory, step.name);
            copyFixture(workspace, testWorkspace);
            workspace = testWorkspace;
            immutable.set(workspace, [inputs[step.fixture], testOutput]);
            stepPaths = [[workspace, `<fixture:${step.fixture}>`], ...paths];
        }
        const output = join(outputs, step.name);
        parents(output);
        expectedChildren.get(outputs)!.add(step.name);
        const args = [...step.args];
        if (["build", "emit-c"].includes(args[0])) args.push("--cache-dir", "../cache/" + step.name);
        const destination = step.artifact ? { c: "unit.c", native: EXECUTABLE, proof: "proof" }[step.artifact] : "";
        if (destination) args.splice(step.artifact === "proof" ? args.length : 2, 0, "-o", `../outputs/${step.name}/${destination}`);
        const receipt = join(directory, "evidence", step.name);
        const result = run([compiler, ...adapt(args, output)], workspace, receipt, timeout, env);
        const files = inventory(output);
        publications.set(output, inventory(output, undefined, true));
        if (testOutput) {
            const images = join(workspace, testOutput);
            publications.set(images, existsSync(images) ? inventory(images, undefined, true) : null);
        }
        save(join(receipt, "files.json"), files);
        let observation: Observation;
        try {
            observation = observe(result, files, stepPaths, step.stream ?? "compiler");
        } catch (error) {
            failures.push(`${step.name}: invalid structured diagnostics (${error})`);
            observation = observe(result, files, stepPaths, "compiler");
        }
        kinds[step.name] = step.artifact ?? null;
        let expected = result.exit === (step.exit ?? 0);
        if (step.stream === "diagnostic") {
            const diagnostics = (observation.stderr as Diagnostics).diagnostics ?? [];
            expected &&= diagnostics.some(d => d.code === step.expected && d.severity === "error"
                && !!d.primary && typeof d.primary === "object" && !Array.isArray(d.primary));
            if (step.fixture === "invalid" && expected) {
                expected = diagnostics.length === 1 && !!diagnostics[0].related?.length
                    && diagnostics[0].primary?.byte_start === 36 && diagnostics[0].primary.byte_end === 40;
            }
        } else if (step.expected) {
            expected &&= result.stdout.toString().split(/\r?\n/).includes(step.expected);
        }
        if (step.exit) expected &&= readdirSync(output).length === 0 && result.stdout.length === 0;
        else if (step.artifact === "native") expected &&= isFile(join(output, destination));
        else if (step.artifact === "c") expected &&= Object.keys(files).some(path => path.endsWith(".c"));
        else if (step.artifact === "proof") {
            expected &&= !!(files["proof/manifest.json"] && files["proof/report.json"]);
            if (expected) {
                try {
                    observation.proofPayload = proofPayload(output, files, compilerSha256);
                } catch (error) {
                    failures.push(`${step.name}: ${error}`);
                    expected = false;
                }
            }
        }
        results[step.name] = observation;
        if (!expected) failures.push(`${step.name}: expected status, diagnostic or artifact missing; see ${step.name}`);
        require(same(inventory(workspace, testOutput), inputs[step.fixture]), `${step.name}: compiler changed the fixture tree`);
        if (!expected || step.artifact !== "native" || step.exit) continue;
        const probe = step.fixture === "probe";
        for (const test of probe ? ["fold", "unknown-symbol", "missing-source", "missing-assembler"] : ["run"]) {
            const name = `${step.name}-${test}`;
            const runtime = join(runtimeCases, name);
            const result = program(join(output, EXECUTABLE), runtime, join(directory, "evidence", name), timeout, paths,
                test, probe, step.fixture === "runtime", step.name.replace(/^trap-/, ""), env);
            results[name] = result.value;
            kinds[name] = null;
            expectedChildren.get(runtimeCases)!.add(name);
            publications.set(runtime, inventory(runtime, undefined, true));
            if (!result.expected) failures.push(`${name}: runtime oracle failed`);
        }
    }
    for (const [root, [expected, exclude]] of immutable) {
        if (!lstatSync(root, { throwIfNoEntry: false })?.isDirectory() || !same(inventory(root, exclude), expected)) {
            failures.push(`${root}: immutable inputs changed before lane completion`);
        }
    }
    for (const [root, expected] of publications) {
        const stat = lstatSync(root, { throwIfNoEntry: false });
        const actual = stat?.isDirectory() ? inventory(root, undefined, true) : null;
        if (!same(actual, expected) || (stat && !stat.isDirectory())) failures.push(`${root}: publication changed after its receipt`);
    }
    for (const [root, names] of expectedChildren) {
        const actual = lstatSync(root, { throwIfNoEntry: false })?.isDirectory() ? readdirSync(root).sort() : [];
        if (!same(actual, [...names].sort())) failures.push(`${root}: unexpected or missing publication directories`);
    }
    return { results, failures, kinds };
}

export function compare(reference: Observations, other: Observations, kinds: Kinds) {
    const mismatches: Record<string, string[]> = {};
    const c_layout_differences: string[] = [];
    function equal(a: unknown, b: unknown) {
        return Buffer.isBuffer(a) || Buffer.isBuffer(b) ? Buffer.isBuffer(a) && Buffer.isBuffer(b) && a.equals(b) : same(a, b);
    }
    for (const name of [...new Set([...Object.keys(reference), ...Object.keys(other)])].sort()) {
        const left = reference[name];
        const right = other[name];
        if (!left || !right) {
            mismatches[name] = ["missing observation"];
            continue;
        }
        const fields = (["exit", "stdout", "stderr"] as const).filter(field => !equal(left[field], right[field])) as string[];
        const kind = kinds[name];
        const filesDiffer = kind === "proof" && left.proofPayload && right.proofPayload
            ? !same(left.proofPayload, right.proofPayload)
            : kind === "native" ? !same(Object.keys(left.files).sort(), Object.keys(right.files).sort()) : !same(left.files, right.files);
        if (filesDiffer) fields.push("files");
        if (kind === "c" && filesDiffer) c_layout_differences.push(name);
        if (fields.length) mismatches[name] = fields;
    }
    return { mismatches, c_layout_differences };
}

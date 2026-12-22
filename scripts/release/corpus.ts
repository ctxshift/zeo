import { corpus, FIXTURE_IGNORES, FIXTURE_SOURCES, GENERATED_FIXTURE_CONTENTS, type Artifact, type Stream } from "../bootstrap/corpus-plan.ts";
import { spawn, spawnSync } from "node:child_process";
import { closeSync, cpSync, lstatSync, mkdirSync, openSync, readFileSync, readdirSync,
    renameSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import { constants as signals } from "node:os";
import { ROOT, equal, errorCode, errorText, escapeRegex, isObject, jsonBytes, lines, own, parseJson, posixRelative,
    require, sha, shaBytes, walk, windows } from "./evidence.ts";

export { corpus, FIXTURE_IGNORES, FIXTURE_SOURCES, GENERATED_FIXTURE_CONTENTS, MATRIX } from "../bootstrap/corpus-plan.ts";

export type FileRecord = { bytes: number; sha256: string };
export type FileInventory = Record<string, FileRecord | null>;
type Paths = [string, string][];
type ProofPayload = Record<string, FileRecord | null | string | [string, Buffer]>;
export type Observation = {
    exit: number | null; stdout: string | Buffer; stderr: unknown; files: FileInventory; proofPayload?: ProofPayload;
};
type Observations = Record<string, Observation>;
type Kinds = Record<string, Artifact>;
type Inputs = Record<string, FileInventory>;

const EXE = windows ? "app.exe" : "app";
export const canonicalJson = (value: unknown) => jsonBytes(value, { sorted: true, compact: true }).toString();
export const fileInventorySha256 = (files: FileInventory) => shaBytes(canonicalJson(files));
export const save = (path: string, value: unknown) => writeFileSync(path, jsonBytes(value));

function pathPattern(path: string, verbatim = false): RegExp {
    const components = path.replace(/[\\/]+$/, "").split(/[\\/]+/).map(escapeRegex);
    return new RegExp((windows && verbatim ? "(?:\\\\\\\\\\?\\\\)?" : "")
        + components.join("[\\\\/]+") + "(?=[\\\\/]|$)", windows ? "gi" : "g");
}

const profileRoot = String.raw`(?:[a-z]:[\\/]+Users|/mnt/[a-z]/Users|/Users|/home)[\\/]+[^\\/;\s"']+`;
const historicalCheckout = new RegExp(profileRoot + "[\\\\/]+source[\\\\/]+(?:chalk|zeo)(?=[\\\\/]|$)", "gi");
const profile = new RegExp(profileRoot, "gi");
const checkout = pathPattern(ROOT);
const home = pathPattern(homedir());

function portable(value: unknown): unknown {
    if (typeof value === "string") {
        return value.replace(checkout, "<repo>").replace(historicalCheckout, "<repo>")
            .replace(home, "<home>").replace(profile, "<home>")
            .replace(/[a-z]:[\\/]+Program Files( \(x86\))?(?=[\\/]|$)/gi,
                (_, x86) => x86 ? "<program-files-x86>" : "<program-files>");
    }
    if (Array.isArray(value)) return value.map(portable);
    if (isObject(value)) return Object.fromEntries(Object.entries(value).map(([key, item]) => [portable(key), portable(item)]));
    return value;
}

export const reportBytes = (value: unknown) => jsonBytes(portable(value));

function exists(path: string): boolean {
    try { lstatSync(path); return true; } catch (error) {
        const code = errorCode(error);
        if (code === "ENOENT" || code === "ENOTDIR") return false;
        throw error;
    }
}

export const isDirectory = (path: string) => statSync(path, { throwIfNoEntry: false })?.isDirectory() ?? false;

export function inventory(root: string, { exclude, directories = false }: { exclude?: string; directories?: boolean } = {}): FileInventory {
    if (!exists(root)) return {};
    const info = lstatSync(root);
    require(!info.isSymbolicLink(), "Symlink in fixture or output: " + root);
    if (!info.isDirectory()) return {};
    const files = new Map<string, FileRecord | null>();
    for (const [path, attrs] of walk(root, exclude && join(root, exclude))) {
        require(!attrs.isSymbolicLink(), "Symlink in fixture or output: " + path);
        const name = posixRelative(root, path);
        if (attrs.isFile()) files.set(name, { bytes: attrs.size, sha256: sha(path) });
        else if (directories && attrs.isDirectory()) files.set(name + "/", null);
    }
    return Object.fromEntries([...files].sort(([left], [right]) => Buffer.compare(Buffer.from(left), Buffer.from(right))));
}

export function copyTree(source: string, destination: string, fixture = false) {
    cpSync(source, destination, { recursive: true, dereference: false, verbatimSymlinks: true,
        force: false, errorOnExist: true, preserveTimestamps: true,
        filter: fixture ? path => path === source || !FIXTURE_IGNORES.has(basename(path)) : undefined });
}

function copyFixture(source: string, destination: string) {
    copyTree(source, destination, true);
    return inventory(destination);
}

export function prepareFixtures(directory: string): Inputs {
    mkdirSync(directory);
    for (const [name, source] of Object.entries(FIXTURE_SOURCES)) copyFixture(join(ROOT, source), join(directory, name));
    for (const [name, files] of Object.entries(GENERATED_FIXTURE_CONTENTS)) {
        for (const [relative, content] of Object.entries(files)) {
            const path = join(directory, name, relative);
            mkdirSync(dirname(path), { recursive: true });
            writeFileSync(path, content);
        }
    }
    return Object.fromEntries(readdirSync(directory).sort().map(name => [name, inventory(join(directory, name))]));
}

export async function capture(command: string[], cwd: string, receipt: string, timeout: number, env = process.env) {
    require(!exists(receipt), "command receipt already exists: " + receipt);
    mkdirSync(receipt, { recursive: true });
    const stdoutPath = join(receipt, "stdout");
    const stderrPath = join(receipt, "stderr");
    const out = openSync(stdoutPath, "w");
    try {
        const err = openSync(stderrPath, "w");
        try {
            const start = performance.now();
            const result: { command: string[]; cwd: string; exit: number | null; launch_seconds?: number;
                timeout_seconds?: number; launch_error?: string; wall_seconds?: number } = { command, cwd, exit: null };
            const child = spawn(command[0], command.slice(1), { cwd, env, stdio: ["ignore", out, err], detached: !windows });
            let timedOut = false;
            const kill = () => {
                timedOut = true;
                if (!child.pid) return;
                if (windows) {
                    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { timeout: 15000, windowsHide: true });
                    child.kill("SIGKILL");
                } else {
                    try { process.kill(-child.pid, "SIGKILL"); } catch (error) {
                        if (errorCode(error) !== "ESRCH") child.kill("SIGKILL");
                    }
                }
            };
            const deadline = performance.now() + timeout * 1000;
            let timer: NodeJS.Timeout | undefined;
            const schedule = () => {
                const remaining = deadline - performance.now();
                if (remaining <= 0) kill();
                else timer = setTimeout(schedule, Math.min(remaining, 0x7fffffff));
            };
            try {
                schedule();
                await new Promise<void>(done => {
                    child.once("spawn", () => { result.launch_seconds = (performance.now() - start) / 1000; });
                    child.once("error", error => { result.launch_error = errorText(error); });
                    child.once("close", (code, signal) => {
                        if (timedOut) result.timeout_seconds = timeout;
                        else result.exit = code ?? (signal ? -signals.signals[signal] : null);
                        done();
                    });
                });
            } finally {
                clearTimeout(timer);
            }
            result.wall_seconds = (performance.now() - start) / 1000;
            save(join(receipt, "command.json"), result);
            return [result, readFileSync(stdoutPath), readFileSync(stderrPath)] as const;
        } finally {
            closeSync(err);
        }
    } finally {
        closeSync(out);
    }
}

function mapPaths(text: string, paths: Paths): string {
    for (const [path, label] of paths) text = text.replace(pathPattern(path, true), () => label);
    return text;
}

// Python's surrogateescape retains a distinct code unit for each malformed UTF-8 byte.
function decodeOutput(data: Buffer) {
    const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
    try {
        return decoder.decode(data);
    } catch {
        const characters = /[\xc2-\xdf][\x80-\xbf]|\xe0[\xa0-\xbf][\x80-\xbf]|[\xe1-\xec\xee-\xef][\x80-\xbf]{2}|\xed[\x80-\x9f][\x80-\xbf]|\xf0[\x90-\xbf][\x80-\xbf]{2}|[\xf1-\xf3][\x80-\xbf]{3}|\xf4[\x80-\x8f][\x80-\xbf]{2}|[\x80-\xff]/g;
        return data.toString("latin1").replace(characters, match => match.length === 1
            ? String.fromCharCode(0xdc00 + match.charCodeAt(0)) : Buffer.from(match, "latin1").toString("utf8"));
    }
}

function normalize(data: Buffer, paths: Paths) {
    return mapPaths(decodeOutput(data).replace(/\x1b\[[0-9;]*m/g, "").replace(/\r\n/g, "\n"), paths);
}

function normalizedStdout(data: Buffer, paths: Paths, stream: Stream) {
    const text = normalize(data, paths);
    if (stream === "test-list") {
        return text.replace(/(?<=\()(<fixture:[^>\n]+>[\\/][^\n]*?)(:\d+:\d+\)$)/gm,
            (_, path, location) => path.replace(/\\/g, "/") + location);
    }
    if (stream === "verification-export") {
        return text.replace(/^(exported \(unchecked\): )(\.\.[\\/]outputs[\\/]verify-[\w-]+[\\/]proof[\\/]report\.json)$/gm,
            (_, prefix, path) => prefix + path.replace(/\\/g, "/"));
    }
    return text;
}

function diagnosticValue(value: unknown, paths: Paths, field?: string): unknown {
    if (isObject(value)) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, diagnosticValue(item, paths, key)]));
    if (Array.isArray(value)) return value.map(item => diagnosticValue(item, paths, field));
    if (typeof value === "string") {
        if (field === "path") return windows ? mapPaths(value, paths).replace(/\\/g, "/") : mapPaths(value, paths);
        if (field === "message" || field === "label" || field === "notes") return mapPaths(value, paths);
    }
    return value;
}

function observe(exit: number | null, stdout: Buffer, stderr: Buffer, files: FileInventory, paths: Paths, stream: Stream): Observation {
    if (stream === "program") return { exit, stdout, stderr, files };
    if (stream === "trap") {
        const text = normalize(stderr, paths);
        return { exit, stdout, stderr: windows ? text.replace(/^  at .+$/gm, match => match.replace(/\\/g, "/")) : text, files };
    }
    const diagnostics = stream === "diagnostic" && stderr.toString().trim() ? parseJson(stderr) : null;
    if (diagnostics !== null) {
        require(isObject(diagnostics) && Array.isArray(diagnostics.diagnostics) && diagnostics.diagnostics.every(isObject),
            "expected a JSON diagnostics object containing records");
    }
    return { exit, stdout: normalizedStdout(stdout, paths, stream),
        stderr: diagnostics === null ? normalize(stderr, paths) : diagnosticValue(diagnostics, paths), files };
}

export function proofPayload(output: string, files: FileInventory, compilerSha: string): ProofPayload {
    const manifestName = "proof/manifest.json";
    const reportName = "proof/report.json";
    const rawManifest = readFileSync(join(output, manifestName));
    const manifest = parseJson(rawManifest);
    const report = parseJson(readFileSync(join(output, reportName)));
    require(isObject(manifest) && isObject(report) && manifest.zeo_executable_sha256 === compilerSha
        && equal(report.inputs, manifest) && report.state === "exported" && report.manifest_sha256 === shaBytes(rawManifest),
        "verification export provenance does not match the manifest or executable");
    delete manifest.zeo_executable_sha256;
    report.inputs = manifest;
    delete report.manifest_sha256;
    return { ...files, [manifestName]: canonicalJson(manifest), [reportName]: canonicalJson(report) };
}

async function program(binary: string, cwd: string, receipt: string, timeout: number, paths: Paths, name: string,
    probe: boolean, trap: boolean, profile: string) {
    mkdirSync(cwd, { recursive: true });
    const args: string[] = [];
    let env = process.env;
    if (probe) {
        const sources = join(cwd, "source files");
        mkdirSync(sources);
        const source = { fold: "café+38+-3\n", "missing-assembler": "café+38+-3\n", "unknown-symbol": "undefined+1\n" }[name];
        if (source !== undefined) writeFileSync(join(sources, "module.zeo"), source);
        args.push(name === "missing-assembler" ? "missing assembler" : "compile module");
        env = { ...env, ZEO_PROBE_PROFILE: "checked" };
        delete env.ZEO_PROBE_MISSING;
    }
    const inputs = inventory(cwd);
    const [result, stdout, stderr] = await capture([binary, ...args], cwd, receipt, timeout, env);
    const files = inventory(probe ? join(cwd, "output") : cwd);
    const value = observe(result.exit, stdout, stderr, files, paths, trap ? "trap" : "program");
    let expected: boolean;
    if (trap) {
        const output = lines(String(value.stderr));
        expected = value.exit === 101 && !stdout.length && output[0] === "Zeo panic: division by zero";
        expected &&= profile === "debug" ? output.length === 2 && output[1].startsWith("  at ") && output[1].endsWith("trap.zeo:2")
            : output.length === 1;
    } else if (probe && name !== "fold") {
        const message = { "unknown-symbol": "unknown symbol", "missing-assembler": "child spawn", "missing-source": "source file missing" }[name];
        expected = value.exit === 1 && !stdout.length && stderr.toString("latin1").replace(/\r\n/g, "\n") === message + "\n"
            && !exists(join(cwd, "output"));
    } else {
        expected = value.exit === 0 && !stdout.length && !stderr.length;
        if (probe) expected &&= keysAreOneModule(files) &&
            readFileSync(join(cwd, "output/module.c")).equals(Buffer.from("int folded(void) { return 42; }\n"));
    }
    save(join(receipt, "files.json"), files);
    return [value, expected && (!probe || equal(inventory(cwd, { exclude: "output" }), inputs))] as const;
}

const keysAreOneModule = (files: FileInventory) => equal(Object.keys(files), ["module.c"]);

async function runCorpus(compiler: string, directory: string, fixtures: string, inputs: Inputs, packages: string, timeout: number) {
    mkdirSync(directory);
    const dependencyInput = inventory(packages);
    const lanePackages = join(directory, "packages");
    copyTree(packages, lanePackages);
    require(equal(inventory(lanePackages), dependencyInput), "Locked package inputs changed before execution");
    const results: Observations = {};
    const failures: string[] = [];
    const kinds: Kinds = {};
    const immutable = new Map<string, [FileInventory, string?]>();
    for (const [fixture, hashes] of Object.entries(inputs)) {
        const workspace = join(directory, fixture);
        require(equal(copyFixture(join(fixtures, fixture), workspace), hashes), "Fixture bytes changed before execution: " + fixture);
        immutable.set(workspace, [hashes]);
        immutable.set(join(fixtures, fixture), [hashes]);
    }
    immutable.set(packages, [dependencyInput]);
    immutable.set(lanePackages, [dependencyInput]);
    const publications = new Map<string, FileInventory | null>();
    const outputs = join(directory, "outputs");
    const runtimeCases = join(directory, "runtime-cases");
    const outputNames = new Set<string>();
    const runtimeNames = new Set<string>();
    const compilerSha = sha(compiler);
    const paths: Paths = Object.keys(inputs).map(fixture => [join(directory, fixture), "<fixture:" + fixture + ">"]);
    paths.push([lanePackages, "<packages>"], [outputs, "<outputs>"]);
    for (const step of corpus()) {
        let workspace = join(directory, step.fixture);
        const isTest = step.args[0] === "test";
        let stepPaths = paths;
        const testOutput = isTest ? "build/tests" : undefined;
        if (isTest) {
            const testWorkspace = join(directory, step.name);
            copyFixture(workspace, testWorkspace);
            workspace = testWorkspace;
            immutable.set(workspace, [inputs[step.fixture], testOutput]);
            stepPaths = [[workspace, "<fixture:" + step.fixture + ">"], ...paths];
        }
        const output = join(outputs, step.name);
        mkdirSync(output, { recursive: true });
        outputNames.add(step.name);
        const args = [...step.args];
        if (["build", "emit-c"].includes(args[0])) args.push("--cache-dir", "../cache/" + step.name);
        const destination = step.artifact && { c: "unit.c", native: EXE, proof: "proof" }[step.artifact];
        if (destination) args.splice(step.artifact === "proof" ? args.length : 2, 0, "-o", "../outputs/" + step.name + "/" + destination);
        const receipt = join(directory, "evidence", step.name);
        const [result, stdout, stderr] = await capture([compiler, ...args], workspace, receipt, timeout);
        const files = inventory(output);
        publications.set(output, inventory(output, { directories: true }));
        if (testOutput) {
            const testImages = join(workspace, testOutput);
            publications.set(testImages, isDirectory(testImages) ? inventory(testImages, { directories: true }) : null);
        }
        save(join(receipt, "files.json"), files);
        let observation: Observation;
        try {
            observation = observe(result.exit, stdout, stderr, files, stepPaths, step.stream);
        } catch (error) {
            failures.push(step.name + ": invalid structured diagnostics (" + errorText(error) + ")");
            observation = observe(result.exit, stdout, stderr, files, stepPaths, "compiler");
        }
        kinds[step.name] = step.artifact;
        let expected = result.exit === step.exit;
        if (step.stream === "diagnostic") {
            const diagnostics: any[] = isObject(observation.stderr) && Array.isArray(observation.stderr.diagnostics)
                ? observation.stderr.diagnostics : [];
            expected &&= diagnostics.some(d => d.code === step.expected && d.severity === "error" && isObject(d.primary));
            if (step.fixture === "invalid" && expected) {
                expected = diagnostics.length === 1 && Boolean(diagnostics[0].related?.length)
                    && diagnostics[0].primary.byte_start === 36 && diagnostics[0].primary.byte_end === 40;
            }
        } else if (step.expected) {
            expected &&= lines(stdout.toString("latin1")).includes(step.expected);
        }
        if (step.exit) expected &&= !readdirSync(output).length && !stdout.length;
        else if (step.artifact === "native") expected &&= statSync(join(output, EXE), { throwIfNoEntry: false })?.isFile() ?? false;
        else if (step.artifact === "c") expected &&= Object.keys(files).some(path => path.endsWith(".c"));
        else if (step.artifact === "proof") {
            expected &&= own(files, "proof/manifest.json") && own(files, "proof/report.json");
            if (expected) {
                try {
                    observation.proofPayload = proofPayload(output, files, compilerSha);
                } catch (error) {
                    failures.push(step.name + ": " + errorText(error));
                    expected = false;
                }
            }
        }
        results[step.name] = observation;
        if (!expected) failures.push(step.name + ": expected status, diagnostic or artifact missing; see " + step.name);
        require(equal(inventory(workspace, { exclude: testOutput }), inputs[step.fixture]), step.name + ": compiler changed the fixture tree");
        if (!expected || step.artifact !== "native" || step.exit) continue;
        const probe = step.fixture === "probe";
        for (const caseName of probe ? ["fold", "unknown-symbol", "missing-source", "missing-assembler"] : ["run"]) {
            const name = step.name + "-" + caseName;
            const runtime = join(runtimeCases, name);
            const [value, passed] = await program(join(output, EXE), runtime, join(directory, "evidence", name), timeout,
                paths, caseName, probe, step.fixture === "runtime", step.name.replace(/^trap-/, ""));
            results[name] = value;
            kinds[name] = null;
            runtimeNames.add(name);
            publications.set(runtime, inventory(runtime, { directories: true }));
            if (!passed) failures.push(name + ": runtime oracle failed");
        }
    }
    for (const [path, [expected, exclude]] of immutable) {
        if (!isDirectory(path) || !equal(inventory(path, { exclude }), expected)) {
            failures.push(path + ": immutable inputs changed before lane completion");
        }
    }
    for (const [path, expected] of publications) {
        const attrs = lstatSync(path, { throwIfNoEntry: false });
        const actual = isDirectory(path) ? inventory(path, { directories: true }) : null;
        if (!equal(actual, expected) || (attrs && !attrs.isDirectory())) failures.push(path + ": publication changed after its receipt");
    }
    for (const [path, names] of [[outputs, outputNames], [runtimeCases, runtimeNames]] as const) {
        if (!equal(new Set(isDirectory(path) ? readdirSync(path) : []), names)) {
            failures.push(path + ": unexpected or missing publication directories");
        }
    }
    return [results, failures, kinds] as const;
}

export async function replay(compiler: string, output: string, name: string, fixtures: string, inputs: Inputs,
    packages: string, timeout: number) {
    const active = join(output, "active");
    try {
        return await runCorpus(compiler, active, fixtures, inputs, packages, timeout);
    } finally {
        if (isDirectory(active)) renameSync(active, join(output, name));
    }
}

export function compare(reference: Observations, other: Observations, kinds: Kinds, crossImplementation = false) {
    const mismatches: Record<string, string[]> = {};
    const cLayoutDifferences: string[] = [];
    for (const name of [...new Set([...Object.keys(reference), ...Object.keys(other)])].sort()) {
        if (!own(reference, name) || !own(other, name)) {
            mismatches[name] = ["missing observation"];
            continue;
        }
        const kind = kinds[name];
        const left = reference[name];
        const right = other[name];
        const useProof = crossImplementation && kind === "proof" && left.proofPayload && right.proofPayload;
        const fields: string[] = (["exit", "stdout", "stderr"] as const).filter(field => !equal(left[field], right[field]));
        const filesMatch = kind === "native" ? equal(new Set(Object.keys(left.files)), new Set(Object.keys(right.files)))
            : useProof ? equal(left.proofPayload, right.proofPayload) : equal(left.files, right.files);
        if (!filesMatch) fields.push("files");
        if (kind === "c" && !filesMatch) cLayoutDifferences.push(name);
        if (fields.length) mismatches[name] = fields;
    }
    return { mismatches, c_layout_differences: cLayoutDifferences };
}

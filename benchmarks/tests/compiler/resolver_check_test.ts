import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { cpSync, existsSync, lstatSync, readFileSync, renameSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment } from "../../src/build/build_trace.ts";
import { cli, digest, files, integer, median, newDirectory, runCli, sha256, UsageError } from "../../src/shared/harness.ts";
import { repositoryRoot } from "../../src/shared/paths.ts";

const appManifest = `manifest-version = 1
[package]
name = "resolver-check-app"
version = "0.1.0"
source-root = "src"
[targets.zeo-dev]
kind = "executable"
root-module = "driver"
`;

const templateStep = `
[build-steps.protocol]
tool = "zeo:template"
inputs = ["module.tpl", "value.txt"]
outputs = { protocol = "module.tpl" }
`;
const mainText = `use protocol;
private fn adjust(value: i32) -> i32 { return value + 2; }
fn main() -> i32 { return adjust(protocol.answer()); }
`;
const testText = 'test "resolution view" { const value: i32 = counter(); _ = value; }\n';
const errorTest = testText.replace("counter()", "true");
const factBytes = 1024 * 66 + 256;
const codegenPhases = ["lower", "emit_c", "toolchain", "preprocess", "compile_c", "link", "publish"];
const resolverPhases = [
    "resolve_packages", "resolve_payload", "resolve_discovery", "resolve_source_io", "resolve_parse",
    "resolve_collect", "resolve_imports", "resolve_bind", "resolve_test_scan", "resolve_test_scan_hit",
];

type Fixture = "app" | "compiler";
type Trace = NonNullable<Awaited<ReturnType<typeof readTrace>>>;
type DiagnosticBatch = { diagnostics: { code: string; message: string; primary: { line: number } | null }[] };

function fixture(work: string, kind: Fixture, packages: string) {
    newDirectory(work);
    const src = join(work, "src", "driver");
    newDirectory(src);
    const manifest = join(work, "package.toml");
    const lock = join(work, "package.lock");
    const main = join(src, "main.zeo");
    const pairedSource = join(src, "zz_counter.zeo");
    const sidecar = join(src, "zz_counter_test.zeo");
    const lexer = kind === "compiler" ? join(src, "literal.zeo") : undefined;
    const generated = join(work, "value.txt");
    const packagesCopy = join(work, "packages");
    const compiler = join(repositoryRoot, "compiler");
    if (kind === "compiler") {
        cpSync(join(compiler, "src", "lexer"), src, { recursive: true });
        cpSync(join(compiler, "src", "native"), join(work, "src", "native"), { recursive: true });
        cpSync(join(compiler, "package.lock"), lock);
        cpSync(packages, packagesCopy, { recursive: true });
    } else {
        newDirectory(packagesCopy);
    }
    const base = kind === "compiler" ? readFileSync(join(compiler, "package.toml"), "utf8") : appManifest;
    writeFileSync(manifest, base + templateStep);
    writeFileSync(main, mainText);
    writeFileSync(pairedSource, "fn counter() -> i32 { return 1; }\n");
    writeFileSync(sidecar, testText);
    writeFileSync(join(work, "module.tpl"), "pub fn answer() -> i32 { return {{include:value.txt}}; }\n");
    writeFileSync(generated, "40");
    return { manifest, lock, main, pairedSource, sidecar, lexer, generated, packagesCopy };
}

function diagnostics(stderr: string) {
    return stderr.split(/\r?\n/).filter(line => line.startsWith('{"diagnostics":')).map(line => JSON.parse(line) as DiagnosticBatch);
}

function checkStderr(stderr: string) {
    return (stderr.match(/[^\n]*\n|[^\n]+$/g) ?? []).filter(line => !line.startsWith('{"kind":"zeo.build.trace.v1",')).join("");
}

function diagnosticLine(line: string) {
    return line.startsWith('{"diagnostics":[{') || line.startsWith("error: ");
}

async function exercise(compiler: string, packages: string, work: string, output: string, kind: Fixture, timeout: number) {
    const project = fixture(work, kind, packages);
    const cache = join(work, "cache");
    const env = { ...traceEnvironment(true, false, false), CC: join(work, "unavailable-cc") };
    const evidence: Record<string, { ms: number; firstDiagnosticMs?: number; phases: Trace["phases"] }> = {};

    if (kind === "app") {
        const lockLog = join(output, "lock-setup");
        newDirectory(lockLog);
        const locked = await capture([compiler, "lock", project.manifest], lockLog, timeout, env, work);
        assert.equal(locked.exit, 0, locked.stderr);
    }
    const originalLock = readFileSync(project.lock, "utf8");
    async function check(label: string, cached: boolean, status: number, expectedPackages: number, target: string) {
        const logs = join(output, label);
        newDirectory(logs);
        const args = ["check", project.manifest, "--target", target, "--locked", "--package-cache", project.packagesCopy,
            "--diagnostic-format=json"];
        const result = await capture([compiler, ...args, ...(cached ? ["--cache-dir", cache] : ["--no-cache"])],
            logs, timeout, env, work, status === 0 ? undefined : diagnosticLine);
        assert.equal(result.timedOut, false, label);
        assert.equal(result.launchError, undefined, label);
        assert.equal(result.exit, status, result.stderr);
        const trace = await readTrace(result.stderr);
        assert.ok(trace && trace.success === (status === 0), label);
        assert.equal(trace.phases.resolve_packages.calls, expectedPackages, label);
        assert.equal(trace.generated_files + trace.generated_bytes, 0, label);
        assert.equal(trace.object_hits + trace.object_misses + trace.link_hits + trace.link_misses, 0, label);
        for (const phase of codegenPhases) assert.equal(trace.phases[phase].calls, 0, `${label} ${phase}`);
        if (status !== 0) assert.ok(result.first_diagnostic_seconds !== undefined, label);
        evidence[label] = {
            ms: result.wall_seconds * 1000,
            firstDiagnosticMs: result.first_diagnostic_seconds === undefined ? undefined : result.first_diagnostic_seconds * 1000,
            phases: trace.phases,
        };
        const stderr = checkStderr(readFileSync(result.stderr, "utf8"));
        const records = diagnostics(stderr);
        if (status !== 0) assert.ok(stderr.split(/\r?\n/).some(diagnosticLine), label);
        console.error(`${kind} ${label} ${result.wall_seconds.toFixed(3)}s`);
        return { trace, records, stderr, stdout: readFileSync(result.stdout, "utf8") };
    }

    async function compare(label: string, status = 0, expectedPackages = 1, target = "zeo-dev") {
        const actual = await check(label, true, status, expectedPackages, target);
        const oracle = await check(label + "-clean", false, status, expectedPackages, target);
        assert.equal(actual.stderr, oracle.stderr, label);
        assert.equal(actual.stdout, oracle.stdout, label);
        return actual;
    }

    const cold = await compare("cold");
    const warm = await compare("warm");
    for (const phase of ["resolve_discovery", "resolve_source_io", "resolve_parse", "resolve_imports", "resolve_bind"]) {
        assert.ok(cold.trace.phases[phase].calls > 0, phase);
    }
    assert.equal(cold.trace.phases.resolve_payload.calls, kind === "compiler" ? 2 : 0);
    assert.equal(cold.trace.phases.resolve_test_scan_hit.calls, 0);
    assert.ok(warm.trace.phases.resolve_test_scan_hit.calls > 0);
    assert.ok(warm.trace.phases.resolve_parse.calls < cold.trace.phases.resolve_parse.calls);

    const source = project.lexer ? mainText : mainText.replace("value + 2", "value + 3");
    if (project.lexer) {
        const lexer = readFileSync(project.lexer, "utf8");
        assert.ok(lexer.includes("bits & 0x3f"));
        writeFileSync(project.lexer, lexer.replace("bits & 0x3f", "bits & 0x3e"));
    }
    writeFileSync(project.main, source);
    const privateEdit = await compare("private");
    assert.ok(privateEdit.trace.phases.resolve_test_scan_hit.calls > 0);
    assert.equal(privateEdit.trace.phases.resolve_test_scan_hit.calls, warm.trace.phases.resolve_test_scan_hit.calls - 1);
    assert.equal(privateEdit.trace.phases.resolve_parse.calls, warm.trace.phases.resolve_parse.calls + 1);
    const invalid = source.replace(/value \+ [23]/, "false");
    writeFileSync(project.main, invalid);
    const error = await compare("private-error", 1);
    writeFileSync(project.main, "\n\n" + invalid);
    const shifted = await compare("shifted-error", 1);
    assert.ok(error.records[0]?.diagnostics[0]?.primary);
    assert.equal(shifted.records[0]?.diagnostics[0]?.primary?.line, error.records[0].diagnostics[0].primary.line + 2);

    writeFileSync(project.main, "use late;\n" + source.replace("protocol.answer()", "late.answer() + protocol.answer()"));
    const missing = await compare("missing-import", 1);
    assert.match(JSON.stringify(missing.records), /module/i);
    const late = join(work, "src", "late");
    newDirectory(late);
    writeFileSync(join(late, "entry.zeo"), "pub fn answer() -> i32 { return 1; }\n");
    await compare("new-import");
    renameSync(late, late + "-saved");
    await compare("removed-import", 1);
    writeFileSync(project.main, source);

    const discovered = join(work, "src", "driver", "discovered.zeo");
    writeFileSync(discovered, "fn discovered() -> i32 { return false; }\n");
    const newSource = await compare("new-source", 1);
    assert.match(JSON.stringify(newSource.records), /discovered\.zeo/);
    renameSync(discovered, discovered + ".saved");
    await compare("removed-source");

    writeFileSync(project.sidecar, errorTest);
    const failedTest = await compare("test-only", 1);
    assert.match(JSON.stringify(failedTest.records), /zz_counter_test\.zeo/);
    renameSync(project.sidecar, project.sidecar + ".saved");
    await compare("missing-sidecar");
    writeFileSync(project.sidecar, errorTest);
    const addedTest = await compare("new-sidecar", 1);
    assert.match(JSON.stringify(addedTest.records), /zz_counter_test\.zeo/);
    const malformed = 'test "resolution view" { const value: i32 = ; }\n';
    writeFileSync(project.sidecar, malformed);
    const malformedTest = await compare("malformed-test", 1);
    writeFileSync(project.sidecar, "\n\n" + malformed);
    const shiftedTest = await compare("malformed-test-shifted", 1);
    assert.equal(malformedTest.records[0]?.diagnostics[0]?.code, "E9000");
    assert.equal(malformedTest.records[0]?.diagnostics[0]?.primary, null);
    assert.equal(shiftedTest.stderr, malformedTest.stderr);

    writeFileSync(project.sidecar, testText.replace("counter()", "1"));
    renameSync(project.pairedSource, project.pairedSource + ".saved");
    const orphan = await compare("orphan-sidecar", 1);
    assert.match(orphan.stderr, /sidecar needs paired implementation file zz_counter\.zeo/);
    renameSync(project.pairedSource + ".saved", project.pairedSource);
    writeFileSync(project.sidecar, testText);
    const restoredSidecar = await compare("sidecar-restored");
    assert.ok(restoredSidecar.trace.phases.resolve_test_scan.calls > 1);

    writeFileSync(project.lock, originalLock + "\n# changed lock bytes\n");
    const onlyLock = await compare("lockfile");
    assert.equal(onlyLock.trace.phases.resolve_test_scan_hit.calls, restoredSidecar.trace.phases.resolve_test_scan.calls);
    writeFileSync(project.lock, originalLock.replace("lock-version = 1", "lock-version = 2"));
    const badLock = await compare("lockfile-invalid", 1);
    assert.match(JSON.stringify(badLock.records), /lockfile/i);
    writeFileSync(project.lock, originalLock);
    renameSync(project.lock, project.lock + ".saved");
    const missingLock = await compare("lockfile-missing", 1, 0);
    assert.match(missingLock.stderr, /lockfile/i);
    renameSync(project.lock + ".saved", project.lock);

    writeFileSync(project.generated, "false");
    const generated = await compare("generated-invalid", 1);
    assert.match(JSON.stringify(generated.records), /generated\.zeo/);
    writeFileSync(project.generated, "41");
    await compare("generated");
    renameSync(project.generated, project.generated + ".saved");
    const missingGenerated = await compare("generated-missing", 1);
    assert.match(missingGenerated.stderr, /^error: build input 'value\.txt' could not be read \[E9000\]/);
    renameSync(project.generated + ".saved", project.generated);
    await compare("generated-restored");

    const factCache = join(cache, "check-test-facts-v1");
    const [slot] = files(factCache);
    assert.ok(slot);
    writeFileSync(project.sidecar, errorTest);
    await compare("test-fact-valid", 1);
    const [header, image, ...savedFacts] = readFileSync(slot, "utf8").split("\n");
    const tested = sha256(errorTest);
    assert.ok(savedFacts.includes(tested + "1"));
    const duplicate = [image, tested + "0", ...savedFacts].join("\n");
    writeFileSync(slot, header.split("\t")[0] + "\t" + sha256(duplicate) + "\n" + duplicate);
    assert.equal((await compare("conflicting-facts", 1)).trace.phases.resolve_test_scan_hit.calls, 0);
    assert.ok((await compare("conflicting-facts-restored", 1)).trace.phases.resolve_test_scan_hit.calls > 0);
    writeFileSync(project.sidecar, testText);

    writeFileSync(slot, "bad envelope");
    const rebuilt = await compare("corrupt");
    assert.equal(rebuilt.trace.phases.resolve_test_scan_hit.calls, 0);
    writeFileSync(slot, "x".repeat(factBytes + 1));
    const oversized = await compare("oversized");
    assert.equal(oversized.trace.phases.resolve_test_scan_hit.calls, 0);
    assert.ok((await compare("recovery")).trace.phases.resolve_test_scan_hit.calls > 0);

    if (kind === "compiler") {
        const coreSource = files(join(project.packagesCopy, "zeo", "zeo-core", "0.2.7")).find(path => path.endsWith(".zeo"));
        assert.ok(coreSource);
        const bytes = readFileSync(coreSource);
        const time = statSync(coreSource);
        const modified = Buffer.from(bytes);
        modified[0] ^= 1;
        writeFileSync(coreSource, modified);
        utimesSync(coreSource, time.atime, time.mtime);
        const rewritten = statSync(coreSource);
        assert.equal(rewritten.size, time.size);
        assert.equal(rewritten.mtime.getTime(), time.mtime.getTime());
        const tampered = await compare("registry-payload", 1);
        assert.match(JSON.stringify(tampered.records), /integrity/i);
        writeFileSync(coreSource, bytes);
        const added = join(project.packagesCopy, "zeo", "zeo-core", "0.2.7", "src", "added.zeo");
        assert.ok(!existsSync(added));
        writeFileSync(added, "fn extra() -> i32 { return 0; }");
        const expanded = await compare("registry-addition", 1);
        assert.match(JSON.stringify(expanded.records), /integrity/i);
        renameSync(added, join(work, "added-payload.saved"));
        await compare("registry-recovery");
    } else {
        const integration = join(work, "src", "integration");
        newDirectory(integration);
        writeFileSync(join(integration, "main.zeo"), "fn main() -> i32 { return 0; }\n");
        writeFileSync(join(integration, "standalone_test.zeo"), 'test "integration" { const value: i32 = 1; _ = value; }\n');
        writeFileSync(project.manifest, readFileSync(project.manifest, "utf8") +
            '\n[targets.integration]\nkind = "executable"\nroot-module = "integration"\nintegration-test = true\n');
        await compare("integration-sidecar", 0, 1, "integration");
    }

    const facts = files(factCache);
    assert.ok(facts.length <= 16);
    for (const path of facts) {
        assert.match(path.replaceAll("\\", "/"), /\/[0-9a-f]\.cache$/);
        assert.ok(statSync(path).size <= factBytes);
    }
    assert.ok(!existsSync(join(work, ".zeo-cache")));
    writeFileSync(join(output, "samples.json"), JSON.stringify(evidence, null, 2) + "\n");
    return evidence;
}

async function publishedSourceRace(compiler: string, work: string, output: string, timeout: number) {
    newDirectory(work);
    newDirectory(output);
    const sourceRoot = join(work, "src", "driver");
    const packageCache = join(work, "packages");
    const published = join(packageCache, "zeo", "helper", "0.1.0");
    const publishedRoot = join(published, "src");
    const math = join(publishedRoot, "math");
    const extra = join(publishedRoot, "extra");
    const parent = join(publishedRoot, "parent");
    const nested = join(parent, "nested");
    for (const directory of [sourceRoot, math, extra, nested]) newDirectory(directory);
    const manifest = join(work, "package.toml");
    writeFileSync(manifest, appManifest +
        '\n[dependencies]\nlib = { registry = "zeo", package = "helper", version = "0.1.0" }\n');
    writeFileSync(join(published, "package.toml"),
        'manifest-version = 1\n[package]\nname = "helper"\nversion = "0.1.0"\nsource-root = "src"\n');
    writeFileSync(join(sourceRoot, "main.zeo"), "fn main() -> i32 { return 0; }\n");
    const sidecar = join(sourceRoot, "main_test.zeo");
    const mathSource = join(math, "entry.zeo");
    const extraSource = join(extra, "entry.zeo");
    const nestedSource = join(nested, "entry.zeo");
    const original = "pub fn answer() -> bool { return true; }\n";
    const replacement = "pub fn answer() -> i32 { return 2; }\n";
    writeFileSync(mathSource, original);
    writeFileSync(nestedSource, replacement);
    const args = [manifest, "--package-cache", packageCache];
    const lockLogs = join(output, "lock");
    newDirectory(lockLogs);
    const env = traceEnvironment(true, false, false);
    const locked = await capture([compiler, "lock", ...args], lockLogs, timeout, env, work);
    assert.equal(locked.exit, 0, locked.stderr);
    const check = ["check", ...args, "--target", "zeo-dev", "--locked", "--diagnostic-format=json", "--explain"];

    const cases = [
        { name: "changed-bytes", module: "math", source: mathSource, clean: 1, during: 1, diagnostic: /integrity verification/ },
        { name: "new-member", module: "extra", source: extraSource, clean: 1, during: 1, diagnostic: /module|integrity/i },
        { name: "real-directory", module: "parent.nested", directory: nested, clean: 0, during: 0, link: false },
        { name: "linked-directory", module: "parent.nested", directory: nested, clean: 0, during: 1, link: true, diagnostic: /integrity verification/ },
        { name: "linked-ancestor", module: "parent.nested", directory: parent, clean: 0, during: 1, link: true, diagnostic: /integrity verification/ },
        { name: "linked-source-root", module: "parent.nested", directory: publishedRoot, clean: 0, during: 1, link: true, diagnostic: /integrity verification/ },
    ];
    for (const scenario of cases) {
        const { name: variant, module, directory, source } = scenario;
        // Keep test-only resolution behind a source scan after the production report.
        writeFileSync(sidecar, "// padding for the test-only resolver scan\n".repeat(30_000) +
            `use lib.${module} as imported;\ntest "test-only registry import" { const result: i32 = imported.answer(); _ = result; }\n`);
        const logs = join(output, variant);
        newDirectory(logs);
        const controlLogs = join(logs, "control");
        newDirectory(controlLogs);
        const clean = await capture([compiler, ...check, "--no-cache"], controlLogs, timeout, env, work);
        assert.equal(clean.exit, scenario.clean, clean.stderr);
        const cleanDiagnostic = checkStderr(readFileSync(clean.stderr, "utf8"));
        if (variant === "changed-bytes") assert.match(cleanDiagnostic, /E0301/);
        if (variant === "new-member") assert.match(cleanDiagnostic, /module/i);
        const running = spawn(compiler, [...check, "--cache-dir", join(work, variant)], {
            cwd: work, env, timeout: timeout * 1000, windowsHide: true, stdio: ["ignore", "pipe", "pipe"],
        });
        const closed = once(running, "close");
        let stdout = "";
        let stderr = "";
        let mutated = false;
        const originalDirectory = join(work, variant + "-original");
        running.stdout.setEncoding("utf8").on("data", (chunk: string) => {
            stdout += chunk;
            if (!mutated && stdout.includes('"mode":"production"')) {
                if (directory) {
                    renameSync(directory, originalDirectory);
                    if (scenario.link) {
                        symlinkSync(originalDirectory, directory, process.platform === "win32" ? "junction" : "dir");
                    } else {
                        cpSync(originalDirectory, directory, { recursive: true });
                    }
                } else if (source) {
                    writeFileSync(source, replacement);
                }
                mutated = true;
            }
        });
        running.stderr.setEncoding("utf8").on("data", (chunk: string) => { stderr += chunk; });
        const [exit, signal] = await closed;
        writeFileSync(join(logs, "stdout.log"), stdout);
        const errorLog = join(logs, "stderr.log");
        writeFileSync(errorLog, stderr);
        assert.equal(signal, null, variant);
        assert.ok(mutated, variant);
        assert.equal(exit, scenario.during, errorLog);
        if (scenario.diagnostic) assert.match(checkStderr(stderr), scenario.diagnostic);
        if (directory) {
            assert.equal(lstatSync(directory).isSymbolicLink(), scenario.link);
            assert.equal(readFileSync(nestedSource, "utf8"), replacement);
            renameSync(directory, join(work, variant + "-replacement"));
            renameSync(originalDirectory, directory);
        } else if (variant === "changed-bytes") {
            writeFileSync(mathSource, original);
        } else if (source) {
            renameSync(source, join(work, "added-source.saved"));
        }
        const trace = await readTrace(errorLog);
        assert.ok(trace && trace.success === (scenario.during === 0));
        assert.equal(trace.phases.resolve_payload.calls, 1);
        assert.equal(trace.generated_files + trace.generated_bytes, 0);
        assert.equal(trace.object_hits + trace.object_misses + trace.link_hits + trace.link_misses, 0);
        for (const phase of codegenPhases) assert.equal(trace.phases[phase].calls, 0, `${variant} ${phase}`);
    }
}

async function main() {
    const config = cli("tests/compiler/resolver_check_test.ts --compiler PATH --package-cache DIR --output NEW_DIR --work NEW_DIR [--timeout SECONDS] [--samples N]", {
        compiler: { type: "string" }, "package-cache": { type: "string" }, output: { type: "string" }, work: { type: "string" },
        timeout: { type: "string", default: "60" }, samples: { type: "string", default: "1" },
    });
    if (!config) return 0;
    const compiler = resolve(config.required("compiler"));
    const packages = resolve(config.required("package-cache"));
    const work = resolve(config.required("work"));
    const output = resolve(config.required("output"));
    const timeout = integer(config.required("timeout"));
    const samples = integer(config.required("samples"));
    if (timeout < 1 || timeout > 2_147_483 || samples < 1) throw new UsageError("timeout and samples must be positive");
    newDirectory(work);
    newDirectory(output);
    await publishedSourceRace(compiler, join(work, "registry-races"), join(output, "registry-races"), timeout);
    const medians: Record<string, Record<string, number>> = {};
    const phaseMedians: Record<string, Record<string, Record<string, number>>> = {};
    const scanHitCounts: Record<string, Record<string, number[]>> = {};
    for (const kind of ["app", "compiler"] as const) {
        const values: Record<string, number[]> = {};
        const phases: Record<string, Record<string, number[]>> = {};
        const hits: Record<string, number[]> = {};
        for (let sample = 1; sample <= samples; sample++) {
            const suffix = join(kind, String(sample));
            const result = await exercise(compiler, packages, join(work, suffix), join(output, suffix), kind, timeout);
            for (const [name, step] of Object.entries(result)) {
                (values[name] ??= []).push(step.ms);
                (hits[name] ??= []).push(step.phases.resolve_test_scan_hit.calls);
                const samplePhases = phases[name] ??= {};
                for (const phase of resolverPhases) {
                    (samplePhases[phase] ??= []).push(step.phases[phase].wall_ns / 1e6);
                }
            }
        }
        medians[kind] = Object.fromEntries(Object.entries(values).map(([name, durations]) => [name, median(durations)]));
        scanHitCounts[kind] = hits;
        phaseMedians[kind] = Object.fromEntries(Object.entries(phases).map(([name, samplePhases]) => [
            name, Object.fromEntries(Object.entries(samplePhases).map(([phase, durations]) => [phase, median(durations)])),
        ]));
    }
    writeFileSync(join(output, "summary.json"), JSON.stringify({
        compilerSha256: digest(compiler), host: `${process.platform}-${process.arch}`, samples, medians, phaseMedians, scanHitCounts,
    }, null, 2) + "\n");
    return 0;
}

await runCli(import.meta.main, main);

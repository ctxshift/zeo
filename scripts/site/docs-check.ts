import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { configureNativeTools, root, suffix } from "../cli/runtime.ts";
import { singleDiagnostic } from "../verify/common.ts";
import { checkDocuments, type Example } from "./docs-markup.ts";

const usage = "mise run docs:check [-- --compiler PATH [--scratch DIR]]";

export function repositoryFiles(directory: string) {
    const git = spawnSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], {
        cwd: directory, encoding: "utf8", timeout: 30_000, maxBuffer: 32 * 1024 * 1024,
    });
    if (git.error) throw git.error;
    if (git.status !== 0) throw Error(`git ls-files failed (${git.signal ?? git.status}): ${git.stderr.trim()}`);
    return new Set(git.stdout.split("\0").filter(file => file && statSync(join(directory, file), { throwIfNoEntry: false })?.isFile()).sort());
}

function capture(program: string, args: string[], directory: string, step: string, expected: number) {
    const result = spawnSync(program, args, { cwd: directory, timeout: 30_000, maxBuffer: 1024 * 1024, windowsHide: true });
    const stdout = join(directory, `${step}.stdout.log`);
    const stderr = join(directory, `${step}.stderr.log`);
    writeFileSync(stdout, result.stdout ?? "");
    writeFileSync(stderr, result.stderr ?? "");
    if (result.error || result.status !== expected) {
        const outcome = result.error?.message ?? `expected exit ${expected}, got ${result.signal ?? result.status}`;
        throw Error(`${step} ${outcome}. See ${stdout} and ${stderr}`);
    }
    return result;
}

function runExample(compiler: string, example: Example, directory: string, runtime: string) {
    mkdirSync(directory);
    const source = "example.zeo";
    writeFileSync(join(directory, source), example.code);
    if (example.mode === "run") {
        const executable = "example" + suffix;
        capture(compiler, ["build", source, "--runtime-root", runtime, "--no-cache", "--linker", "system", "-o", executable],
            directory, "build", 0);
        capture(join(directory, executable), [], directory, "program", example.exit);
        return;
    }
    const rejection = example.mode === "reject";
    const result = capture(compiler, ["check", source, "--diagnostic-format=json"], directory, "check", rejection ? 1 : 0);
    if (rejection) {
        const diagnostic = singleDiagnostic(result.stderr, "rejected example");
        if (diagnostic.severity !== "error" || diagnostic.code !== example.diagnostic
            || !diagnostic.message.includes(example.message) || !diagnostic.primary
            || basename(diagnostic.primary.path) !== source) {
            throw Error(`expected ${example.diagnostic} containing ${JSON.stringify(example.message)} in ${source}`);
        }
    }
}

function requireSelfHostedCompiler(compiler: string, directory: string) {
    const identity = capture(compiler, ["--build-info"], directory, "compiler", 0).stdout.toString().trim();
    if (!/^zeo \S+\r?\nmanifest parser: \S+\r?\nlanguage surface: \S+/m.test(identity)) {
        throw Error(`supplied executable did not report Zeo build identity. See ${directory}`);
    }
    // Both compilers report build identity. Only the self-hosted driver exposes its syntax tree.
    const probe = "compiler-probe.zeo";
    writeFileSync(join(directory, probe), "fn main() -> i32 { return 0; }\n");
    try {
        const output = capture(compiler, ["parse", probe], directory, "compiler-probe", 0).stdout.toString();
        if (!/^Function\t\d+\t\d+\t\d+\r?$/m.test(output) || !/^File\t\d+\t\d+\t\d+\r?$/m.test(output)) {
            throw Error(`parse did not report function and file syntax nodes. See ${directory}`);
        }
    } catch (error) {
        throw Error(`--compiler requires a self-hosted Zeo executable. ${error instanceof Error ? error.message : String(error)}`);
    }
    console.log(identity);
}

function runExamples(compiler: string, examples: Example[], scratch: string, runtime: string) {
    if (examples.length === 0) throw Error("no marked documentation examples found");
    mkdirSync(scratch, { recursive: true });
    const session = mkdtempSync(join(scratch, "run-"));
    console.log(`Documentation example evidence: ${session}`);
    requireSelfHostedCompiler(compiler, session);
    if (examples.some(example => example.mode === "run")) configureNativeTools();
    let failed = 0;
    for (const [index, example] of examples.entries()) {
        const directory = join(session, String(index + 1));
        const location = `${example.file}:${example.line}`;
        try {
            runExample(compiler, example, directory, runtime);
            console.log(`${location}: ${example.mode} passed`);
        } catch (error) {
            failed++;
            console.error(`${location}: ${example.mode} failed. ${error instanceof Error ? error.message : String(error)}. Evidence: ${directory}`);
        }
    }
    console.log(`Documentation examples: ${examples.length - failed} passed, ${failed} failed`);
    return failed;
}

export function main(args: string[], directory = root) {
    const { values } = parseArgs({ args, options: { compiler: { type: "string" }, scratch: { type: "string" }, help: { type: "boolean" } } });
    if (values.help) {
        console.log(usage);
        return 0;
    }
    if (values.scratch !== undefined && !values.compiler) throw Error("--scratch requires --compiler PATH");
    if (values.compiler === "" || values.scratch === "") throw Error("compiler and scratch paths must be nonempty");

    const files = repositoryFiles(directory);
    const result = checkDocuments(files, file => readFileSync(join(directory, file), "utf8"));
    for (const { file, line, message } of result.problems) console.error(`${file}:${line}: ${message}`);
    console.log(`Documentation structure: ${result.documents} pages, ${result.adrs} ADRs, ${result.problems.length} problems`);
    let exampleFailures = 0;
    if (values.compiler) {
        const scratch = resolve(values.scratch ?? join(directory, "target/docs-check"));
        exampleFailures = runExamples(resolve(values.compiler), result.examples, scratch, directory);
    } else {
        console.log(`Documentation examples: ${result.examples.length} marked, none executed. Pass --compiler PATH to exercise them.`);
    }
    return result.problems.length || exampleFailures ? 1 : 0;
}

if (import.meta.main) {
    try {
        process.exitCode = main(process.argv.slice(2));
    } catch (error) {
        console.error(error instanceof Error ? error.message : String(error));
        process.exitCode = 1;
    }
}

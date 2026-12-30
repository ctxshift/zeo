import { cpSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { command, digest, exitCode, record, require, singleDiagnostic, text } from "../verify/common.ts";
import { configureNativeTools, root, suffix } from "./runtime.ts";
import type { Result } from "./test-process.ts";

const valid = "fn identity<T>(value: T) -> T { return move value; }\n" +
    "fn main() -> i32 { return identity::<i32>(20) + 22; }\n";
const invalid = "fn main() -> i32 { return true; }\n";
const layout = join(root, "tests/fixtures/test_layout");
const runtimeArgs = ["--profile", "iteration", "--runtime-root", root];
type Run = (step: string, argv: string[], cwd: string, expected: number, env?: NodeJS.ProcessEnv) => ReturnType<typeof command>;
type Case = (zeo: string, cwd: string, run: Run) => void;

const cases = new Map<string, { native: boolean; verify: Case }>([
    ["check", { native: false, verify(zeo, cwd, run) {
        writeFileSync(join(cwd, "valid.zeo"), valid);
        const result = run("check", [zeo, "check", "valid.zeo"], cwd, 0);
        require(result.stderr.length === 0, "Valid source produced diagnostics");
    } }],
    ["diagnostics", { native: false, verify(zeo, cwd, run) {
        writeFileSync(join(cwd, "invalid.zeo"), invalid);
        const result = run("diagnostics", [zeo, "check", "invalid.zeo", "--diagnostic-format=json"], cwd, 1);
        const diagnostic = singleDiagnostic(result.stderr, "diagnostics");
        const primary = diagnostic.primary;
        require(result.stdout.length === 0 && diagnostic.severity === "error" && diagnostic.code === "E0301" &&
            diagnostic.message === "expected i32, found bool" && primary?.path === "invalid.zeo" &&
            primary.byte_start === invalid.indexOf("true") && primary.byte_end === invalid.indexOf("true") + 4,
            "Expected E0301 at the bool return expression");
    } }],
    ["native", { native: true, verify(zeo, cwd, run) {
        writeFileSync(join(cwd, "main.zeo"), valid);
        const executable = join(cwd, "program" + suffix);
        run("native-build", [zeo, "build", "main.zeo", "-o", executable, ...runtimeArgs], cwd, 0);
        run("native-exec", [executable], cwd, 42);
    } }],
    ["native-static-export", { native: true, verify(zeo, cwd, run) {
        writeFileSync(join(cwd, "main.zeo"), "static X: i32 = 42;\n" +
            "export C fn zs_f0_n1_d0_X() -> i32 { return X; }\n" +
            "fn main() -> i32 { return X; }\n");
        const executable = join(cwd, "program" + suffix);
        run("static-export-build", [zeo, "build", "main.zeo", "-o", executable, ...runtimeArgs], cwd, 0);
        run("static-export-exec", [executable], cwd, 42);
    } }],
    ["package-tests", { native: true, verify(zeo, cwd, run) {
        cpSync(join(layout, "package.toml"), join(cwd, "package.toml"));
        cpSync(join(layout, "src"), join(cwd, "src"), { recursive: true });
        const result = run("package-tests", [zeo, "test", "package.toml", "--filter", "paired private", ...runtimeArgs], cwd, 0);
        const expected = "PASS app::counter_test::paired private case\n1 passed; 0 failed\n";
        require(text(result.stdout) === expected && result.stderr.length === 0, "Expected exactly the selected package test to pass");
    } }],
    ["loose-tests", { native: true, verify(zeo, cwd, run) {
        const source = join(cwd, "main.zeo");
        const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => name.toUpperCase() !== "ZEO_TEST_INDEX"));
        const args = [zeo, "test", "main.zeo", ...runtimeArgs];
        const first = 'test "first" {}\n';
        writeFileSync(source, first + 'test "second" {}\n');
        const passed = run("loose-tests-pass", args, cwd, 0, env);
        require(text(passed.stdout) === "PASS first\nPASS second\n2 passed; 0 failed\n" && passed.stderr.length === 0,
            "Expected both loose-file tests to pass");

        writeFileSync(source, first + 'test "second" { return Result.Err(17); }\n');
        const failed = run("loose-tests-fail", args, cwd, 1, env);
        const output = text(failed.stdout);
        require(output.startsWith("PASS first\nFAIL second: propagated Result error\n") &&
            output.includes("Zeo test error code: 17\n") && output.endsWith("1 passed; 1 failed\n"),
            "Expected the second loose-file test to report its own Result error");
    } }],
]);

export function prepareSelfHostedTests(args: string[], identify: (digest: string, native: boolean) => void) {
    const { values } = parseArgs({ args, options: {
        compiler: { type: "string" }, case: { type: "string", multiple: true },
        list: { type: "boolean" }, help: { type: "boolean", short: "h" },
    } });
    if (values.help) {
        console.log("Usage: mise run test -- --compiler PATH [--case NAME ...] | --list");
        return;
    }
    if (values.list) {
        require(values.compiler === undefined && !values.case, "Use --list by itself");
        console.log([...cases.keys()].join("\n"));
        return;
    }
    require(values.compiler, "Supply an already built self-hosted Zeo with --compiler PATH. See mise run test -- --help.");
    const names = values.case ?? [...cases.keys()];
    require(new Set(names).size === names.length, "Select each case at most once");
    const selected = names.map(name => {
        const entry = cases.get(name);
        require(entry, `Unknown self-hosted test case ${JSON.stringify(name)}. See mise run test -- --list.`);
        return { name, ...entry };
    });
    const zeo = realpathSync(resolve(root, values.compiler));
    require(statSync(zeo).isFile(), `Expected a compiler executable file at ${zeo}`);
    const evidenceRoot = join(root, "artifacts/self-hosted-tests");
    mkdirSync(evidenceRoot, { recursive: true });
    const evidence = mkdtempSync(join(evidenceRoot, "run-"));
    console.log(`Self-hosted test logs: ${evidence}`);
    const run: Run = (step, argv, cwd, expected, env) => {
        const result = command(argv, cwd, 60, env);
        const exit = exitCode(result.status, result.signal);
        writeFileSync(join(evidence, `${step}.stdout`), result.stdout ?? "");
        writeFileSync(join(evidence, `${step}.stderr`), result.stderr ?? "");
        record(join(evidence, `${step}.json`), { argv, cwd, expected, exit, error: result.error?.message });
        if (result.error) throw result.error;
        require(exit === expected, `${step} exited ${exit}, expected ${expected}`);
        return result;
    };
    // The reference shares the build-info format. Only the self-hosted driver has the source stage.
    const probe = join(layout, "src/app/counter.zeo");
    try {
        const source = run("self-hosted-probe", [zeo, "source", probe], root, 0);
        require(source.stdout.equals(readFileSync(probe)) && source.stderr.length === 0, "Source probe returned unexpected output");
    } catch (error) {
        throw Error(`Expected a self-hosted Zeo compiler at ${zeo}: ${error.message}`);
    }
    const info = run("build-info", [zeo, "--build-info"], root, 0);
    const executable = /^executable: (.+)$/m.exec(text(info.stdout))?.[1];
    require(executable && realpathSync(executable) === zeo, "Build info did not identify the supplied executable");
    const sha256 = digest(zeo);
    record(join(evidence, "compiler.json"), { executable: zeo, sha256 });
    process.stdout.write(info.stdout);
    const native = selected.some(entry => entry.native);
    if (native) configureNativeTools();
    identify(sha256, native);

    return (): Result => {
        const workspace = mkdtempSync(join(tmpdir(), "zeo-self-hosted-tests-"));
        const counts = { passed: 0, failed: 0, skipped: 0 };
        const slowTests: NonNullable<Result["slowTests"]> = [];
        try {
            for (const { name, verify } of selected) {
                const cwd = join(workspace, name);
                mkdirSync(cwd);
                const started = performance.now();
                try {
                    verify(zeo, cwd, run);
                    counts.passed++;
                    console.log(`PASS ${name}`);
                } catch (error) {
                    counts.failed++;
                    console.error(`FAIL ${name}: ${error.message}`);
                }
                const seconds = (performance.now() - started) / 1000;
                if (seconds >= 1) slowTests.push({ name, seconds });
            }
        } finally {
            rmSync(workspace, { recursive: true, force: true });
        }
        console.log(`${counts.passed} passed; ${counts.failed} failed`);
        return { exitCode: Number(counts.failed > 0), counts, slowTests: slowTests.sort((a, b) => b.seconds - a.seconds) };
    };
}

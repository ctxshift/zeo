import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

export const packageDir = import.meta.dirname;
export const target = resolve(packageDir, "../../target");
const failures = new Set([
    "integer overflow", "division by zero", "invalid shift count", "numeric conversion failed",
    "array index out of bounds", "slice index out of bounds", "subslice out of bounds",
]);
const checked = ["--profile", "iteration", "--runtime-checks", "on"];

export function run([command, ...args]: string[], cwd: string, log: string, env?: NodeJS.ProcessEnv, timeout = 120_000) {
    const result = spawnSync(command, args, { cwd, env, encoding: "utf8", timeout, maxBuffer: 16 * 1024 * 1024 });
    writeFileSync(log, `${JSON.stringify([command, ...args])}\nexit ${result.status}\nstdout:\n${result.stdout ?? ""}\nstderr:\n${result.stderr ?? ""}`);
    if (result.error) throw Error(`${result.error.message}. See ${log}`);
    return result;
}

export function requireExit(result: ReturnType<typeof run>, expected: number, log: string) {
    if (result.status !== expected) throw Error(`Expected exit ${expected}, got ${result.status}. See ${log}`);
}

export function checkLeanVersion(evidence: string) {
    const log = join(evidence, "lean-version.log");
    const version = run(["lean", "--version"], packageDir, log);
    requireExit(version, 0, log);
    const pin = readFileSync(join(packageDir, "lean-toolchain"), "utf8").trim().split(":v")[1];
    const commit = readFileSync(join(packageDir, "lean-commit"), "utf8").trim();
    if (!version.stdout.startsWith(`Lean (version ${pin},`) || !version.stdout.includes(`, commit ${commit}, `)) {
        throw Error(`Expected Lean ${pin} (${commit}). See ${log}`);
    }
}

export function runChecked(zeo: string, scratch: string, fixture: string, name: string, runtimeRoot?: string, body?: string) {
    const source = join(scratch, name + ".zeo");
    writeFileSync(source, body === undefined ? fixture : `${fixture}\nfn main() -> i32 {\n${body}\n}\n`);
    const c = join(scratch, name + ".c");
    const emitLog = join(scratch, name + "-emit.log");
    // The self-hosted emit-c command discovers the checkout runtime through its working directory.
    requireExit(run([zeo, "emit-c", source, "-o", c, ...checked], runtimeRoot ?? scratch, emitLog), 0, emitLog);
    const executable = join(scratch, name + (process.platform === "win32" ? ".exe" : ".bin"));
    const buildLog = join(scratch, name + "-build.log");
    const runtime = runtimeRoot === undefined ? [] : ["--runtime-root", runtimeRoot];
    requireExit(run([zeo, "build", source, "-o", executable, "--no-cache", ...checked, ...runtime], scratch, buildLog), 0, buildLog);
    const log = join(scratch, name + "-run.log");
    return { result: run([executable], scratch, log), log };
}

function main() {
    const { values } = parseArgs({ options: {
        zeo: { type: "string" },
        exported: { type: "string" },
        "runtime-root": { type: "string" },
        help: { type: "boolean", short: "h" },
    } });
    for (const option of ["zeo", "exported", "runtime-root"] as const) {
        if (values[option] === "") throw Error(`Expected a nonempty value for --${option}`);
    }
    if (values.help) {
        console.log("Usage: node verification/lean/check.ts --zeo ZEO [--exported PATH] [--runtime-root PATH]");
        return;
    }
    if (!values.zeo) throw Error("Expected --zeo ZEO");
    const zeo = realpathSync(values.zeo);
    const runtimeRoot = values["runtime-root"] === undefined ? undefined : realpathSync(values["runtime-root"]);
    mkdirSync(target, { recursive: true });
    const scratch = mkdtempSync(join(target, "lean-witnesses-"));
    console.log(`Evidence directory ${scratch}`);
    checkLeanVersion(scratch);

    function lake(label: string, ...args: string[]) {
        const log = join(scratch, label + ".log");
        const result = run(["lake", ...args], packageDir, log);
        requireExit(result, 0, log);
        return { result, log };
    }

    lake("lake-build", "build");
    lake("laws", "env", "lean", "tests/Laws.lean");
    let witnesses = join(packageDir, "tests/Witnesses.lean");
    if (values.exported !== undefined) {
        const exported = realpathSync(values.exported);
        witnesses = join(exported, "Witnesses.lean");
        lake("lean-control", "env", "lean", join(exported, "Control.lean"));
        const control = runChecked(zeo, scratch, readFileSync(join(packageDir, "tests/export-control.zeo"), "utf8"), "control", runtimeRoot);
        requireExit(control.result, 0, control.log);
        lake("lean-stress", "env", "lean", join(exported, "Stress.lean"));
        const stress = runChecked(zeo, scratch, readFileSync(join(exported, "Stress.zeo"), "utf8"), "stress", runtimeRoot);
        requireExit(stress.result, 0, stress.log);
    }
    const linterOptions = values.exported === undefined ? [] : ["-Dlinter.unusedVariables=false"];
    const lean = lake("lean-witnesses", "env", "lean", ...linterOptions, "--run", witnesses);
    const cases = new Map<string, string>();
    for (const line of lean.result.stdout.replace(/\r?\n$/, "").split(/\r?\n/)) {
        const [name, output, ...extra] = line.split("\t");
        if (!output || extra.length || cases.has(name) || !(/^-?[0-9]+$/.test(output) || failures.has(output))) {
            throw Error(`Malformed or duplicated Lean witness ${JSON.stringify(line)}. See ${lean.log}`);
        }
        cases.set(name, output);
    }

    const fixture = readFileSync(join(packageDir, "tests/witnesses.zeo"), "utf8");
    const nativeNames = Array.from(fixture.matchAll(/^fn ([a-z0-9_]+)\(\) -> i128 \{/gm), match => match[1]);
    if (nativeNames.length !== cases.size || new Set(nativeNames).size !== cases.size ||
        nativeNames.some(name => !cases.has(name))) {
        throw Error("Native and Lean witness names differ");
    }

    const successes = [...cases].filter(([, value]) => !failures.has(value));
    if (successes.length < 1 || successes.length > 100) {
        throw Error("Success witnesses must fit in exit statuses 1 through 100");
    }
    const checks = successes.map(([name, value], index) =>
        `    if ${name}() != ${value} { return ${index + 1}; }`).join("\n");
    const { result, log } = runChecked(zeo, scratch, fixture, "successes", runtimeRoot, checks + "\n    return 0;");
    if (result.status !== null && result.status >= 1 && result.status <= successes.length) {
        const [name, expected] = successes[result.status - 1];
        throw Error(`${name}: native value disagrees with Lean value ${expected}. See ${log}`);
    }
    requireExit(result, 0, log);

    for (const [name, reason] of cases) {
        if (!failures.has(reason)) continue;
        const panic = runChecked(zeo, scratch, fixture, name, runtimeRoot, `    _ = ${name}();\n    return 0;`);
        requireExit(panic.result, 101, panic.log);
        if (panic.result.stderr.split(/\r?\n/, 1)[0] !== `Zeo panic: ${reason}`) {
            throw Error(`${name}: expected native failure ${JSON.stringify(reason)}. See ${panic.log}`);
        }
    }
    console.log(`${cases.size} witnesses agree (${successes.length} values, ${cases.size - successes.length} failures)`);
}

if (import.meta.main) {
    try {
        main();
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    }
}

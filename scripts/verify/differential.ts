import { spawnSync } from "node:child_process";
import { closeSync, mkdirSync, mkdtempSync, openSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { configureNativeTools, root } from "../cli/runtime.ts";
import { cli, digest, newDirectory, record, require, text, UsageError } from "./common.ts";
import { cargoExecutables, compare, exclude, listTests, parseRun, suites, type Suite } from "./differential-results.ts";

const options = {
    candidate: { required: true, help: "Candidate compiler executable." },
    "candidate-lsp": { help: "Candidate language server executable (required for lsp and cli_help)." },
    rust: { help: "Reference compiler executable (defaults to the Cargo-built zeo)." },
    "rust-lsp": { help: "Reference language server executable (defaults to the Cargo-built zeo-lsp)." },
    suite: { choices: ["all", ...suites], default: "all", help: "Cargo integration test target." },
    filter: { help: "Libtest name substring for a focused run." },
    zig: { help: "Zig command or path. Defaults to ZEO_TEST_ZIG." },
    wac: { help: "Patched WAC command or path. Defaults to ZEO_WAC." },
    lean: { flag: true, help: "Include the optional live Lean tests." },
    "test-threads": { help: "Override the test thread count for each harness." },
    out: { help: "New evidence directory. Defaults to a unique directory under target/." },
} as const;

type ProcessLog = {
    argv: string[];
    exit: number | null;
    signal: NodeJS.Signals | null;
    error?: string;
    stdout: string;
    stderr: string;
};

function runLogged(
    out: string, logs: Record<string, ProcessLog>, label: string, argv: string[], timeout: number,
    env?: NodeJS.ProcessEnv,
) {
    const stdout = label + ".stdout.log";
    const stderr = label + ".stderr.log";
    const output = openSync(join(out, stdout), "wx");
    const errors = openSync(join(out, stderr), "wx");
    try {
        const result = spawnSync(argv[0], argv.slice(1), {
            cwd: root, env, timeout, windowsHide: true, killSignal: "SIGKILL",
            stdio: ["ignore", output, errors],
        });
        const log = logs[label] = {
            argv, exit: result.status, signal: result.signal, error: result.error?.message, stdout, stderr,
        };
        require(!log.error && !log.signal && log.exit !== null, label + " interrupted: " + (log.error ?? log.signal));
        return log;
    } finally {
        closeSync(output);
        closeSync(errors);
    }
}

function executable(path: string) {
    const absolute = resolve(path);
    require(statSync(absolute, { throwIfNoEntry: false })?.isFile(), "Missing executable: " + absolute);
    return absolute;
}

function tool(input: string | undefined) {
    return input && (/[\\/]/.test(input) ? resolve(input) : input);
}

function ignoredReason(suite: Suite, name: string) {
    if (suite === "verify_cli") return "optional Lean";
    if (suite === "interop" && name.startsWith("native_cross::zig_")) return "Zig";
    throw Error("Unrecognized ignored test in " + suite + ": " + name);
}

function increment(counts: Record<string, number>, key: string) {
    counts[key] = (counts[key] ?? 0) + 1;
}

export async function main(args: string[]) {
    return cli("verify differential", "Compare two compilers with the same black-box libtest executables.", args, options, values => {
        const selected = values.suite === "all" ? [...suites] : [values.suite as Suite];
        const full = values.suite === "all" && values.filter === undefined;
        if (values.filter === "") throw new UsageError("--filter must contain a test name substring");
        const needsLsp = selected.includes("lsp") || selected.includes("cli_help");
        if (needsLsp && !values["candidate-lsp"]) {
            throw new UsageError("--candidate-lsp is required when selecting lsp or cli_help");
        }
        const threads = values["test-threads"];
        if (threads !== undefined && (!/^[1-9]\d*$/.test(threads) || !Number.isSafeInteger(Number(threads)))) {
            throw new UsageError("--test-threads must be a positive integer");
        }
        const target = join(root, "target");
        mkdirSync(target, { recursive: true });
        const out = values.out ? newDirectory(values.out) : mkdtempSync(join(target, "diff-"));
        console.log("Differential evidence: " + out);
        const zig = selected.includes("interop") ? tool(values.zig ?? process.env.ZEO_TEST_ZIG) : undefined;
        const wac = selected.includes("wasi_wit_async") ? tool(values.wac ?? process.env.ZEO_WAC) : undefined;
        const report = {
            schema: 1, complete: false, qualified: false, passed: false, full, selected, filter: values.filter ?? null,
            platform: process.platform, arch: process.arch, revision: null as string | null,
            prerequisites: { zig: zig ?? null, wac: wac ?? null, lean: values.lean, missing: [] as string[] },
            identities: {} as Record<string, { path: string; sha256: string; buildInfo: string; buildInfoExit: number | null }>,
            logs: {} as Record<string, ProcessLog>, errors: [] as string[],
            suites: {} as Partial<Record<Suite, {
                executable: string; sha256: string; excluded: string[]; expected: string[];
                cases?: ReturnType<typeof compare>;
            }>>,
            totals: {} as Record<string, number>,
            skips: {} as Record<string, number>,
            symptoms: { candidate: {} as Record<string, number>, reference: {} as Record<string, number> },
        };
        const run = (label: string, argv: string[], timeout = 60_000, env?: NodeJS.ProcessEnv) =>
            runLogged(out, report.logs, label, argv, timeout, env);
        const stdout = (log: ProcessLog) => text(readFileSync(join(out, log.stdout)));
        const error = (context: string, cause: unknown) => {
            const message = context + ": " + (cause instanceof Error ? cause.message : String(cause));
            report.errors.push(message);
            console.error(message);
        };

        try {
            const candidate = executable(values.candidate);
            const candidateLsp = needsLsp ? executable(values["candidate-lsp"]) : undefined;
            const rust = values.rust === undefined ? undefined : executable(values.rust);
            const rustLsp = needsLsp && values["rust-lsp"] !== undefined ? executable(values["rust-lsp"]) : undefined;
            configureNativeTools();
            const git = run("revision", ["git", "rev-parse", "HEAD"]);
            require(git.exit === 0, "Could not identify the test checkout");
            report.revision = stdout(git).trim();
            const status = run("checkout-status", ["git", "status", "--short"]);
            require(status.exit === 0, "Could not record the test checkout status");

            for (const [name, program] of [["Zig", zig], ["WAC", wac]] as const) {
                if (program) {
                    try {
                        const version = run(name.toLowerCase(), [program, ...(name === "Zig" ? ["version"] : ["--version"])]);
                        require(version.exit === 0, name + " version probe failed");
                    } catch (cause) {
                        report.prerequisites.missing.push(name);
                        error(name, cause);
                    }
                } else if (full) {
                    report.prerequisites.missing.push(name);
                }
            }

            const build = run("cargo", ["cargo", "test", "--locked", "-p", "zeo", "--no-run", "--message-format=json",
                ...selected.flatMap(name => ["--test", name])], 30 * 60_000);
            require(build.exit === 0, "Cargo could not build the harnesses; see cargo logs");
            const { tests, binaries } = cargoExecutables(stdout(build));
            const artifact = (paths: Map<string, string>, name: string) => {
                const path = paths.get(name);
                require(path, "Cargo did not report an executable for " + name);
                return executable(path);
            };
            const reference = rust ?? artifact(binaries, "zeo");
            const referenceLsp = candidateLsp ? rustLsp ?? artifact(binaries, "zeo-lsp") : undefined;
            const programs = { candidate: [candidate, candidateLsp], reference: [reference, referenceLsp] } as const;
            for (const [role, [compiler, lsp]] of Object.entries(programs)) {
                for (const [name, path] of [[role, compiler], [role + "-lsp", lsp]] as const) {
                    if (!path) continue;
                    const probe = run(name + "-build-info", [path, "--build-info"]);
                    report.identities[name] = { path, sha256: digest(path), buildInfo: stdout(probe).trim(), buildInfoExit: probe.exit };
                }
            }

            const filter = values.filter === undefined ? [] : ["--", values.filter];
            for (const suite of selected) {
                try {
                    const harness = artifact(tests, suite);
                    const inventory = (label: string, flags: string[]) => {
                        const log = run(suite + "-" + label, [harness, "--list", ...flags, ...filter]);
                        require(log.exit === 0, "Could not list " + suite + " tests");
                        return listTests(stdout(log));
                    };
                    const listed = inventory("list", []);
                    const ignored = inventory("ignored", ["--ignored"]);
                    const excluded = listed.filter(name => exclude(suite, name));
                    const expected = listed.filter(name => !exclude(suite, name));
                    const skipped = new Map<string, string>();
                    for (const name of ignored.filter(name => !exclude(suite, name))) {
                        require(expected.includes(name), "Ignored test is missing from inventory: " + name);
                        const reason = ignoredReason(suite, name);
                        if (reason === "Zig" ? !zig : !values.lean) skipped.set(name, reason);
                    }
                    const entry = report.suites[suite] = { executable: harness, sha256: digest(harness), excluded, expected };
                    require(expected.length > 0, "No black-box tests matched");
                    const flags = ["--format", "pretty", "--color", "never", "--show-output", "--test-threads",
                        threads ?? (suite === "integration" ? "6" : suite === "lsp" ? "2" : "3")];
                    // All ignored tests in a suite share one opt-in prerequisite.
                    if (ignored.length && !skipped.size) flags.push("--include-ignored");
                    for (const name of excluded) flags.push("--skip", name);

                    const results = new Map<string, ReturnType<typeof parseRun>>();
                    for (const [role, [compiler, lsp]] of Object.entries(programs)) {
                        try {
                            console.log(suite + " " + role + " (" + expected.length + " cases)");
                            const temp = join(out, role);
                            mkdirSync(temp, { recursive: true });
                            const env = {
                                ...process.env, TMP: temp, TEMP: temp, TMPDIR: temp,
                                ZEO_TEST_COMPILER: compiler, ZEO_TEST_LSP: lsp,
                                ZEO_TEST_IMPLEMENTATION: role === "candidate" ? "self-hosted" : "rust",
                                ZEO_REQUIRE_WASM_TESTS: "1", ZEO_REQUIRE_LIBCLANG: "1",
                                ZEO_TEST_REPORT_SKIPS: "1", ZEO_WAC: wac, ZEO_TEST_ZIG: zig,
                                RUST_TEST_NOCAPTURE: "0",
                            };
                            const log = run(suite + "-" + role, [harness, ...flags, ...filter], 60 * 60_000, env);
                            results.set(role, parseRun(stdout(log), log.exit, expected, skipped));
                        } catch (cause) {
                            error(suite + " " + role, cause);
                        }
                    }

                    if (results.size !== 2) continue;
                    const { candidate, reference } = Object.fromEntries(results);
                    const cases = compare(suite, expected, candidate, reference);
                    Object.assign(entry, { cases });
                    require(cases.some(row => row.comparison !== "skipped"), "No paired black-box tests ran");
                } catch (cause) {
                    error(suite, cause);
                }
            }

            for (const suite of Object.values(report.suites)) {
                for (const row of suite.cases ?? []) {
                    increment(report.totals, row.comparison);
                    for (const role of ["candidate", "reference"] as const) {
                        const result = row[role];
                        if (result.failure) increment(report.symptoms[role], result.failure.symptom);
                    }
                    for (const reason of new Set([row.candidate.skip, row.reference.skip])) {
                        if (!reason) continue;
                        increment(report.skips, reason);
                        if (reason !== "optional Lean" && !report.prerequisites.missing.includes(reason)) {
                            report.prerequisites.missing.push(reason);
                        }
                    }
                }
            }
            require(Object.keys(report.totals).length, "No paired results were recorded");
            report.complete = !report.errors.length && !report.prerequisites.missing.length;
            report.passed = report.complete && !["candidate failure", "shared failure", "reference failure"]
                .some(status => report.totals[status]);
            report.qualified = full && report.passed;
        } catch (cause) {
            error("Differential run", cause);
        } finally {
            record(join(out, "report.json"), report);
        }

        console.log("Differential outcomes: " + JSON.stringify(report.totals));
        require(report.passed, "Differential verification failed; see " + join(out, "report.json"));
    });
}

import { spawn } from "node:child_process";
import { constants } from "node:os";
import { createInterface } from "node:readline";
import { root } from "./runtime.ts";
import { fingerprint, type Counts, type Sample, type SlowTest } from "./test-history.ts";

type Output = "cargo" | "node" | "zeo";
export type Result = { exitCode: number; counts?: Counts; slowTests?: SlowTest[] };
export type PhaseStatus = Pick<Sample, "status" | "exitCode">;

export function safeLabel(value: string) {
    return /[\\/]|[\x00-\x1f]/.test(value) || value.length > 180 ? `#${fingerprint(value)}` : value;
}

export function outputSummary(format?: Output) {
    let counts: Counts | undefined;
    let tapName = "";
    let emptyTapFile = false;
    let emptyTapFiles = 0;
    let tapTodos = 0;
    const slowTests: SlowTest[] = [];
    const totals = () => counts ??= { passed: 0, failed: 0, skipped: 0 };
    const timing = (name: string, seconds: number, atLeast = false) => {
        if (seconds < 1 || !Number.isFinite(seconds)) return;
        slowTests.push({ name: safeLabel(name), seconds, ...(atLeast ? { atLeast } : {}) });
        slowTests.sort((a, b) => b.seconds - a.seconds);
        if (slowTests.length > 5) slowTests.pop();
    };
    return {
        line(raw: string) {
            const line = raw.replace(/\x1b\[[\d;]*m/g, "");
            if (format === "cargo") {
                const summary = /^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;/.exec(line);
                if (summary) {
                    const count = totals();
                    count.passed += Number(summary[1]);
                    count.failed += Number(summary[2]);
                    count.skipped += Number(summary[3]);
                }
                const elapsed = /^test (.+) \.\.\. (?:ok|FAILED)\s+<([\d.]+)s>$/.exec(line);
                const running = /^test (.+) has been running for over (\d+) seconds/.exec(line);
                if (elapsed) timing(elapsed[1], Number(elapsed[2]));
                if (running) timing(running[1], Number(running[2]), true);
            } else if (format === "node") {
                const summary = /^(?:#|ℹ) (pass|fail|skipped) (\d+)$/.exec(line);
                if (summary) {
                    const key = { pass: "passed", fail: "failed", skipped: "skipped" } as const;
                    totals()[key[summary[1] as keyof typeof key]] = Number(summary[2]);
                }
                const test = /^(?:not )?ok \d+ - (.+)$/.exec(line);
                const elapsed = /^  duration_ms: ([\d.]+)$/.exec(line);
                const todo = /^(?:#|ℹ) todo (\d+)$/.exec(line);
                const specResult = /^[✔✖] (.+) \(([\d.]+)ms\)$/.exec(line);
                if (todo) tapTodos = Number(todo[1]);
                if (specResult) timing(specResult[1], Number(specResult[2]) / 1000);
                // Node reports a file itself as a passing test when its plan is
                // empty, including when none of its cases match a name filter.
                if (line.trim() === "1..0") emptyTapFile = true;
                if (test) {
                    if (emptyTapFile && /^ok /.test(line) && /[\\/].+\.(?:[cm]?js|ts)$/.test(test[1])) emptyTapFiles++;
                    emptyTapFile = false;
                    tapName = test[1];
                }
                if (elapsed && tapName) timing(tapName, Number(elapsed[1]) / 1000);
            } else if (format === "zeo") {
                const summary = /^(\d+) passed; (\d+) failed$/.exec(line);
                if (summary) counts = { passed: Number(summary[1]), failed: Number(summary[2]), skipped: 0 };
            }
        },
        result: () => ({
            counts: counts && format === "node" ?
                { ...counts, passed: Math.max(0, counts.passed - emptyTapFiles), skipped: counts.skipped + tapTodos } : counts,
            slowTests,
        }),
    };
}

export async function execute(command: string, args: string[], {
    cwd = root, env = process.env, format,
}: { cwd?: string; env?: NodeJS.ProcessEnv; format?: Output } = {}): Promise<Result> {
    const child = spawn(command, args, { cwd, env, stdio: ["inherit", "pipe", "pipe"] });
    const summary = outputSummary(format);
    for (const [stream, target] of [[child.stdout, process.stdout], [child.stderr, process.stderr]] as const) {
        stream.pipe(target, { end: false });
        if (format) createInterface({ input: stream, crlfDelay: Infinity }).on("line", summary.line);
    }
    return await new Promise(resolve => {
        let launchFailure: number | undefined;
        child.on("error", (error: NodeJS.ErrnoException) => {
            console.error(error.message);
            launchFailure = error.code === "ENOENT" ? 127 : 1;
        });
        child.on("close", (code, signal) => {
            const signalled = signal ? 128 + constants.signals[signal] : 1;
            resolve({ exitCode: launchFailure ?? code ?? signalled, ...summary.result() });
        });
    });
}

export function classifyResult(result: Result, inspection = false): PhaseStatus {
    if (result.exitCode) return { status: "failed", exitCode: result.exitCode };
    if (inspection) return { status: "inspection", exitCode: 0 };
    if (result.counts && result.counts.passed + result.counts.failed === 0) return { status: "empty", exitCode: 1 };
    return { status: "passed", exitCode: 0 };
}

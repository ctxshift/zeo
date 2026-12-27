import { createHash, randomUUID } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { initialBudget } from "./test-catalog.ts";
import { root } from "./runtime.ts";

export const historyDirectory = join(root, "artifacts/test-history");
const minimumSamples = 5;
const defaultSlowdownPercent = 30;

export type Counts = { passed: number; failed: number; skipped: number };
export type SlowTest = { name: string; seconds: number; atLeast?: boolean };
export type Group = {
    suite: string;
    selection: string[];
    nodeOptions?: string;
    platform: string;
    arch: string;
    profile: string;
    cache: string;
    toolchain: string;
    concurrency: { cpu: string; build: string; tests: string; task: string };
};
export type Sample = {
    kind: "sample";
    id: string;
    completedAt: string;
    group: Group;
    setupSeconds: number;
    executionSeconds: number | null;
    status: "passed" | "failed" | "empty" | "inspection";
    exitCode: number;
    counts: Counts | null;
    slowTests: SlowTest[];
    slowdownPercent?: number;
};
type Acceptance = { kind: "acceptance"; id: string; completedAt: string; through: string };
type Entry = Sample | Acceptance;

export function fingerprint(value: string) {
    return createHash("sha256").update(value).digest("hex").slice(0, 16);
}

export function groupKey(group: Group) {
    return JSON.stringify(group);
}

export function slowdownPercent(env = process.env) {
    const value = env.ZEO_TEST_SLOWDOWN_PERCENT ?? String(defaultSlowdownPercent);
    if (!/^\d+(?:\.\d+)?$/.test(value) || !Number.isFinite(Number(value)) || Number(value) <= 0) {
        throw Error("ZEO_TEST_SLOWDOWN_PERCENT must be a positive number");
    }
    return Number(value);
}

function save(entry: Entry, directory: string) {
    mkdirSync(directory, { recursive: true });
    const temp = join(directory, `${entry.id}.tmp`);
    writeFileSync(temp, JSON.stringify({ schema: 2, ...entry }) + "\n", { flag: "wx" });
    renameSync(temp, join(directory, `${entry.id}.json`));
}

export function recordSample(sample: Omit<Sample, "kind" | "id" | "completedAt">, directory = historyDirectory) {
    const entry: Sample = { kind: "sample", id: randomUUID(), completedAt: new Date().toISOString(), ...sample };
    save(entry, directory);
    return entry;
}

function readEntries(directory: string): Entry[] {
    let names: string[];
    try {
        names = readdirSync(directory);
    } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return [];
        throw error;
    }
    const entries = names.filter(name => /^[0-9a-f-]{36}\.json$/.test(name)).map(name => {
        const entry = JSON.parse(readFileSync(join(directory, name), "utf8"));
        if (![1, 2].includes(entry.schema) || !["sample", "acceptance"].includes(entry.kind) ||
            name !== `${entry.id}.json` || typeof entry.completedAt !== "string") {
            throw Error(`Invalid timing history record ${name}`);
        }
        if (entry.schema === 1 && entry.kind === "sample" && entry.group.suite === "test") entry.group.suite = "test:rust";
        return entry as Entry;
    });
    return entries.sort((a, b) => a.completedAt.localeCompare(b.completedAt) || a.id.localeCompare(b.id));
}

function execution(sample: Sample) {
    return sample.executionSeconds ?? 0;
}

function total(sample: Sample) {
    return sample.setupSeconds + execution(sample);
}

function stats(values: number[]) {
    if (!values.length) return null;
    values.sort((a, b) => a - b);
    const middle = Math.floor(values.length / 2);
    return {
        median: values.length % 2 ? values[middle] : (values[middle - 1] + values[middle]) / 2,
        p95: values[Math.ceil(values.length * 0.95) - 1],
    };
}

function summarize(samples: Sample[], acceptedThrough: string | undefined, percent: number) {
    const group = samples[0].group;
    const successes = samples.filter(sample => sample.status === "passed");
    const acceptedIndex = successes.findIndex(sample => sample.id === acceptedThrough);
    const baselineEnd = acceptedIndex === -1 ? minimumSamples : acceptedIndex + 1;
    const baseline = successes.length >= minimumSamples ? successes.slice(baselineEnd - minimumSamples, baselineEnd) : [];
    const baselineTotal = stats(baseline.map(total));
    const baselineExecution = stats(baseline.map(execution));
    // Keep the accepted window fixed so repeated slow runs cannot inflate the baseline.
    const limitPercent = (sample: Sample) => Math.min(percent, sample.slowdownPercent ?? percent);
    const slowdown = baselineExecution && baselineTotal ? successes.slice(baselineEnd).filter(sample => {
        const limit = 1 + limitPercent(sample) / 100;
        return execution(sample) > baselineExecution.p95 * limit || total(sample) > baselineTotal.p95 * limit;
    }) : [];
    const latestSlowdown = slowdown.at(-1) ?? null;
    const initialTimeoutSeconds = initialBudget(group.suite, group.selection);
    const recommendedTimeoutSeconds = baselineTotal ?
        Math.ceil(Math.max(baselineTotal.p95 * 1.5, baselineTotal.p95 + 5)) : initialTimeoutSeconds;
    return {
        group, samples: samples.length, successful: successes.length,
        failed: samples.filter(sample => sample.status === "failed").length,
        empty: samples.filter(sample => sample.status === "empty").length,
        inspections: samples.filter(sample => sample.status === "inspection").length,
        setupSeconds: stats(successes.map(sample => sample.setupSeconds)),
        executionSeconds: stats(successes.map(execution)), totalSeconds: stats(successes.map(total)),
        baseline: baselineExecution ? {
            through: baseline.at(-1)!.id, accepted: acceptedIndex !== -1,
            executionSeconds: baselineExecution, totalSeconds: baselineTotal,
        } : null,
        slowdownPercent: percent, slowdownCount: slowdown.length, latestSlowdown,
        latestSlowdownPercent: latestSlowdown ? limitPercent(latestSlowdown) : null,
        initialTimeoutSeconds, recommendedTimeoutSeconds, latest: samples.at(-1)!,
        latestSuccessfulId: successes.at(-1)?.id ?? null,
    };
}

export function summarizeHistory(entries: Entry[], percent: number, suite?: string) {
    const groups = new Map<string, Sample[]>();
    const byId = new Map<string, Sample>();
    for (const entry of entries) {
        if (entry.kind !== "sample" || (suite && entry.group.suite !== suite)) continue;
        const key = groupKey(entry.group);
        if (!groups.has(key)) groups.set(key, []);
        groups.get(key)!.push(entry);
        byId.set(entry.id, entry);
    }
    const accepted = new Map<string, string>();
    for (const entry of entries) {
        if (entry.kind !== "acceptance") continue;
        const sample = byId.get(entry.through);
        if (sample) accepted.set(groupKey(sample.group), sample.id);
    }
    return Array.from(groups, ([key, samples]) => summarize(samples, accepted.get(key), percent));
}

export function reportHistory(percent: number, suite?: string, directory = historyDirectory) {
    return summarizeHistory(readEntries(directory), percent, suite);
}

export function acceptBaseline(id: string, directory = historyDirectory) {
    const entries = readEntries(directory);
    const index = entries.findIndex(entry => entry.kind === "sample" && entry.id === id);
    const sample = entries[index];
    if (sample?.kind !== "sample" || sample.status !== "passed") {
        throw Error("A baseline must end at a successful sample ID from test:history");
    }
    const key = groupKey(sample.group);
    const comparable = entries.slice(0, index + 1).filter(entry =>
        entry.kind === "sample" && entry.status === "passed" && groupKey(entry.group) === key);
    if (comparable.length < minimumSamples) throw Error(`Need ${minimumSamples} successful samples to accept a baseline`);
    save({ kind: "acceptance", id: randomUUID(), completedAt: new Date().toISOString(), through: id }, directory);
}

export function printHistory(suite: string | undefined, json: boolean) {
    const reports = reportHistory(slowdownPercent(), suite);
    if (json) return console.log(JSON.stringify(reports, null, 2));
    if (!reports.length) {
        console.log(suite ? `No history for ${suite}. See test:catalog for its initial budget.` : "No test timing history.");
        return;
    }
    for (const report of reports) {
        const { group, latest } = report;
        const seconds = (value: number) => value.toFixed(2) + "s";
        const format = (value: ReturnType<typeof stats>) => value ?
            `median ${seconds(value.median)}, p95 ${seconds(value.p95)}` : "no successful samples";
        console.log([
            `${group.suite} (${group.platform}/${group.arch}, ${group.profile}, cache ${group.cache})`,
            `  Selection: ${JSON.stringify(group.selection)}${group.nodeOptions ? ` (NODE_OPTIONS ${group.nodeOptions})` : ""}`,
            `  Toolchain: ${group.toolchain}. Concurrency: ${JSON.stringify(group.concurrency)}`,
            `  Samples: ${report.successful} successful, ${report.failed} failed, ${report.empty} empty, ${report.inspections} inspections`,
            `  Setup: ${format(report.setupSeconds)}. Execution: ${format(report.executionSeconds)}`,
            `  Total: ${format(report.totalSeconds)}. Recommended timeout: ${report.recommendedTimeoutSeconds}s` +
                (report.baseline ? "" : " (initial budget)"),
            `  Latest: ${latest.id} (${latest.status}, exit ${latest.exitCode})` +
                (latest.counts ? ` — ${latest.counts.passed} passed, ${latest.counts.failed} failed, ${latest.counts.skipped} skipped` : ""),
            ...(report.latestSuccessfulId && latest.status !== "passed" ? [`  Latest successful sample: ${report.latestSuccessfulId}`] : []),
            ...(latest.slowTests.length ? [`  Slow tests: ${latest.slowTests.map(test =>
                `${test.name} (${test.atLeast ? "≥" : ""}${seconds(test.seconds)})`).join(", ")}`] : []),
            ...(report.latestSlowdown ? [`  Slowdown: ${report.slowdownCount} runs exceeded baseline execution or total p95 plus their slowdown threshold.`,
                `  Latest slow sample: ${report.latestSlowdown.id} (${seconds(execution(report.latestSlowdown))} execution, ${seconds(total(report.latestSlowdown))} total, ${report.latestSlowdownPercent}% threshold)`] : []),
        ].join("\n"));
    }
}

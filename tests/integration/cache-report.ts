import assert from "node:assert/strict";
import { extname } from "node:path";
import { lines, listPaths, type Output } from "./support.ts";

export type TimingReport = {
    kind: "zeo.timings.v1";
    success: boolean;
    counts: Record<string, number | undefined>;
    phases_seconds: Record<string, number>;
};

export function timing({ stderr }: Output): TimingReport {
    return parseTiming(stderr);
}

export function parseTiming(stderr: string): TimingReport {
    const row = lines(stderr).find(line => line.startsWith("{") && line.includes('"kind":"zeo.timings.v1"'));
    assert.ok(row, `missing timing report\n${stderr}`);
    const report = JSON.parse(row);
    assert.equal(report.kind, "zeo.timings.v1", row);
    assert.equal(typeof report.success, "boolean", row);
    assert.ok(report.counts && typeof report.counts === "object", row);
    return report;
}

export function count(report: TimingReport, name: string): number {
    const value = report.counts[name] ?? 0;
    assert.ok(Number.isSafeInteger(value) && value >= 0, `missing or invalid counter ${name}\n${JSON.stringify(report)}`);
    return value;
}

export function cacheEntries(directory: string, extension?: string): string[] {
    const entries = listPaths(directory).filter((path) => extension === undefined || extname(path) === extension);
    assert.ok(entries.length, `expected ${extension ?? "cache"} entries in ${directory}`);
    return entries;
}

import { randomUUID } from "node:crypto";
import fs from "node:fs";
import { basename, dirname, extname, join, relative, resolve } from "node:path";
import { parseArgs } from "node:util";
import { evidenceRoot } from "../../benchmarks/src/shared/paths.ts";
import {
    compareText, digest, entries, isObject, list, numberValue, object, parseReport, portable,
    reportJson, sha256, string,
} from "./report_data.ts";
import type { Json, JsonObject } from "./report_data.ts";

export const defaultHistory = join(evidenceRoot, "history.jsonl");

type PrimeRelationship = "same" | "distinct" | "unknown" | "unverified";
type Metric = "compiler_seconds" | "diagnostic_seconds" | "edit_to_launch_seconds" | "runtime_seconds";
type Sample = { seconds: number | null; failure: string | null; pointer: string };
type Observation = {
    comparison_key: string;
    workload: string;
    profile: string;
    scenario: string;
    metric: Metric;
    samples: Sample[];
    prime_compiler_relationship?: PrimeRelationship;
};

export function environmentKey(environment: JsonObject): JsonObject {
    let host = isObject(environment.host) ? environment.host : {};
    if ("stdout" in host) {
        try {
            host = parseReport(string(host.stdout, "host.stdout"));
        } catch {
            host = {};
        }
    }
    const output = (value?: Json) => isObject(value) && "stdout" in value ? value.stdout : value ?? null;
    const ram = typeof host.ram === "string"
        ? host.ram.split(/\r\n|[\n\r\v\f\x1c-\x1e\x85\u2028\u2029]/).find(line => line.startsWith("MemTotal:"))
        : host.ram;
    const version = object(environment.native_version ?? {}, "native_version");
    return {
        platform: environment.platform ?? null, machine: environment.machine ?? null,
        logical_cpus: environment.logical_cpus ?? null, cpu: output(host.cpu), ram: ram ?? null,
        power: (host.power === undefined ? "unknown" : host.power === null ? "None" : String(host.power)).trim(),
        disks: output(host.disks), cc: environment.cc ?? null,
        native_version: [string(version.stdout ?? "", "native_version.stdout").trim(),
                         string(version.stderr ?? "", "native_version.stderr").trim()],
        native_environment: environment.environment ?? null,
    };
}

function primeCompilerRelationship(report: JsonObject): PrimeRelationship {
    const prime = report.prime_compiler;
    const measured = object(report.environment ?? {}, "environment").compiler_sha256;
    if (prime == null) return "same";
    if (!isObject(prime) || !prime.sha256 || !measured) return "unknown";
    return prime.sha256 === measured ? "same" : "distinct";
}

export function relationshipKey(base: string, relationship: PrimeRelationship): string {
    return relationship === "same" ? base : digest({ comparison_key: base, prime_compiler_relationship: relationship });
}

function timing(value: unknown, failure: unknown, pointer: string, unavailable: string | null = "timing unavailable"): Sample {
    const seconds = numberValue(value) ?? null;
    if (seconds !== null && (typeof seconds !== "number" || !Number.isFinite(seconds) || seconds < 0)) {
        throw new Error(`invalid timing at ${pointer}`);
    }
    return {
        seconds: typeof seconds === "number" ? seconds : null,
        failure: failure ? string(failure, `${pointer}/failure`) : seconds === null ? unavailable : null,
        pointer,
    };
}

type TimingGroup = { identity: JsonObject; profile: string; scenario: string; metric: Metric; samples: Sample[] };

function warmGroups(records: Json[], prefix: string, identity: JsonObject): Iterable<TimingGroup> {
    const groups = new Map<string, TimingGroup>();
    records.forEach((value, index) => {
        const pointer = `${prefix}/${index}`;
        const sample = object(value, pointer);
        const profile = string(sample.profile, `${pointer}/profile`);
        const scenario = string(sample.scenario, `${pointer}/scenario`);
        const metric = "expected_error" in sample ? "diagnostic_seconds" : "edit_to_launch_seconds";
        const key = JSON.stringify([profile, scenario, metric]);
        const group = groups.get(key) ?? { identity, profile, scenario, metric, samples: [] };
        group.samples.push(timing(sample[metric], sample.failure, pointer));
        groups.set(key, group);
    });
    return groups.values();
}

function runtimeGroups(records: Json[], prefix: string, identity: JsonObject): Iterable<TimingGroup> {
    const groups = new Map<string, TimingGroup>();
    records.forEach((value, index) => {
        const pointer = `${prefix}/${index}`;
        const sample = object(value, pointer);
        const profile = string(sample.profile, `${pointer}/profile`);
        const { variant, rounds } = sample;
        if (typeof variant !== "number" || typeof rounds !== "number") throw new Error(`invalid runtime parameters at ${pointer}`);
        const key = JSON.stringify([profile, variant, rounds]);
        const group = groups.get(key) ?? {
            identity: { ...identity, variant, rounds }, profile, scenario: `runtime variant ${variant}`,
            metric: "runtime_seconds", samples: [],
        } satisfies TimingGroup;
        const observation = object(sample.observation ?? {}, `${pointer}/observation`);
        group.samples.push(timing(observation.runtime_seconds, sample.failure, pointer));
        groups.set(key, group);
    });
    return groups.values();
}

export function observations(report: JsonObject, context: JsonObject | null = null): Observation[] {
    const environment = environmentKey(object(report.environment ?? {}, "environment"));
    const relationship = primeCompilerRelationship(report);
    const rows: Observation[] = [];

    function add(workload: string, { identity, profile, scenario, metric, samples }: TimingGroup) {
        const base = digest({ environment, workload: identity, profile, scenario, metric });
        rows.push({ comparison_key: relationshipKey(base, relationship), workload, profile, scenario, metric, samples,
            ...(relationship === "same" ? {} : { prime_compiler_relationship: relationship }) });
    }

    if ("frozen" in report) {
        const frozen = object(report.frozen, "frozen");
        const selections = object(frozen.workloads, "frozen.workloads");
        for (const [name, value] of entries(report.workloads, "workloads")) {
            const prefix = `/workloads/${name}`;
            const data = object(value, prefix);
            const selected = object(selections[name], `frozen.workloads.${name}`);
            const method = object(frozen.method, "frozen.method");
            const identity = {
                source: object(selected.scale, "scale").sha256, auxiliary: selected.auxiliary_sha256,
                fixture: selected.fixture_sha256, harness: frozen.input_sha256, parameters: selected.parameters,
                runtime_checks: method.runtime_checks, seed: method.seed,
                build_timeout: method.build_timeout_seconds, runtime_timeout: method.runtime_timeout_seconds,
                ...(frozen.input_schema === undefined ? {} : { input_schema: frozen.input_schema }),
            };
            for (const [profile, value] of entries(data.cold, `${prefix}/cold`)) {
                const pointer = `${prefix}/cold/${profile}`;
                const cold = object(value, pointer);
                const build = object(cold.build ?? {}, `${pointer}/build`);
                const failure = cold.failure || (numberValue(build.exit) !== 0 ? "build did not succeed" : null);
                add(name, { identity, profile, scenario: "cold", metric: "compiler_seconds",
                    samples: [timing(build.seconds, failure, pointer, null)] });
            }
            for (const group of warmGroups(list(data.warm, `${prefix}/warm`), `${prefix}/warm`, identity)) add(name, group);
            for (const group of runtimeGroups(list(data.runtime, `${prefix}/runtime`), `${prefix}/runtime`, identity)) add(name, group);
        }
    } else if ("records" in report && "scale" in report) {
        const scale = object(report.scale, "scale");
        const inputs = context && Object.keys(context).length ? context : { unverified_historical_inputs: digest(report) };
        const identity = {
            source: Object.fromEntries(entries(scale.sha256, "scale.sha256").map(([key, value]) => [key.replaceAll("\\", "/"), value])),
            method: report.method ?? null, fixture: report.fixture ?? null,
            compiler_timings: report.compiler_timings === undefined ? "on" : report.compiler_timings,
            variant: report.variant === undefined ? 0 : report.variant, inputs,
        };
        const name = string(inputs.name ?? `build fixture (${scale.files ?? "?"} files)`, "input context name");
        for (const group of warmGroups(list(report.records, "records"), "/records", identity)) add(name, group);
    } else {
        throw new Error("expected an acceptance or run benchmark report");
    }
    return rows;
}

export function incompleteAcceptance(report: JsonObject): boolean {
    if (report.incomplete === true) return true;
    if (!("frozen" in report)) return false;
    const selected = Object.keys(object(object(report.frozen, "frozen").workloads, "frozen.workloads"));
    const measured = new Set(Object.keys(object(report.workloads ?? {}, "workloads")));
    return measured.size !== selected.length || selected.some(name => !measured.has(name));
}

function readIfPresent(path: string): Buffer | undefined {
    try {
        return fs.readFileSync(path);
    } catch (error) {
        if (!(error instanceof Error && "code" in error && error.code === "ENOENT")) throw error;
    }
}

export function loadHistory(history: string): JsonObject[] {
    const data = readIfPresent(history);
    return data?.toString("utf8").split(/\r?\n/).filter(line => line.trim())
        .map(line => object(JSON.parse(line), "history entry")) ?? [];
}

type Archive =
    | { status: "verified"; path: string; relationship: PrimeRelationship }
    | { status: "missing" | "invalid" };

function archivedReport(run: JsonObject, history: string): Archive {
    const directory = dirname(history);
    let path = string(run.report, "report path");
    try {
        let data = readIfPresent(resolve(directory, path));
        if (data === undefined && relative(defaultHistory, history) === "" && /^reports\/[a-f0-9]{64}\.json$/.test(path)) {
            path = `../${path}`;
            data = readIfPresent(resolve(directory, path));
        }
        if (data === undefined) return { status: "missing" };
        if (sha256(data) !== run.report_sha256) return { status: "invalid" };
        return { status: "verified", path, relationship: primeCompilerRelationship(parseReport(data.toString("utf8"))) };
    } catch {
        return { status: "invalid" };
    }
}

export function currentObservations(run: JsonObject, history: string): JsonObject[] {
    return indexedObservations(run, archivedReport(run, history));
}

function indexedObservations(run: JsonObject, archive: Archive): JsonObject[] {
    const rows = list(run.observations, "observations").map(row => object(row, "observation"));
    const relationship = archive.status === "verified" ? archive.relationship : "unverified";
    if (relationship === "same") return rows;
    return rows.map(row => row.prime_compiler_relationship === relationship ? row : {
        ...row, comparison_key: relationshipKey(string(row.comparison_key, "comparison key"), relationship),
        prime_compiler_relationship: relationship,
    });
}

function alive(pid: number): boolean {
    try {
        process.kill(pid, 0);
        return true;
    } catch (error) {
        if (error instanceof Error && "code" in error && error.code === "ESRCH") return false;
        if (error instanceof Error && "code" in error && error.code === "EPERM") return true;
        throw error;
    }
}

export function locked<T>(history: string, write: () => T): T {
    const directory = fs.realpathSync(dirname(history));
    const filename = process.platform === "win32" ? basename(history).toLowerCase() : basename(history);
    const prefix = `.history-lock-${sha256(filename).slice(0, 16)}-`;
    const claim = `${prefix}${process.pid}-${randomUUID()}.tmp`;
    // Publish a unique claim before looking for contenders. A contender that
    // starts after this scan must see our claim before it can write. Only dead
    // PIDs are reaped, so concurrent cleanup cannot remove a new writer's claim.
    fs.closeSync(fs.openSync(join(directory, claim), "wx"));
    try {
        for (const name of fs.readdirSync(directory)) {
            if (!name.startsWith(prefix) || name === claim) continue;
            const pid = Number(/^(\d+)-[\da-f-]+\.tmp$/.exec(name.slice(prefix.length))?.[1]);
            if (!Number.isSafeInteger(pid) || pid <= 0 || pid > 0x7fffffff) continue;
            if (alive(pid)) throw new Error(`benchmark history is locked: ${history}`);
            fs.rmSync(join(directory, name), { force: true });
        }
        return write();
    } finally {
        fs.unlinkSync(join(directory, claim));
    }
}

function publish(path: string, data: Buffer | string) {
    const temporary = join(dirname(path), `.history-${randomUUID()}.tmp`);
    const fd = fs.openSync(temporary, "wx", 0o600);
    try {
        try {
            fs.writeFileSync(fd, data);
            fs.fsyncSync(fd);
        } finally {
            fs.closeSync(fd);
        }
        fs.renameSync(temporary, path);
    } finally {
        fs.rmSync(temporary, { force: true });
    }
}

type RecordOptions = {
    history?: string; label?: string; compilerRevision?: string | null; checkoutRevision?: string | null;
    partial?: boolean; context?: JsonObject | null;
};

export function record(reportPath: string, {
    history = defaultHistory, label, compilerRevision = null, checkoutRevision = null, partial = false, context = null,
}: RecordOptions = {}): boolean {
    let data = fs.readFileSync(reportPath);
    const original = parseReport(data.toString("utf8"));
    const report = object(portable(original), "portable report");
    if (reportJson(original, { sort: true }) !== reportJson(report, { sort: true })) {
        data = Buffer.from(reportJson(report, { indent: 2 }) + "\n");
    }
    const inputs = context === null ? null : object(portable(context), "portable input context");
    const reportHash = sha256(data);
    const rows = observations(report, inputs);
    if (!partial && incompleteAcceptance(report)) {
        throw new Error("incomplete corpus report: use --partial to preserve an interrupted run explicitly");
    }
    const directory = dirname(history);
    fs.mkdirSync(directory, { recursive: true });
    return locked(history, () => {
        const indexed = loadHistory(history).some(row => row.report_sha256 === reportHash);
        const archivePath = `reports/${reportHash}.json`;
        const archive = join(directory, archivePath);
        fs.mkdirSync(dirname(archive), { recursive: true });
        const existing = readIfPresent(archive);
        if (existing) {
            if (!existing.equals(data)) throw new Error("archived report content does not match its hash");
        } else {
            publish(archive, data);
        }
        if (indexed) return false;
        const environment = object(report.environment ?? {}, "environment");
        const frozen = object(report.frozen ?? {}, "frozen");
        const entry = {
            schema: 1, recorded_utc: new Date().toISOString().replace("Z", "+00:00"),
            measured_utc: report.started_utc ?? null, label: label || basename(reportPath, extname(reportPath)),
            report: archivePath, report_sha256: reportHash, partial,
            compiler_sha256: environment.compiler_sha256 === undefined ? frozen.compiler_sha256 ?? null : environment.compiler_sha256,
            compiler_revision: compilerRevision, checkout_revision: checkoutRevision,
            notes: environment.notes ?? null, input_context: inputs, observations: rows,
        };
        const previous = readIfPresent(history) ?? Buffer.alloc(0);
        const appended = Buffer.from(reportJson(portable(entry), { ascii: false }) + "\n");
        publish(history, Buffer.concat([previous, appended]));
        return true;
    });
}

type Series = { key: string; workload: string; profile: string; scenario: string; metric: string;
    runs: { run: JsonObject; archive: Archive; samples: Json[] }[] };

function fixed(value: number, places: number): string {
    // A decimal midpoint is exact only when scaling by 2^places already
    // gives a half-integer. Match Python's round-to-even for those midpoints.
    const magnitude = Math.abs(value);
    const binary = magnitude * 2 ** places;
    const factor = 10 ** places;
    const lower = Math.floor(magnitude * factor);
    if (binary % 1 === 0.5 && lower % 2 === 0) {
        return `${value < 0 ? "-" : ""}${(lower / factor).toFixed(places)}`;
    }
    return value.toFixed(places);
}

export function render(history = defaultHistory, output = join(dirname(history), `${basename(history, extname(history))}.md`)): void {
    const groups = new Map<string, Series>();
    for (const run of loadHistory(history)) {
        const archive = archivedReport(run, history);
        for (const row of indexedObservations(run, archive)) {
            const key = string(row.comparison_key, "comparison key");
            const series = groups.get(key) ?? {
                key, workload: string(row.workload, "workload"), profile: string(row.profile, "profile"),
                scenario: string(row.scenario, "scenario"), metric: string(row.metric, "metric"), runs: [],
            };
            series.runs.push({ run, archive, samples: list(row.samples, "samples") });
            groups.set(key, series);
        }
    }
    const lines = ["# Benchmark history", "", "Generated from the append-only [history](history.jsonl). Every report is retained by content hash.",
        "Samples with errors or missing results remain recorded; failed elapsed times are not successful-build timings.",
        "Series separate workload inputs, harness, native environment, profile and measurement type. Compiler revisions may change within a series.",
        "Deltas compare successful medians with the previous comparable run. These samples do not establish statistical confidence.", ""];
    const ordered = [...groups.values()].sort((a, b) => compareText(a.workload, b.workload) ||
        compareText(a.profile, b.profile) || compareText(a.scenario, b.scenario) || compareText(a.key, b.key));
    const date = (run: JsonObject) => string(run.measured_utc || run.recorded_utc, "run timestamp");
    for (const { key, workload, profile, scenario, metric, runs } of ordered) {
        runs.sort((a, b) => compareText(date(a.run), date(b.run)));
        lines.push(`## ${workload} / ${profile} / ${scenario}`, "",
            `Metric: \`${metric}\`. Comparable series: \`${key.slice(0, 12)}\`.`, "",
            "| Measured (UTC) | Run | Compiler revision | Successful / total | Median (s) | Min–max (s) | Change |",
            "| --- | --- | --- | ---: | ---: | ---: | ---: |");
        let previous: number | undefined;
        for (const { run, archive, samples } of runs) {
            const values = samples.flatMap(value => {
                const sample = object(value, "sample");
                const seconds = numberValue(sample.seconds);
                return sample.failure === null && typeof seconds === "number" ? [seconds] : [];
            }).sort((a, b) => a - b);
            const middle = Math.floor(values.length / 2);
            const median = !values.length ? undefined : values.length % 2 ? values[middle] : (values[middle - 1] + values[middle]) / 2;
            const change = median !== undefined && previous ? (median / previous - 1) * 100 : undefined;
            const delta = change === undefined ? "—" : `${change >= 0 ? "+" : ""}${fixed(change, 1)}%`;
            const label = string(run.label, "run label").replace(/[|\[\]]/g, "\\$&").replaceAll("\n", " ") +
                (run.partial ? " (partial run)" : "");
            const revision = string(run.compiler_revision || "unknown", "compiler revision").slice(0, 12);
            const hash = string(run.report_sha256, "report hash").slice(0, 12);
            const cell = archive.status === "verified" ? `[${label}](${archive.path})` :
                `${label} (\`${hash}\`${archive.status === "invalid" ? ", invalid archive" : ""})`;
            const stats = median === undefined ? "unavailable | unavailable" :
                `${fixed(median, 4)} | ${fixed(values[0], 4)}–${fixed(values[values.length - 1], 4)}`;
            lines.push(`| ${run.measured_utc || "unknown"} | ${cell} | ${revision} | ${values.length} / ${samples.length} | ${stats} | ${delta} |`);
            if (median !== undefined) previous = median;
        }
        lines.push("");
    }
    fs.writeFileSync(output, lines.join("\n"), "utf8");
}

const usage = "Usage: benchmark_history [--history PATH] {record REPORT [--label LABEL] [--compiler-revision REVISION] [--partial] | render}";

export function main(args: string[]): number {
    let history = defaultHistory;
    let command: string | undefined;
    let report: string | undefined;
    let options: RecordOptions = {};
    try {
        let index = 0;
        while (args[index] === "--history" || args[index]?.startsWith("--history=")) {
            const option = args[index++];
            if (option === "--history" && (args[index] === undefined || args[index].startsWith("--"))) {
                throw new Error("--history requires a path");
            }
            history = option === "--history" ? args[index++] : option.slice("--history=".length);
        }
        command = args[index++];
        if (command === "--help" || command === "-h") {
            console.log(usage);
            return 0;
        }
        if (command !== "record" && command !== "render") throw new Error("expected record or render");
        const parsed = parseArgs({ args: args.slice(index), allowPositionals: true, options: {
            help: { type: "boolean", short: "h" },
            label: { type: "string" }, "compiler-revision": { type: "string" }, partial: { type: "boolean" },
        } });
        if (parsed.values.help) {
            console.log(usage);
            return 0;
        }
        const { label, "compiler-revision": compilerRevision, partial } = parsed.values;
        if (command === "record" ? parsed.positionals.length !== 1 :
            parsed.positionals.length || label !== undefined || compilerRevision !== undefined || partial) {
            throw new Error(`invalid arguments for ${command}`);
        }
        [report] = parsed.positionals;
        options = { history, label, compilerRevision, partial };
    } catch (error) {
        console.error(usage);
        console.error(error instanceof Error ? error.message : error);
        return 2;
    }
    if (report !== undefined) console.log(record(report, options) ? "Recorded benchmark report" : "Report already recorded");
    render(history);
    return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === import.meta.filename) {
    try {
        process.exitCode = main(process.argv.slice(2));
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        process.exitCode = 1;
    }
}

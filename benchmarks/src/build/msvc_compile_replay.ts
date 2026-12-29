import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { closeSync, openSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { availableParallelism, cpus, release } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { GeneratedPackReader, parseGeneratedPack } from "./generated_pack.ts";
import { benchmarkSignal, cli, digest, integer, newDirectory, now, runCli, sha256, terminateChild } from "../shared/harness.ts";
import { repositoryRoot } from "../shared/paths.ts";

const flags = ["/nologo", "/std:c17", "/utf-8", "/Z7", "/O2", "/fp:strict"];
const batchSize = 48;

export function parseReplayIndex(bytes: Buffer): string[][] {
    const newline = bytes.indexOf(10);
    assert.ok(newline !== -1, "missing generated index header");
    const [magic, expected] = bytes.subarray(0, newline).toString("utf8").trim().split("\t");
    assert.equal(magic, "zeo-cg-index-v4");
    const body = bytes.subarray(newline + 1);
    assert.equal(sha256(body), expected, "generated index checksum");
    return new TextDecoder("utf-8", { fatal: true }).decode(body).trimEnd().split(/\r?\n/).map(line => line.split("\t"));
}

type Schedule = "grouped" | "rolling";

type CompileControl = {
    signal: AbortSignal;
    fail(error: unknown): void;
};

export async function runCompileSchedule<T>(mode: Schedule, entries: readonly T[], jobs: number,
    compile: (entry: T, control: CompileControl) => Promise<void>): Promise<void> {
    const controller = new AbortController();
    let failure: { error: unknown } | undefined;
    const control: CompileControl = {
        signal: controller.signal,
        fail(error) {
            if (!failure) {
                failure = { error };
                controller.abort(error);
            }
        },
    };
    const size = mode === "grouped" ? jobs : entries.length;
    for (let first = 0; first < entries.length; first += size) {
        let next = first;
        const end = Math.min(first + size, entries.length);
        const worker = async () => {
            try {
                while (!failure && next < end) await compile(entries[next++], control);
            } catch (error) {
                control.fail(error);
            }
        };
        await Promise.all(Array.from({ length: Math.min(jobs, end - first) }, worker));
        if (failure) throw failure.error;
    }
}

await runCli(import.meta.main, async () => {
    const args = cli("msvc_compile_replay.ts --cache PATH --index FILE --output NEW_DIRECTORY [--work NEW_DIRECTORY] [--batches N,N] [--jobs N] [--samples N]", {
        cache: { type: "string" }, index: { type: "string" }, output: { type: "string" }, batches: { type: "string" },
        work: { type: "string" },
        jobs: { type: "string", default: String(Math.min(4, availableParallelism())) }, samples: { type: "string", default: "2" },
    });
    if (!args) return 0;
    assert.equal(process.platform, "win32");
    assert.equal(process.arch, "x64");
    const jobs = integer(args.required("jobs"));
    const samples = integer(args.required("samples"));
    assert.ok(jobs >= 2 && jobs <= 32 && samples >= 2 && samples <= 20);
    const cache = resolve(args.required("cache"));
    const index = resolve(args.required("index"));
    const output = resolve(args.required("output"));
    newDirectory(output);
    const stage = args.values.work ? resolve(args.values.work) : join(output, "stage");
    newDirectory(stage);
    const env = { ...process.env, TMP: stage, TEMP: stage, TMPDIR: stage, VSLANG: "1033" };
    assert.ok(!Object.entries(env).some(([name, value]) => /^(?:CL|_CL_)$/i.test(name) && value), "clear CL and _CL_");
    const tool = execFileSync("where.exe", ["cl.exe"], { encoding: "utf8", env, windowsHide: true }).trim().split(/\r?\n/)[0];
    const roots = [join(repositoryRoot, "compiler/src/native"), join(repositoryRoot, "src/codegen/runtime")];
    const valid = /^(?:program|zeo_[a-z0-9_]+)\.c$/;
    const indexBytes = readFileSync(index);
    const rows = parseReplayIndex(indexBytes);
    const units = rows.filter(([kind]) => kind === "unit");
    const count = Math.ceil(units.length / batchSize);
    const selected = args.values.batches ? args.values.batches.split(",").map(integer) : Array.from({ length: count }, (_, n) => n);
    assert.ok(selected.length && selected.every(n => n >= 0 && n < count) && new Set(selected).size === selected.length);
    const wanted = new Set(selected);
    const batch = (ordinal: number) => ordinal === units.length - 2 && units.length % batchSize === 1
        ? count - 1 : Math.floor(ordinal / batchSize);
    const inputs = new Map<number, { ordinal: number; name: string; label: string; source: string; snapshot: string }[]>();
    const packs = new GeneratedPackReader(cache);
    let ordinal = 0;
    for (const row of rows) {
        if (row[0] === "pack") {
            packs.begin(parseGeneratedPack(row));
        } else if (row[0] === "unit") {
            const [, name, label, source] = row;
            const data = packs.take(source) ?? readFileSync(join(cache, "generated", `${source}.c`));
            assert.match(name, valid);
            assert.equal(sha256(data), source);
            const group = batch(ordinal);
            if (wanted.has(group)) {
                writeFileSync(join(stage, name), data, { flag: "wx" });
                if (!inputs.has(group)) inputs.set(group, []);
                inputs.get(group)!.push({ ordinal, name, label, source, snapshot: "" });
            }
            ordinal++;
        } else {
            packs.finish();
        }
    }
    packs.finish();

    const signal = benchmarkSignal();
    const child = (options: string[], log: string, control?: CompileControl) => new Promise<void>((done, fail) => {
        const stop = control?.signal;
        const cancellation = signal && stop ? AbortSignal.any([signal, stop]) : signal ?? stop;
        cancellation?.throwIfAborted();
        const fd = openSync(join(stage, log), "w");
        try {
            const compiler = spawn(tool, options, { cwd: stage, env, windowsHide: true, stdio: ["ignore", fd, fd] });
            let problem: { error: unknown } | undefined;
            const recordFailure = (error: unknown) => {
                if (problem) return false;
                problem = { error };
                control?.fail(error);
                return true;
            };
            const cancel = (error: unknown) => {
                if (!recordFailure(error)) return;
                if (compiler.exitCode === null && compiler.signalCode === null) terminateChild(compiler);
            };
            const abort = () => cancel(cancellation?.reason);
            cancellation?.addEventListener("abort", abort, { once: true });
            const timeout = setTimeout(() => cancel(new Error(`MSVC timed out, see ${log}`)), 180_000);
            compiler.once("error", recordFailure);
            compiler.once("exit", (code, cause) => {
                if (code !== 0) recordFailure(new Error(`MSVC exited ${code ?? cause}, see ${log}`));
            });
            compiler.once("close", (code, cause) => {
                clearTimeout(timeout);
                cancellation?.removeEventListener("abort", abort);
                if (problem) fail(problem.error);
                else if (code === 0) done();
                else fail(new Error(`MSVC exited ${code ?? cause}, see ${log}`));
            });
        } finally {
            closeSync(fd);
        }
    });

    for (const [group, entries] of inputs) {
        await child([...flags, "/P", "/EP", ...roots.map(root => `/I${root}`), ...entries.map(unit => `/Tc${unit.name}`)], `prep-${group}.log`);
        for (const unit of entries) {
            const input = `${unit.name.slice(0, -2)}.i`;
            unit.snapshot = digest(join(stage, input));
            renameSync(join(stage, input), join(stage, `${unit.ordinal}.i`));
        }
    }

    const controls = new Map<number, { object: string; diagnostics: string }>();
    const timings = [];
    const receipt = { schema: 1, index: sha256(indexBytes), tool: basename(tool),
        tools: Object.fromEntries(["cl.exe", "c1.dll", "c2.dll"].map(name => [name, digest(join(dirname(tool), name))])),
        release: release(), cpu: cpus()[0].model, logicalCpus: cpus().length, flags, jobs, samples,
        batches: Object.fromEntries(inputs), timings };
    const save = () => writeFileSync(join(output, "receipt.json"),
        JSON.stringify({ ...receipt, checkedOutputs: Object.fromEntries(controls) }, null, 2) + "\n");
    save();
    for (let sample = 0; sample < samples; sample++) {
        const order: Schedule[] = sample % 2 === 0 ? ["grouped", "rolling"] : ["rolling", "grouped"];
        for (const mode of order) {
            for (const [group, entries] of inputs) {
                const start = now();
                const spans: { ordinal: number; start: number; end: number }[] = [];
                await runCompileSchedule(mode, entries, jobs, async ({ ordinal }, control) => {
                    const began = now();
                    await child([...flags, "/c", `/Fo${ordinal}.obj`, `/Tc${ordinal}.i`], `${ordinal}.log`, control);
                    spans.push({ ordinal, start: began - start, end: now() - start });
                });
                const wall = now() - start;
                for (const { ordinal, snapshot } of entries) {
                    assert.equal(digest(join(stage, `${ordinal}.i`)), snapshot);
                    const objectPath = join(stage, `${ordinal}.obj`);
                    const data = readFileSync(objectPath);
                    // Ignore the compilation timestamp in x64 COFF and bigobj headers.
                    const machine = data.readUInt16LE(0);
                    assert.ok(machine === 0x8664 || (machine === 0 && data.readUInt16LE(2) === 0xffff && data.readUInt16LE(6) === 0x8664));
                    data.writeUInt32LE(0, machine === 0 ? 8 : 4);
                    const result = { object: sha256(data), diagnostics: digest(join(stage, `${ordinal}.log`)) };
                    if (controls.has(ordinal)) assert.deepEqual(result, controls.get(ordinal), `different outputs for ${ordinal}`);
                    else controls.set(ordinal, result);
                    rmSync(objectPath);
                }
                const occupancy = spans.reduce((sum, span) => sum + span.end - span.start, 0) / (wall * jobs);
                timings.push({ sample: sample + 1, mode, group, wall, occupancy, spans });
                save();
                console.log(`${sample + 1} ${mode} batch ${group} ${wall.toFixed(3)} s, ${(100 * occupancy).toFixed(1)}% slot occupancy`);
            }
        }
    }
    return 0;
});

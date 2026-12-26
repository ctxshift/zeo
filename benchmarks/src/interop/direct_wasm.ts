import { readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { isMainThread, parentPort, Worker, workerData } from "node:worker_threads";
import { benchmarkSignal, cli, digest, median, newDirectory, runCli } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { checked, countOption, outputOptions, repo } from "../shared/specialty.ts";

type Fixture = "scalar" | "scan";

function measure(artifact: string, fixture: Fixture): number {
    const compiled = new WebAssembly.Module(readFileSync(artifact));
    const { exports } = new WebAssembly.Instance(compiled, { env: { host_step: (value: number) => value ^ 42 } });
    const rounds = 1_000_000;
    const run = () => {
        let sum = 0;
        if (fixture === "scalar") {
            const step = exports.step as (value: number) => number;
            for (let i = 0; i < rounds; ++i) sum += step(i & 1);
            if (sum !== rounds * 42.5) throw new Error("scalar oracle failed");
        } else {
            const search = exports.search as (offset: number, length: number, value: number) => number;
            for (let i = 0; i < rounds; ++i) sum += search(0, 6, i % 5);
            // First offsets of a, NUL, 0x80, b and missing z (returned as signed -1).
            if (sum !== (0 + 1 + 2 + 4 - 1) * rounds / 5) throw new Error("scan oracle failed");
        }
    };
    run();
    const start = process.hrtime.bigint();
    run();
    return Number(process.hrtime.bigint() - start) / rounds;
}

export async function measureWithDeadline(artifact: string, fixture: Fixture, timeoutMs = 300_000,
    signal = benchmarkSignal()): Promise<number> {
    signal?.throwIfAborted();
    const worker = new Worker(new URL(import.meta.url), { workerData: { artifact, fixture } });
    let timer: NodeJS.Timeout | undefined;
    let abort: (() => void) | undefined;
    try {
        return await new Promise<number>((resolve, reject) => {
            worker.once("message", resolve);
            worker.once("error", reject);
            worker.once("exit", code => reject(new Error(`Wasm oracle exited before reporting a result (exit ${code})`)));
            timer = setTimeout(() => reject(new Error(`${fixture} Wasm oracle timed out after ${timeoutMs} ms`)),
                Math.min(timeoutMs, 2 ** 31 - 1));
            abort = () => reject(signal!.reason);
            signal?.addEventListener("abort", abort, { once: true });
        });
    } finally {
        clearTimeout(timer);
        if (abort) signal?.removeEventListener("abort", abort);
        await worker.terminate();
    }
}

if (!isMainThread && import.meta.main) {
    const { artifact, fixture } = workerData as { artifact: string; fixture: Fixture };
    parentPort!.postMessage(measure(artifact, fixture));
}

await runCli(isMainThread && import.meta.main, async () => {
    const args = cli("src/interop/direct_wasm.ts --compiler PATH --output DIR --notes TEXT [--samples N] [--timeout SECONDS]", {
        ...outputOptions, samples: countOption(5), timeout: countOption(300),
    });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler"));
    const output = resolve(args.required("output"));
    const notes = args.required("notes");
    const samples = Number(args.required("samples"));
    const timeoutMs = Number(args.required("timeout")) * 1000;
    const backends = ["c", "direct-wasm"];
    const records: { fixture: string; backend: string; sample: number; source_sha256: string;
        bytes: number; build_ms: number; ns_per_call: number }[] = [];
    const report = { compiler_sha256: digest(compiler), notes, node: process.version, samples: records };
    newDirectory(output);
    for (const fixture of ["scalar", "scan"] as const) {
        const source = join(repo, "tests/fixtures", `direct_wasm_${fixture}.zeo`);
        for (let sample = 0; sample < samples; sample++) {
            for (const backend of sample % 2 === 0 ? backends : backends.toReversed()) {
                const work = join(output, fixture, String(sample), backend);
                newDirectory(work);
                const artifact = join(work, "probe.wasm");
                const env = backend === "direct-wasm" ? {
                    ...process.env, ZEO_WASM_TOOLCHAIN_DIR: join(work, "absent-sdk"), CC: join(work, "absent-compiler"),
                } : undefined;
                const build = await checked([compiler, "build", source, "-o", artifact,
                    "--kind", "shared-library", "--platform", "wasm32-freestanding",
                    "--backend", backend, "--profile", "shipping", "--runtime-checks", "on"], { env });
                records.push({ fixture, backend, sample, source_sha256: digest(source),
                    bytes: statSync(artifact).size, build_ms: build.seconds * 1000,
                    ns_per_call: await measureWithDeadline(artifact, fixture, timeoutMs) });
                save(join(output, "report.json"), report);
            }
        }
        for (const backend of backends) {
            const rows = records.filter(row => row.fixture === fixture && row.backend === backend);
            const [ms, bytes, ns] = (["build_ms", "bytes", "ns_per_call"] as const)
                .map(key => median(rows.map(row => row[key]))!);
            console.log(`${fixture} ${backend}: ${ms.toFixed(2)} ms, ${bytes} bytes, ${ns.toFixed(2)} ns/call`);
        }
    }
    return 0;
});

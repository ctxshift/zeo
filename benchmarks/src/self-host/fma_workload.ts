import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { cli, command, digest, integer, median, newDirectory, runCli, UsageError } from "../shared/harness.ts";

await runCli(import.meta.main, async () => {
    const args = cli("src/self-host/fma_workload.ts --baseline PATH --candidate PATH --output DIR [--samples N] [--timeout SECONDS]", {
        baseline: { type: "string" }, candidate: { type: "string" }, output: { type: "string" },
        samples: { type: "string", default: "9" }, timeout: { type: "string", default: "30" },
    });
    if (!args) return 0;
    const compilers = [["baseline", resolve(args.required("baseline"))], ["candidate", resolve(args.required("candidate"))]];
    const out = resolve(args.required("output"));
    const samples = integer(args.required("samples"));
    const timeout = integer(args.required("timeout"));
    if (samples < 1 || timeout < 1) throw new UsageError("--samples and --timeout must be positive");
    newDirectory(out);
    const source = join(out, "fma-throughput.zeo");
    const declarations = Array.from({ length: 64 }, (_, index) => {
        const type = index % 2 ? "f64" : "f32";
        return `export C fn fused${index}(a: ${type}, b: ${type}, c: ${type}) -> ${type} { return intrinsic.num.fma(a, b, c); }`;
    });
    writeFileSync(source, `use intrinsic;\n${declarations.join("\n")}\n`);
    const records = [];
    let expected: Buffer | undefined;
    for (let sample = 0; sample <= samples; sample++) {
        for (const [label, compiler] of sample % 2 ? [...compilers].reverse() : compilers) {
            const tag = `${sample}-${label}`;
            const wasm = join(out, `${tag}.wasm`);
            const build = [compiler, "build", source, "--backend", "direct-wasm", "--kind", "shared-library", "--platform", "wasm32-freestanding",
                "--profile", "iteration", "--runtime-checks", "on", "--no-cache", "-o", wasm];
            const result = await command(build, timeout);
            writeFileSync(join(out, `${tag}.json`), JSON.stringify({ ...result, command: build }, null, 2) + "\n");
            assert.equal(result.exit, 0, `${tag} failed. See ${join(out, `${tag}.json`)}`);
            const bytes = readFileSync(wasm);
            expected ??= bytes;
            assert(bytes.equals(expected), `${tag} emitted different Wasm bytes`);
            const { exports } = new WebAssembly.Instance(new WebAssembly.Module(bytes));
            for (let index = 0; index < declarations.length; index++) {
                const fused = exports[`fused${index}`];
                assert(typeof fused === "function");
                assert.equal(fused(2, 3, 4), 10);
            }
            records.push({ label, sample, warmup: sample === 0, seconds: result.seconds, wasmSha256: digest(wasm) });
        }
    }
    const summary = compilers.map(([label, compiler]) => ({ label, compilerSha256: digest(compiler),
        medianSeconds: median(records.filter(record => record.label === label && !record.warmup).map(record => record.seconds)),
    }));
    writeFileSync(join(out, "report.json"), JSON.stringify({ sourceSha256: digest(source), summary, records }, null, 2) + "\n");
    console.log(JSON.stringify(summary));
    return 0;
});

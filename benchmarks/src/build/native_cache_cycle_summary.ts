import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

function median(numbers: number[]): number {
    const ordered = [...numbers].sort((left, right) => left - right);
    return (ordered[Math.floor((ordered.length - 1) / 2)] + ordered[Math.floor(ordered.length / 2)]) / 2;
}

export function summarizeNativeCacheCycle(receipt: string) {
    const data = JSON.parse(readFileSync(receipt, "utf8"));
    const scenarios = ["clean", "warm", "private-edit", "zeo-function-body-edit"];
    const summaries = [];
    for (const scenario of scenarios) {
        for (const compiler of ["base", "new"]) {
            const matching = data.records.filter(record => record.scenario === scenario && record.side === compiler);
            const timed = matching.filter(record => typeof record.repetition === "number");
            assert.equal(timed.length, data.samples);
            const measured = matching.find(record => record.repetition === "bytes");
            assert(measured);
            // Only the generated batch contains two units. A proof hit can leave only native samples.
            const generated = measured.byte_samples.find(([units]) => units === 2);
            assert(generated || scenario === "warm" || scenario === "private-edit", `${compiler} ${scenario} must preprocess generated C`);
            assert(timed.every(record => record.preprocess.child_samples === measured.preprocess.child_samples));
            const elapsed = timed.map(record => record.seconds * 1000);
            summaries.push({
                scenario, compiler, unit_passes: measured.pass_units, preprocess_processes: measured.preprocess.child_samples,
                transcript_bytes: measured.bytes, generated_first_pass_bytes: generated?.[1] ?? 0,
                c_compiles: measured.compile.child_samples, linker_processes: measured.link.child_samples,
                total_ms: +median(elapsed).toFixed(2),
                min_ms: +Math.min(...elapsed).toFixed(2),
                max_ms: +Math.max(...elapsed).toFixed(2),
                preprocess_ms: +median(timed.map(record => record.preprocess.wall_ns / 1e6)).toFixed(2),
                cache_validation_ms: +median(timed.map(record => record.validation.wall_ns / 1e6)).toFixed(2),
                output_exit: measured.executable_exit,
            });
        }
    }
    console.table(summaries);
    writeFileSync(join(dirname(receipt), "summary.json"), JSON.stringify(summaries, null, 2) + "\n");
}

if (import.meta.main) summarizeNativeCacheCycle(process.argv[2]);

import assert from "node:assert/strict";
import { appendFileSync, mkdirSync, readFileSync, readdirSync, unlinkSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { capture, readTrace, traceEnvironment, validBuild } from "./build_trace.ts";
import { cli, digest, integer, newDirectory, runCli } from "../shared/harness.ts";
import { repositoryRoot } from "../shared/paths.ts";
import { legacyRuntime, runtime as sharedRuntime, stageRuntimeRoot } from "../shared/runtime_inputs.ts";

function telemetryStation(index: number, edit: number) {
    const samples = Array.from({ length: 8 }, (_, sample) => (index * 13 + sample * 17) % 140 - 20);
    const gain = index % 4 + 1;
    const accepted = samples.filter(sample => sample >= 0 && sample <= 100);
    const total = accepted.reduce((sum, sample) => sum + sample * gain, 0);
    return {
        count: accepted.length, total,
        source: `fn calibration_${index}(total: i32) -> i32 { return total + ${edit}; }
fn value_${index}() -> Report {
    const readings: [i32; 8] = [${samples.join(", ")}];
    var count: i32 = 0;
    var total: i32 = 0;
    for index in 0..8 {
        const sample = readings[index];
        if sample >= 0 && sample <= 100 {
            count += 1;
            total += sample * ${gain};
        }
    }
    return Report { count, total: calibration_${index}(total) };
}
`,
    };
}

function missingHeaderDiagnostics(stderr: string) {
    return stderr.split(/\r?\n/).flatMap(line => {
        const diagnostic = line.match(/(?:fatal error C1083:|error: native C preprocessing failed).*$/);
        return diagnostic ? [diagnostic[0].trim()] : [];
    });
}

await runCli(import.meta.main, async () => {
    const args = cli("generated_cache_cycle.ts --compiler PATH --output NEW_DIRECTORY [--units COUNT] [--headers] [--max-warm-preprocess COUNT] [--telemetry] [--other-compiler PATH] [--proof-reuse]", {
        compiler: { type: "string" }, output: { type: "string" }, units: { type: "string", default: "105" },
        headers: { type: "boolean" }, "max-warm-preprocess": { type: "string" },
        telemetry: { type: "boolean" }, "other-compiler": { type: "string" }, "proof-reuse": { type: "boolean" },
    });
    if (!args) return 0;
    assert.equal(process.platform, "win32");
    const compiler = resolve(args.required("compiler"));
    const output = resolve(args.required("output"));
    const units = integer(args.required("units"));
    assert.ok(units > 48, "the fixture must span multiple preprocessing batches");
    const headers = args.flags.has("headers");
    const telemetry = args.flags.has("telemetry");
    const proofReuse = args.flags.has("proof-reuse");
    const otherCompiler = args.values["other-compiler"] && resolve(args.values["other-compiler"]);
    if (otherCompiler) assert.notEqual(digest(otherCompiler), digest(compiler));
    const maxWarmPreprocess = args.values["max-warm-preprocess"] && integer(args.values["max-warm-preprocess"]);
    newDirectory(output);
    const source = join(output, "src");
    const temp = join(output, "tmp");
    mkdirSync(source);
    mkdirSync(temp);
    const runtime = headers || otherCompiler ? stageRuntimeRoot(join(output, "runtime-inputs")) : repositoryRoot;
    const headerName = "generated_cycle_value.h";
    const shadowHeader = join(runtime, "compiler/src/native", headerName);
    const primaryHeaders = [sharedRuntime, legacyRuntime].map(layout => join(runtime, layout, headerName));
    const writeHeader = (path: string, value: number) => writeFileSync(path,
        `#pragma once\nstatic inline int32_t generated_cycle_value(void) { return ${value}; }\n`);
    if (headers) {
        appendFileSync(join(runtime, "compiler/src/native/bootstrap_runtime.h"), `\n#include "${headerName}"\n`);
        for (const header of primaryHeaders) writeHeader(header, 0);
    }
    const manifest = join(output, "package.toml");
    writeFileSync(manifest, [
        "manifest-version = 1", "[package]", 'name = "generated-cache-cycle"', 'version = "0.1.0"',
        'source-root = "src"', "[targets.app]", 'kind = "executable"', 'root-module = ""', "",
    ].join("\n"));
    const writeUnit = (index: number, value: number) => writeFileSync(join(source, `unit${index}.zeo`), telemetry
        ? telemetryStation(index, index === 1 ? value - 42 : 0).source
        : `fn private_${index}() -> i32 { return ${value}; }\npub fn value_${index}() -> i32 { return private_${index}(); }\n`);
    for (let index = 1; index < units; ++index) writeUnit(index, index === 1 ? 42 : 0);
    const expression = Array.from({ length: units - 1 }, (_, index) => `value_${index + 1}()`).join(" + ");
    const foreign = headers ? "extern C fn generated_cycle_value() -> i32;\n" : "";
    const exit = (value: string) => headers ? `unsafe { return ${value} + generated_cycle_value(); }` : `return ${value};`;
    if (telemetry) {
        const stations = Array.from({ length: units - 1 }, (_, index) => telemetryStation(index + 1, 0));
        const count = stations.reduce((sum, station) => sum + station.count, 0);
        const total = stations.reduce((sum, station) => sum + station.total, 0);
        const aggregation = stations.map((_, index) => `    const report_${index} = value_${index + 1}();
    count += report_${index}.count;
    total += report_${index}.total;`).join("\n");
        writeFileSync(join(source, "main.zeo"), `${foreign}struct Report { count: i32, total: i32 }
fn main() -> i32 {
    var count: i32 = 0;
    var total: i32 = 0;
${aggregation}
    if count != ${count} { return 11; }
    ${exit(`42 + total - ${total}`)}
}
`);
    } else {
        writeFileSync(join(source, "main.zeo"), `${foreign}fn main() -> i32 { ${exit(expression)} }\n`);
    }
    const exe = join(output, "cycle.exe");
    const env = traceEnvironment(true, false, false);
    for (const name of ["CC", "ZEO_NATIVE_JOBS", "ZEO_NATIVE_COMPILE_CHILD", "ZEO_CACHE_MAX_BYTES", "ZEO_CACHE_MAX_ENTRIES"]) delete env[name];
    Object.assign(env, { TMP: temp, TEMP: temp, TMPDIR: temp, ZEO_TOOLCHAIN_CACHE_DIR: join(output, "toolchains") });
    const checkArgs = [manifest, "--target", "app"];
    const options = [...checkArgs, "--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict",
        "--linker", "system", "--runtime-root", runtime, "--timings", "--explain", "-o", exe];
    const rows = [];
    const receipt = join(output, "receipt.json");
    const save = () => writeFileSync(receipt, JSON.stringify({ compiler: digest(compiler), units, telemetry, proofReuse, rows }, null, 2) + "\n");
    let cleanImage: string | undefined;
    let missingDiagnostics: string[] | undefined;
    const cold = [0, units, 0, 1] as const;
    const warm = [units, 0, 1, 0] as const;
    const closureDir = join(output, "cache", "object-closures");
    const dependencyRecords = () => readdirSync(closureDir).filter(name => /^msvc-generated-[0-9a-f]{64}\.proof$/.test(name));
    const scenarios = [
        ["clean", 42, cold],
        ...(proofReuse ? [["first-unchanged", 42, warm]] as const : []),
        ["warm", 42, warm],
        ...(proofReuse && headers ? [["overlapping-output", 42, undefined]] as const : []),
        ...(proofReuse ? [
            ["corrupt-record", 42, warm], ["recovered-record", 42, warm],
            ["missing-record", 42, warm], ["restored-record", 42, warm],
        ] as const : []),
        ["private-edit", 43, [units - 1, 1, 0, 1]], ["clean-oracle", 43, cold],
        ...(otherCompiler ? [
            ["changed-flags", 43, cold], ["changed-flags-warm", 43, warm],
            ...(proofReuse ? [["changed-flags-steady", 43, warm]] as const : []),
            ["changed-flags-oracle", 43, cold],
            ["changed-compiler", 43, undefined], ["changed-compiler-oracle", 43, cold],
        ] as const : []),
        ...(headers ? [
            ["header-edit", 45, cold],
            ...(proofReuse ? [["header-revalidate", 45, warm], ["header-unchanged", 45, warm]] as const : []),
            ["header-oracle", 45, cold],
            ["shadow-header", 46, cold],
            ...(proofReuse ? [["shadow-revalidate", 46, warm], ["shadow-unchanged", 46, warm]] as const : []),
            ["shadow-oracle", 46, cold],
            ["missing-header", 1, null],
            ["missing-header-oracle", 1, null],
        ] as const : []),
    ] as const;
    for (const [scenario, expected, counts] of scenarios) {
        if (scenario === "corrupt-record" || scenario === "missing-record") {
            const records = dependencyRecords();
            assert.equal(records.length, 1);
            const record = join(closureDir, records[0]);
            if (scenario === "corrupt-record") appendFileSync(record, "corrupt\n");
            else unlinkSync(record);
        }
        if (scenario === "private-edit") writeUnit(1, 43);
        if (scenario === "header-edit") for (const header of primaryHeaders) writeHeader(header, 2);
        if (scenario === "shadow-header") writeHeader(shadowHeader, 3);
        if (scenario === "missing-header") {
            for (const header of primaryHeaders) unlinkSync(header);
            unlinkSync(shadowHeader);
        }
        const logs = join(output, scenario);
        mkdirSync(logs);
        const checkLogs = join(logs, "check");
        mkdirSync(checkLogs);
        const runner = scenario.startsWith("changed-compiler") && otherCompiler ? otherCompiler : compiler;
        const check = await capture([runner, "check", ...checkArgs], checkLogs, 120, env, output);
        assert.ok(validBuild(check), readFileSync(check.stderr, "utf8").slice(-2000));
        const cache = scenario.endsWith("-oracle") ? ["--no-cache"] : ["--cache-dir", join(output, "cache")];
        const image = scenario === "overlapping-output" ? join(runtime, "compiler/src/native", "cycle.exe") : exe;
        const buildOptions = scenario.startsWith("changed-flags") ? options.map(option => option === "strict" ? "fast" : option) :
            options.map(option => option === exe ? image : option);
        const argv = [runner, "build", ...buildOptions, ...cache];
        const reusesImage = counts === warm;
        const previous = counts === null || reusesImage ? digest(exe) : undefined;
        const build = await capture(argv, logs, 180, env, output);
        if (counts === null) {
            assert.equal(build.timedOut, false);
            assert.equal(build.exit, expected);
            const diagnostics = missingHeaderDiagnostics(readFileSync(build.stderr, "utf8"));
            assert.ok(diagnostics.some(line => line.includes(headerName)));
            if (scenario === "missing-header") missingDiagnostics = diagnostics;
            else assert.deepEqual(diagnostics, missingDiagnostics);
            assert.equal(digest(exe), previous);
            rows.push({ scenario, argv, check_seconds: check.wall_seconds, build_seconds: build.wall_seconds,
                exit: build.exit, diagnostics });
            save();
            console.log(`${scenario} diagnosed the missing input and preserved the image`);
            continue;
        }
        assert.ok(validBuild(build), readFileSync(build.stderr, "utf8").slice(-2000));
        const trace = await readTrace(build.stderr);
        assert.ok(trace);
        const observedCounts = [trace.object_hits, trace.object_misses, trace.link_hits, trace.link_misses];
        if (counts) assert.deepEqual(observedCounts, counts);
        const sha = digest(image);
        if (reusesImage) assert.equal(sha, previous);
        if (scenario === "changed-compiler") {
            assert.equal(trace.frontend_cache_hits, 0);
            assert.equal(trace.frontend_cache_misses, 1);
        }
        if (scenario === "clean") cleanImage = sha;
        if (scenario === "warm") {
            assert.equal(sha, cleanImage);
            if (typeof maxWarmPreprocess === "number") assert.ok(trace.phases.preprocess.child_samples <= maxWarmPreprocess);
        }
        if (proofReuse) {
            if (scenario === "clean") {
                assert.equal(dependencyRecords().length, 1, "the cold build must publish one generated proof");
                assert.equal(trace.msvc_generated_proof_hits ?? 0, 0);
                assert.equal(trace.msvc_generated_preprocesses, Math.ceil(units / 48) + 1,
                    "cold preprocessing should replay only the first batch that discovers headers");
            }
            if (["first-unchanged", "warm", "recovered-record", "restored-record", "header-unchanged",
                "shadow-unchanged", "changed-flags-steady"].includes(scenario)) {
                assert.equal(trace.phases.preprocess.child_samples, 0);
                assert.equal(trace.msvc_generated_preprocesses ?? 0, 0);
                assert.equal(trace.msvc_generated_transcript_bytes ?? 0, 0);
                assert.equal(trace.msvc_generated_proof_hits, units);
            }
            if (scenario === "overlapping-output") {
                assert.equal(trace.msvc_generated_proof_hits, units);
                assert.equal(trace.object_hits, units);
                assert.equal(trace.phases.preprocess.child_samples, 0);
            }
            if (["corrupt-record", "missing-record", "header-edit", "header-revalidate", "shadow-header",
                "shadow-revalidate", "changed-flags", "changed-flags-warm"].includes(scenario)) {
                assert.equal(trace.msvc_generated_proof_hits ?? 0, 0);
                assert.ok(trace.phases.preprocess.child_samples > 0);
            }
            if (scenario === "private-edit") {
                const editedBatchUnits = units === 49 ? 47 : 48;
                assert.equal(trace.msvc_generated_proof_hits, units - editedBatchUnits);
                assert.equal(trace.msvc_generated_preprocesses, 3);
            }
        }
        const runLogs = join(logs, "run");
        mkdirSync(runLogs);
        const execution = await capture([image], runLogs, 10, env, output);
        assert.equal(execution.timedOut, false);
        assert.equal(execution.exit, expected);
        const row = { scenario, argv, check_seconds: check.wall_seconds, build_seconds: build.wall_seconds,
            preprocess: trace.phases.preprocess, validation: trace.phases.cache_validate, counts: observedCounts, sha, exit: execution.exit,
            generatedPreprocesses: trace.msvc_generated_preprocesses, generatedTranscriptBytes: trace.msvc_generated_transcript_bytes,
            generatedProofHits: trace.msvc_generated_proof_hits };
        rows.push(row);
        console.log(`${scenario} ${build.wall_seconds.toFixed(3)} s build, ${check.wall_seconds.toFixed(3)} s check, ` +
            `${row.preprocess.child_samples} preprocessors, ${observedCounts[0]} object hits, ${observedCounts[2]} link hits`);
        save();
    }
    return 0;
});

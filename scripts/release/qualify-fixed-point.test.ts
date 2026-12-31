import assert from "node:assert/strict";
import { mkdirSync, readFileSync } from "node:fs";
import { join, sep } from "node:path";
import { test } from "node:test";
import * as corpus from "./corpus.ts";
import { readJson, sha, shaBytes, windows } from "./evidence.ts";
import { accepted, compareLanes, controls, emissionCommands, generatedFiles, inventoryText, main, mismatches,
    runLanes, stageInventory, verifyEmissions, verifyInstalledSources, verifyProof } from "./qualify-fixed-point.ts";
import { fields, PROOF_CONTROLS, PROOF_NAMES, scratch, write } from "./test-fixtures.ts";

const EXE = windows ? "zeo-dev.exe" : "zeo-dev";
const FLAGS = ["--profile", "iteration", "--runtime-checks", "on", "--float-mode", "strict",
    "--target", "zeo-dev", "--locked", "--package-cache"];
const GENERATED = ["zeo_entry.c", "zeo_program.h", "zeo_unit_0.c"];
const MANIFEST = "proof/manifest.json";
const REPORT = "proof/report.json";
const PRODUCER = "zeo_executable_sha256";

function emissionLog(build: string) {
    const emit = (stage: number, input: string, output: string) => "-- " + [
        join(build, "stage" + stage, "bin", EXE), "emit-c", join(build, input, "compiler/package.toml"),
        join(build, output), ...FLAGS, join(build, "bundle/packages"),
    ].join(";");
    return [emit(0, "emitter", "stage-bridge-c"), "-- " + join(build, "stage-bridge", "bin", EXE),
        emit(1, "bundle", "stage2-c"), emit(2, "bundle", "stage3-c")].join("\n");
}

test("installed inventory binds the shared runtime and both WASI assets", t => {
    const source = scratch(t);
    const archive: Record<string, string> = { compiler: "directory", runtime: "directory", verification: "directory",
        "verification/lean": "directory", assets: "directory", "assets/source-only.txt": shaBytes(Buffer.from("excluded")) };
    for (const name of ["compiler/package.toml", "runtime/integer.c", "verification/lean/lean-toolchain",
        "assets/wasi-wit-0.3.0.tar.gz", "assets/wasi-wit-0.3.1.tar.gz"]) {
        archive[name] = write(join(source, name), name);
    }
    verifyInstalledSources(source, archive);
    const { "assets/wasi-wit-0.3.1.tar.gz": _, ...missingAsset } = archive;
    assert.throws(() => verifyInstalledSources(source, missingAsset), /Missing installed WASI asset/);
    write(join(source, "assets/wasi-wit-0.3.1.tar.gz"), "changed WIT");
    assert.throws(() => verifyInstalledSources(source, archive), /Installed source payload differs/);
    write(join(source, "assets/wasi-wit-0.3.1.tar.gz"), "assets/wasi-wit-0.3.1.tar.gz");
    mkdirSync(join(source, "src"));
    assert.throws(() => verifyInstalledSources(source, archive), /Installed source payload differs/);
});

test("generated inventory binds every byte and rejects extra directories", t => {
    const root = scratch(t);
    const generated = join(root, "generated");
    for (const name of GENERATED) write(join(generated, name), "original\n");
    const path = join(root, "stage2-c.sha256");
    const files = generatedFiles(generated);
    const expected = write(path, inventoryText(files));
    assert.equal(stageInventory(path, files), expected);
    write(join(generated, "zeo_program.h"), "other\n");
    assert.throws(() => stageInventory(path, generatedFiles(generated)), /inventory does not match/);
    mkdirSync(join(generated, "extra"));
    assert.throws(() => generatedFiles(generated), /Unexpected generated C inputs/);
});

test("missing or invalid receipt host leaves a failing qualification report", async t => {
    const root = scratch(t);
    const log = t.mock.method(console, "log", () => {});
    const revision = "1".repeat(40);
    const digest = "2".repeat(64);
    for (const host of [undefined, "unknown-host"]) {
        const run = join(root, host ?? "missing-host");
        const replay = join(run, "replay");
        const receipt = { revision, ...Object.fromEntries([
            "source_archive_sha256", "stage0_archive_sha256", "compiler_lock_sha256", "fixed_point_sha256",
            "stage0_sha256", "bridge_sha256", "stage1_sha256", "stage2_sha256",
        ].map(name => [name, digest])), ...(host ? { host } : {}) };
        fields(join(replay, "build/receipt.txt"), receipt);
        const output = join(run, "output");
        assert.equal(await main(["--replay", replay, "--output", output, "--host", "linux-x64",
            "--revision", revision, "--archive-sha256", digest]), 1);
        const report = readJson(join(output, "evidence/fixed-point.json"));
        assert.equal(report.passed, false);
        assert.match(report.error, /host in receipt/);
    }
    assert.equal(log.mock.callCount(), 2);
    for (const call of log.mock.calls) assert.match(call.arguments[0], /^FAIL current release fixed point:/);
});

test("each raw inventory must independently match the authenticated receipt", t => {
    const root = scratch(t);
    for (const eol of ["\n", "\r\n"]) {
        for (const changed of [undefined, "stage2", "stage3"]) {
            const directory = join(root, `${eol.length}-${changed}`);
            const build = join(directory, "build");
            write(join(build, "bundle/compiler/package.toml"), "compiler manifest");
            write(join(directory, "install.stdout"), emissionLog(build));
            const evidence = join(directory, "evidence");
            mkdirSync(evidence);
            let raw = "";
            for (const stage of ["stage2", "stage3"]) {
                const generated = join(build, stage + "-c");
                for (const name of GENERATED) write(join(generated, name), "emitted\n");
                const inventory = inventoryText(generatedFiles(generated));
                raw = inventory.replaceAll("\n", eol);
                const other = eol === "\n" ? "\r\n" : "\n";
                write(join(build, stage + "-c.sha256"), stage === changed ? inventory.replaceAll("\n", other) : raw);
            }
            const receipt = Object.fromEntries(["revision", "host", "source_archive_sha256",
                "stage0_archive_sha256", "compiler_lock_sha256"].map(key => [key, "test"]));
            receipt.fixed_point_sha256 = shaBytes(raw);
            const report: any = { stages: { stage1: {}, stage2: {} } };
            const verify = () => verifyEmissions(build, directory, evidence, receipt, {}, report);
            if (!changed) {
                verify();
                assert.deepEqual(report.emission_mismatches, []);
                assert.equal(report.stages.stage1.metadata_sha256, report.stages.stage2.metadata_sha256);
            } else assert.throws(verify, new RegExp(changed + "-c.sha256 raw digest"));
        }
    }
});

test("emission commands must use distinct producer paths", t => {
    const root = scratch(t);
    const path = join(root, "install.stdout");
    const log = emissionLog(join(root, "original", "build"));
    write(path, log);
    assert.doesNotThrow(() => emissionCommands(path));
    const commands = log.split("\n");
    write(path, commands.filter((_, index) => index !== 1).join("\n"));
    assert.throws(() => emissionCommands(path), /Expected the bridge/);
    commands[3] = commands[3].replace(["stage2", "bin"].join(sep), ["stage1", "bin"].join(sep));
    write(path, commands.join("\n"));
    assert.throws(() => emissionCommands(path), /Stage 2 emission command/);
});

test("independent corruption controls identify the exact altered path and restore the input", t => {
    const root = scratch(t);
    const original = join(root, "first");
    write(join(original, "generated-c/zeo_unit_1.c"), "unit\n");
    write(join(original, "generated-c/zeo_program.h"), "header\n");
    corpus.save(join(original, "emission.json"), { argv: FLAGS });
    const candidate = join(root, "second");
    corpus.copyTree(original, candidate);
    const evidence = join(root, "evidence");
    mkdirSync(evidence);
    const checks = controls(original, candidate, evidence);
    assert.deepEqual(Object.fromEntries(Object.entries(checks).map(([label, check]) => [label, check.mismatches])), {
        "c-unit": ["generated-c/zeo_unit_1.c"], header: ["generated-c/zeo_program.h"], metadata: ["emission.json"],
    });
    assert.deepEqual(mismatches(original, candidate), []);
});

test("both lanes reuse the same CLI location with their respective producer bytes", async t => {
    const root = scratch(t);
    const output = join(root, "output");
    const evidence = join(output, "evidence");
    mkdirSync(evidence, { recursive: true });
    const payload = join(root, "payload");
    mkdirSync(join(payload, "source"), { recursive: true });
    mkdirSync(join(payload, "packages"));
    write(join(payload, "distribution.json"), "{}");
    const build = join(root, "build");
    const receipt: Record<string, string> = {};
    for (const stage of ["stage1", "stage2"]) receipt[stage + "_sha256"] = write(join(build, stage, "bin", EXE), stage);
    const report: any = { packages: {}, stages: { stage1: {}, stage2: {} } };
    const invocations: string[][] = [];
    await runLanes(output, evidence, build, payload, receipt, report, 1, {
        async capture(command, cwd) { return [{ command, cwd, exit: 0 }, Buffer.alloc(0), Buffer.alloc(0)] as const; },
        async replay(compiler, directory) {
            invocations.push([compiler, directory, sha(compiler)]);
            return [{ sample: { exit: 0, stdout: "", stderr: "", files: {} } }, [], { sample: null }] as const;
        },
    });
    const cli = join(output, "tool/bin", EXE);
    assert.deepEqual(invocations, [[cli, output, receipt.stage1_sha256], [cli, output, receipt.stage2_sha256]]);
    assert.deepEqual(report.corpus.mismatches, {});
});

function proofOutput(output: string, identity: string, envelope: boolean, eol = "\n") {
    const inputs = { [PRODUCER]: identity, laws: [] };
    const manifest = write(join(output, MANIFEST), corpus.reportBytes(inputs).toString().replaceAll("\n", eol));
    const report = { state: "exported", ...(envelope ? { [PRODUCER]: identity } : {}), inputs, manifest_sha256: manifest };
    write(join(output, REPORT), corpus.reportBytes(report).toString().replaceAll("\n", eol));
    write(join(output, "proof/Obligations.lean"), "theorem example : True := trivial" + eol);
    const files = corpus.inventory(output);
    return { exit: 0, stdout: "", stderr: "", files, proofPayload: corpus.proofPayload(output, files, identity) };
}

test("producer-specific provenance is the only tolerated proof difference", t => {
    const evidence = scratch(t);
    const receipt = { stage1_sha256: "1".repeat(64), stage2_sha256: "2".repeat(64) };
    const lanes = ["stage1", "stage2"].map((stage): Awaited<ReturnType<typeof corpus.replay>> => {
        const identity = receipt[stage === "stage1" ? "stage1_sha256" : "stage2_sha256"];
        const values = Object.fromEntries(PROOF_NAMES.map(name =>
            [name, proofOutput(join(evidence, stage + "-corpus/outputs", name), identity, true)]));
        const kinds = Object.fromEntries(PROOF_NAMES.map(name => [name, "proof" as const]));
        return [values, [], kinds] as const;
    });
    const report: any = {};
    compareLanes(lanes[0], lanes[1], evidence, receipt, report);
    assert.deepEqual(report.raw_corpus.mismatches, Object.fromEntries(PROOF_NAMES.map(name => [name, ["files"]])));
    assert.deepEqual(report.corpus.mismatches, {});
    assert.deepEqual(report.proof_errors, {});
    assert.deepEqual(new Set(Object.keys(report.proof_controls)), new Set(PROOF_NAMES));
    for (const checks of Object.values<Record<string, { rejected: boolean }>>(report.proof_controls)) {
        assert.deepEqual(new Set(Object.keys(checks)), new Set(PROOF_CONTROLS));
        assert.ok(Object.values(checks).every(check => check.rejected));
    }
});

test("Rust-style proof exports bind the nested producer and preserve line endings", t => {
    const root = scratch(t);
    const leftId = "1".repeat(64);
    const rightId = "2".repeat(64);
    const verify = (path: string, identity: string) => verifyProof(path,
        { exit: 0, stdout: "", stderr: "", files: corpus.inventory(path) }, identity);
    const compare = (left: corpus.Observation, right: corpus.Observation) =>
        corpus.compare({ export: left }, { export: right }, { export: "proof" }, true).mismatches;
    for (const eol of ["\n", "\r\n"]) {
        const pair = join(root, String(eol.length));
        const left = join(pair, "left");
        const right = join(pair, "right");
        proofOutput(left, leftId, false, eol);
        proofOutput(right, rightId, false, eol);
        const baseline = verify(left, leftId);
        assert.deepEqual(compare(baseline, verify(right, rightId)), {});
        const other = eol === "\n" ? "\r\n" : "\n";
        for (const change of ["nested-producer", "report-metadata", "manifest-eol", "report-eol", "lean-eol"]) {
            const output = join(pair, change);
            corpus.copyTree(right, output);
            const manifest = join(output, MANIFEST);
            const report = join(output, REPORT);
            const body = readFileSync(report, "utf8");
            if (change === "nested-producer") {
                write(report, body.replace(rightId, "3".repeat(64)));
                assert.throws(() => verify(output, rightId), /provenance/);
                continue;
            }
            if (change === "report-metadata") {
                write(report, body.replace('"state": "exported",', '"state": "exported", "detail": "changed",'));
            } else if (change === "manifest-eol") {
                const old = sha(manifest);
                const digest = write(manifest, readFileSync(manifest, "utf8").replaceAll(eol, other));
                write(report, body.replace(old, digest));
            } else if (change === "report-eol") {
                write(report, body.replaceAll(eol, other));
            } else {
                const lean = join(output, "proof/Obligations.lean");
                write(lean, readFileSync(lean, "utf8").replaceAll(eol, other));
            }
            assert.deepEqual(compare(baseline, verify(output, rightId)), { export: ["files"] }, change);
        }
    }
});

test("acceptance requires both complete lanes and every corruption control", () => {
    const lane = { observations: 52, corpus_failures: [] as string[] };
    const report = {
        stages: { stage1: { ...lane }, stage2: { ...lane } },
        corpus: { artifact_kinds_match: true, mismatches: {} }, emission_mismatches: [], proof_errors: {},
        proof_controls: Object.fromEntries(PROOF_NAMES.map(name => [name,
            Object.fromEntries(PROOF_CONTROLS.map(label => [label, { rejected: true }]))])),
        corruption_controls: { "c-unit": { rejected: true }, header: { rejected: true }, metadata: { rejected: true } },
    };
    assert.equal(accepted(report), true);
    report.stages.stage1.corpus_failures = ["oracle error"];
    assert.equal(accepted(report), false);
    report.stages.stage1 = { ...lane };
    report.stages.stage2.observations = 51;
    assert.equal(accepted(report), false);
    report.stages.stage2 = { ...lane };
    report.corruption_controls.metadata.rejected = false;
    assert.equal(accepted(report), false);
});

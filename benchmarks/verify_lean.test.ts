import assert from "node:assert/strict";
import { test } from "node:test";
import { readTimings, requireProof } from "./verify_lean.ts";

const phases = ["snapshot_copy", "installation_hash", "installation_revalidate", "support_compile",
    "generated_inputs", "source_proof", "translation_proof"];
const records = phases.map(phase => JSON.stringify({ schema: "zeo.verify.timings.v1", phase,
    elapsed_ns: 7, bytes: 0, compiled: 0, reused: phase === "support_compile" ? 11 : 0 }));

test("restarts may reuse support and skip installation copies", () => {
    const timings = readTimings(["diagnostic", ...records].join("\r\n"));
    assert.equal(timings.snapshot_copy.bytes, 0);
    assert.equal(timings.support_compile.compiled, 0);
    assert.equal(timings.support_compile.reused, 11);
    assert.equal(timings.source_proof.elapsed_ns, 7);
});

test("reject missing, duplicate and malformed timing records", () => {
    assert.throws(() => readTimings(records.slice(1).join("\n")), /Missing verification timing for snapshot_copy/);
    assert.throws(() => readTimings([...records, records[0]].join("\n")), /Invalid verification timing/);
    assert.throws(() => readTimings(records.join("\n").replace('"elapsed_ns":7', '"elapsed_ns":-1')), /Invalid verification timing/);
});

test("require a successful check of the selected Lean and exact proof inputs with all three audits", () => {
    const version = "Lean (version 4.24.0)";
    const executable = { filename: "lean.exe", sha256: "lean hash" };
    const proofs = [{ filename: "law-arrival.lean", sha256: "proof hash" },
        { filename: "law-arrival.witness.lean", sha256: "witness hash" }];
    const report = {
        schema: "zeo-verify-report-v2", command: "check", state: "verified", failure: null,
        lean: { version, installation_files: { "bin/lean.exe": executable.sha256 } },
        inputs: { proofs, effective_profile: { name: "iteration", runtime_checks: true } },
        theorem_axioms: { "ZeoProofs.law_arrival.property": [], "ZeoProofs.law_arrival.hasInput": [] },
        translation_theorem_axioms: { "ZeoEquivalenceProofs.f_0": [] },
    };
    assert.doesNotThrow(() => requireProof(report, version, executable, proofs));
    assert.throws(() => requireProof({ ...report, state: "failed" }, version, executable, proofs), /verified check report/);
    assert.throws(() => requireProof(report, version, { ...executable, sha256: "different" }, proofs), /pinned Lean/);
    assert.throws(() => requireProof({ ...report, inputs: { ...report.inputs, proofs: proofs.slice(1) } }, version, executable, proofs), /expected proof files/);
    assert.throws(() => requireProof({ ...report, inputs: { ...report.inputs, effective_profile: { name: "iteration", runtime_checks: false } } }, version, executable, proofs), /runtime checks enabled/);
    assert.throws(() => requireProof({ ...report, translation_theorem_axioms: {} }, version, executable, proofs), /theorem audits/);
});

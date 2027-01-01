import assert from "node:assert/strict";
import { join } from "node:path";
import { test } from "node:test";
import { buildArgs, cache } from "./compare-compilers.ts";
import { inventory } from "./corpus.ts";
import { HOSTS, readJson, sha, shaBytes } from "./evidence.ts";
import { assembleReview, pairRecords } from "./parity-records.ts";
import { scratch, write } from "./test-fixtures.ts";

const rust = shaBytes("rust"), candidate = shaBytes("candidate"), input = shaBytes("fixture");
const command = (lane: string) => ({ argv: [lane, "check"], compiler_sha256: shaBytes(lane),
    input_sha256: input, exit: 0, stdout: "", stderr: "" });

test("review rejects wrong producers, unequal inputs and unexpected outcomes", () => {
    const pair = (changes: object) => pairRecords(command("rust"), { ...command("candidate"), ...changes }, 0, rust, candidate);
    assert.throws(() => pair({ compiler_sha256: rust }), /Invalid command/);
    assert.throws(() => pair({ input_sha256: rust }), /Unmatched inputs/);
    assert.throws(() => pair({ exit: 1 }), /Invalid command/);
    assert.throws(() => pairRecords({ ...command("rust"), exit: 1 }, { ...command("candidate"), exit: 1 },
        1, rust, candidate), /diagnostic missing/);
});

test("assemble all five paired hosts and bind command hashes to the retained bytes", t => {
    const root = scratch(t);
    const revision = "a".repeat(40);
    const hosts = {};
    const json = (path: string, value: unknown) => write(path, JSON.stringify(value));
    for (const host of Object.keys(HOSTS)) {
        const receipt = join(root, host, "offline/receipt.txt");
        const keys = ["source_archive", "stage0_archive", "compiler_lock", "fixed_point", "stage0", "bridge", "stage1", "stage2"];
        write(receipt, ["host=" + host, "revision=" + revision, ...keys.map(k => k + "_sha256=" + candidate)].join("\n"));
        const installer_receipt_sha256 = sha(receipt);
        hosts[host] = { archive_sha256: candidate, installer_receipt_sha256, parity_rust_sha256: rust };
        const dir = join(root, host, "comparison");
        const inputs = Object.fromEntries(["valid", "invalid", "verification", "probe"].map(f => [f, { source: { bytes: 7, sha256: input } }]));
        json(join(dir, "inputs.json"), { host, revision, input, installer_receipt_sha256, rust_sha256: rust, cache,
            inputs, receipt: { stage2_sha256: candidate } });
        for (const lane of ["candidate", "rust"]) {
            const base = join(dir, lane);
            write(join(base, host.startsWith("windows") ? "compiler.exe" : "compiler"), lane);
            for (const phase of ["clean", "warm"]) {
                json(join(base, phase + ".json"), { ...command(lane),
                    argv: [lane, ...buildArgs("packages"), lane + "/cache", "-o", lane + "/image"],
                    elapsed_seconds: 1.25, peak_kib: 2, bytes: 3, image_sha256: input });
            }
            for (const step of ["valid-emit", "probe-emit"]) {
                const path = join(base, "corpus", step);
                write(join(path, "emitted/unit.c"), lane);
                json(join(path, "files.json"), inventory(join(path, "emitted")));
            }
            for (const step of ["valid-iteration", "valid-iteration-run", "invalid-check", "verify-contracts", "valid-check", "probe-build", "probe-build-fold"]) {
                const path = join(base, "corpus", step);
                const invalid = step === "invalid-check";
                json(join(path, "command.json"), { command: [lane, step], cwd: ".", exit: invalid ? 1 : 0 });
                write(join(path, "stdout"), "");
                write(join(path, "stderr"), invalid ? "E0301" : "");
            }
            const integration = join(dir, "integration", lane);
            json(join(integration, "tools.json"), { compiler_sha256: shaBytes(lane), lean_sha256: input, server_sha256: input });
            for (const name of ["c", "cpp", "c-run", "cpp-run", "lsp", "activation", "proof"]) {
                json(join(integration, name + ".json"), command(lane));
            }
        }
    }
    const index = join(root, "index.json");
    json(index, { format: 1, revision, hosts });
    const file = join(root, "windows-arm64/comparison/rust/corpus/probe-emit/emitted/unit.c");
    write(file, "changed");
    assert.throws(() => assembleReview(root, sha(index)), /emitted C mismatch/);
    write(file, "rust");
    assembleReview(root, sha(index));
    for (const category of ["positive", "negative", "runtime", "interop", "verification", "source-tools", "editor", "sdk", "self-build-performance"]) {
        const report = readJson(join(root, "parity", category + ".json"));
        for (const host of Object.keys(HOSTS)) {
            for (const [name, pair] of Object.entries<any>(report.hosts[host])) {
                for (const lane of ["rust", "candidate"]) assert.equal(pair[lane + "_record_sha256"],
                    sha(join(root, "parity", category, host, name, lane + ".json")));
            }
        }
    }
});

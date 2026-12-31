import assert from "node:assert/strict";
import { join } from "node:path";
import { test } from "node:test";
import { buildArgs, cache } from "./compare-compilers.ts";
import { HOSTS, readJson, sha } from "./evidence.ts";
import { assemble } from "./performance-records.ts";
import { scratch, write } from "./test-fixtures.ts";

test("performance evidence binds both lanes to the index and preserves measured records", t => {
    const root = scratch(t);
    const revision = "a".repeat(40), input = "b".repeat(64), rust = "c".repeat(64), candidate = "d".repeat(64);
    const hosts = {};
    for (const host of Object.keys(HOSTS)) {
        const receipt = join(root, host, "offline", "receipt.txt");
        const keys = ["source_archive", "stage0_archive", "compiler_lock", "fixed_point", "stage0", "bridge", "stage1", "stage2"];
        write(receipt, ["host=" + host, "revision=" + revision, ...keys.map(k => k + "_sha256=" + candidate)].join("\n"));
        const installer_receipt_sha256 = sha(receipt);
        hosts[host] = { archive_sha256: candidate, installer_receipt_sha256, parity_rust_sha256: rust };
        const dir = join(root, host, "comparison");
        write(join(dir, "inputs.json"), JSON.stringify({ host, revision, input, installer_receipt_sha256, rust_sha256: rust, cache }));
        for (const lane of ["candidate", "rust"]) {
            for (const phase of ["clean", "warm"]) {
                write(join(dir, lane, phase + ".json"), JSON.stringify({
                    argv: [lane, ...buildArgs("packages"), lane + "/cache", "-o", lane + "/image"],
                    compiler_sha256: lane === "rust" ? rust : candidate, input_sha256: input, exit: 0,
                    elapsed_seconds: 1.25, peak_kib: 2, bytes: 3, image_sha256: input, stdout: "", stderr: "",
                }));
            }
        }
    }
    const index = join(root, "index.json");
    write(index, JSON.stringify({ format: 1, revision, hosts }));
    const run = () => assemble(root, sha(index));
    assert.throws(() => assemble(root, input), /digest mismatch/);
    const warm = join(root, "linux-x64", "comparison", "rust", "warm.json");
    const record = readJson(warm);
    for (const edit of [{ exit: 1 }, { input_sha256: rust }, { compiler_sha256: candidate }, { peak_kib: 0 }, { elapsed_seconds: "1" },
        { argv: [...record.argv.slice(0, -1), "other"] }]) {
        write(warm, JSON.stringify({ ...record, ...edit }));
        assert.throws(run, /invalid warm/);
    }
    write(warm, JSON.stringify(record));
    run();
    const path = join(root, "parity", "self-build-performance");
    assert.equal(sha(join(path, "linux-x64", "warm", "rust.json")), sha(warm));
    assert.equal(readJson(path + ".json").hosts["linux-x64"].warm.rust_record_sha256, sha(warm));
    assert.throws(run, /EEXIST/);
});

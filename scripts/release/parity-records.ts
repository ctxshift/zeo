import { mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileInventorySha256, inventory } from "./corpus.ts";
import { HOSTS, equal, hex, jsonBytes, readFields, readJson, require, sha, shaBytes, writeJson } from "./evidence.ts";
import { assemble } from "./performance-records.ts";

const checks = {
    positive: { compile: ["valid", "valid-iteration"] },
    negative: { diagnostics: ["invalid", "invalid-check"] },
    runtime: { execution: ["valid", "valid-iteration-run"] },
    interop: { c: [], cpp: [], "c-run": [], "cpp-run": [] },
    verification: { export: ["verification", "verify-contracts"], proof: [] },
    "source-tools": { cli: ["valid", "valid-check"], lsp: [] },
    editor: { activation: [] },
    sdk: { consumer: ["probe", "probe-build"], fold: ["probe", "probe-build-fold"] },
};

export function pairRecords(rust: any, candidate: any, expected: number, rustDigest: string, candidateDigest: string) {
    require(hex(rust.input_sha256) && rust.input_sha256 === candidate.input_sha256, "Unmatched inputs");
    for (const [record, digest] of [[rust, rustDigest], [candidate, candidateDigest]]) {
        require(hex(digest) && record.compiler_sha256 === digest && record.exit === expected
            && Array.isArray(record.argv) && record.argv.length > 0 && record.argv.every((a: unknown) => typeof a === "string" && a)
            && typeof record.stdout === "string" && typeof record.stderr === "string", "Invalid command record");
        if (expected !== 0) require((record.stdout + record.stderr).includes("E0301"), "Expected diagnostic missing");
    }
    return { input_sha256: rust.input_sha256, expected_exit: expected,
        rust_record_sha256: shaBytes(jsonBytes(rust, { sorted: true })),
        candidate_record_sha256: shaBytes(jsonBytes(candidate, { sorted: true })) };
}

function corpusRecord(dir: string, inputs: any, fixture: string, step: string, compiler_sha256: string) {
    const path = join(dir, "corpus", step);
    const { command: argv, exit, cwd } = readJson(join(path, "command.json"));
    const files = inputs.inputs[fixture];
    require(files && Object.keys(files).length > 0, "Missing " + fixture);
    return { argv, cwd, exit, compiler_sha256, input_sha256: fileInventorySha256(files),
        stdout: readFileSync(join(path, "stdout"), "utf8"), stderr: readFileSync(join(path, "stderr"), "utf8") };
}

export function assembleReview(root: string, digest: string) {
    const indexPath = join(root, "index.json");
    require(sha(indexPath) === digest, "Index digest mismatch");
    const index = readJson(indexPath);
    const records = new Map<string, unknown>();
    const parity = join(root, "parity");
    for (const host of Object.keys(HOSTS)) {
        const dir = join(root, host, "comparison");
        const inputs = readJson(join(dir, "inputs.json"));
        const suffix = host.startsWith("windows") ? ".exe" : "";
        const receipt = readFields(join(root, host, "offline/receipt.txt"), true);
        require(inputs.receipt.stage2_sha256 === receipt.stage2_sha256, host + ": wrong Stage 2");
        const reference = readJson(join(dir, "integration/rust/tools.json"));
        for (const lane of ["candidate", "rust"]) {
            const base = join(dir, lane);
            const compiler = lane === "rust" ? inputs.rust_sha256 : inputs.receipt.stage2_sha256;
            const tools = readJson(join(dir, "integration", lane, "tools.json"));
            require(sha(join(base, "compiler" + suffix)) === compiler && tools.compiler_sha256 === compiler
                && hex(tools.server_sha256) && hex(tools.lean_sha256) && tools.lean_sha256 === reference.lean_sha256,
                host + ": producer mismatch");
            for (const step of ["valid-emit", "probe-emit"]) {
                const path = join(base, "corpus", step);
                const files = inventory(join(path, "emitted"));
                require(Object.keys(files).length && equal(files, readJson(join(path, "files.json"))), host + ": emitted C mismatch");
            }
        }
    }
    for (const [category, cases] of Object.entries(checks)) {
        const hosts: Record<string, unknown> = {};
        for (const host of Object.keys(HOSTS)) {
            const dir = join(root, host, "comparison");
            const inputs = readJson(join(dir, "inputs.json"));
            const pairs: Record<string, unknown> = {};
            hosts[host] = pairs;
            for (const [name, [fixture, step]] of Object.entries(cases)) {
                const read = (lane: string, compiler: string) => fixture
                    ? corpusRecord(join(dir, lane), inputs, fixture, step, compiler)
                    : readJson(join(dir, "integration", lane, name + ".json"));
                const rust = read("rust", inputs.rust_sha256);
                const candidate = read("candidate", inputs.receipt.stage2_sha256);
                const pair = pairRecords(rust, candidate, category === "negative" ? 1 : 0,
                    inputs.rust_sha256, inputs.receipt.stage2_sha256);
                const dest = join(parity, category, host, name);
                records.set(join(dest, "rust.json"), rust);
                records.set(join(dest, "candidate.json"), candidate);
                pairs[name] = pair;
            }
        }
        records.set(join(parity, category + ".json"), { format: 1, revision: index.revision, category, hosts });
    }
    assemble(root, digest);
    for (const [file, record] of records) {
        mkdirSync(dirname(file), { recursive: true });
        writeJson(file, record);
    }
}

if (import.meta.main) {
    require(process.argv.length === 4, "Expected fresh qualification directory and authenticated index digest");
    assembleReview(process.argv[2], process.argv[3]);
}

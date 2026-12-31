import { copyFileSync, mkdirSync, constants } from "node:fs";
import { join } from "node:path";
import { buildArgs, cache } from "./compare-compilers.ts";
import { HOSTS, equal, hex, numeric, readFields, readJson, require, requireCandidate, sha, writeJson } from "./evidence.ts";

const category = "self-build-performance";

export function assemble(root: string, digest: string) {
    const indexPath = join(root, "index.json");
    require(sha(indexPath) === digest, "Index digest mismatch");
    const index = readJson(indexPath);
    require(index.format === 1 && hex(index.revision, 40), "Invalid index");
    const hosts: Record<string, unknown> = {};
    const records: [string, string, string, string][] = [];
    for (const host of Object.keys(HOSTS) as (keyof typeof HOSTS)[]) {
        const row = index.hosts[host];
        const dir = join(root, host, "comparison");
        const inputs = readJson(join(dir, "inputs.json"));
        const path = join(root, host, "offline", "receipt.txt");
        const receipt = readFields(path, true);
        requireCandidate(receipt, host, index.revision, row.archive_sha256);
        require(inputs.host === host && inputs.revision === index.revision && hex(inputs.input) && equal(inputs.cache, cache)
            && sha(path) === row.installer_receipt_sha256 && inputs.installer_receipt_sha256 === row.installer_receipt_sha256
            && inputs.rust_sha256 === row.parity_rust_sha256 && hex(inputs.rust_sha256)
            && inputs.rust_sha256 !== receipt.stage2_sha256, host + ": comparison identity mismatch");
        const cases: Record<string, Record<string, unknown>> = {};
        hosts[host] = cases;
        let packages, candidateCache;
        for (const lane of ["candidate", "rust"]) {
            const compiler = lane === "candidate" ? receipt.stage2_sha256 : inputs.rust_sha256;
            let clean;
            for (const phase of ["clean", "warm"]) {
                const file = join(dir, lane, phase + ".json");
                const r = readJson(file);
                require(Array.isArray(r.argv) && r.argv.every((arg: unknown) => typeof arg === "string" && arg),
                    host + ": invalid build command");
                packages ??= r.argv[r.argv.indexOf("--package-cache") + 1];
                candidateCache ??= r.argv.at(-3);
                require(r.input_sha256 === inputs.input && r.compiler_sha256 === compiler && r.exit === 0
                    && numeric(r.elapsed_seconds) && Number.isFinite(Number(r.elapsed_seconds))
                    && Number(r.elapsed_seconds) > 0 && hex(r.image_sha256)
                    && Number.isSafeInteger(r.peak_kib) && r.peak_kib > 0 && Number.isSafeInteger(r.bytes) && r.bytes > 0
                    && equal(r.argv.slice(1, -3), buildArgs(packages)) && r.argv.at(-2) === "-o"
                    && (lane === "candidate" || r.argv.at(-3) !== candidateCache)
                    && typeof r.stdout === "string" && typeof r.stderr === "string"
                    && (phase === "clean" || equal(clean, r.argv)), host + "/" + lane + ": invalid " + phase + " record");
                clean = r.argv;
                const pair = cases[phase] ??= { input_sha256: inputs.input, expected_exit: 0 };
                pair[lane + "_record_sha256"] = sha(file);
                records.push([file, host, phase, lane]);
            }
        }
    }
    const parity = join(root, "parity");
    mkdirSync(parity, { recursive: true });
    mkdirSync(join(parity, category));
    for (const [file, host, phase, lane] of records) {
        const dest = join(parity, category, host, phase);
        mkdirSync(dest, { recursive: true });
        copyFileSync(file, join(dest, lane + ".json"), constants.COPYFILE_EXCL);
    }
    writeJson(join(parity, category + ".json"), { format: 1, revision: index.revision, category, hosts });
}

if (import.meta.main) {
    require(process.argv.length === 4, "Expected evidence directory and index SHA-256");
    assemble(process.argv[2], process.argv[3]);
}

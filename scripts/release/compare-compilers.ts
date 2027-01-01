import { execFileSync } from "node:child_process";
import { constants, copyFileSync, cpSync, mkdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { measuredCommand } from "../../benchmarks/src/shared/process_memory.ts";
import { compare, copyTree, fileInventorySha256, inventory, prepareFixtures, replay, save } from "./corpus.ts";
import { ROOT, equal, hex, lines, readFields, readJson, require, requireCandidate, sha, shaBytes, windows, type Host } from "./evidence.ts";

const suffix = windows ? ".exe" : "";
const lanes = ["rust", "candidate"] as const;

export function retainCompiler(source: string, destination: string, expected: string) {
    require(sha(source) === expected, "Compiler changed during qualification");
    copyFileSync(source, destination, constants.COPYFILE_EXCL);
    require(sha(destination) === expected, "Retained compiler digest mismatch");
}

export function retainEmittedC(lane: string, evidence: string, step: string, exit: number | null) {
    const source = join(lane, "outputs", step);
    const receipt = join(evidence, "corpus", step);
    const expected = readJson(join(receipt, "files.json"));
    const destination = join(receipt, "emitted");
    require(exit !== null && (Object.keys(expected).length > 0) === (exit === 0) && equal(inventory(source), expected),
        step + ": emitted C differs from recorded inventory");
    if (exit !== 0) return;
    copyTree(source, destination);
    require(equal(inventory(destination), expected), step + ": retained C differs from recorded inventory");
}

export const cache = { ZEO_CACHE_MAX_BYTES: "2147483648", ZEO_CACHE_MAX_ENTRIES: "65536" };

export function buildArgs(packages: string) {
    return ["build", "compiler/package.toml", "--target", "zeo-dev", "--locked",
        "--package-cache", packages, "--profile", "iteration", "--runtime-checks", "on", "--float-mode",
        "strict", "--linker", "system", "--timings", "--cache-dir"];
}

export async function measureBuilds(compiler: string, directory: string, source: string, packages: string,
    input: string, evidence: string, identity: () => string) {
    mkdirSync(directory);
    const image = join(directory, "zeo-dev" + suffix);
    const argv = [compiler, ...buildArgs(packages), join(directory, "cache"), "-o", image];
    for (const phase of ["clean", "warm"]) {
        require(identity() === input, "Inputs changed before " + phase);
        console.log(directory, phase);
        const result = await measuredCommand(argv, source, 2400);
        const record = { compiler_sha256: sha(compiler), input_sha256: input, argv, exit: result.exit,
            stdout: result.stdout, stderr: result.stderr, elapsed_seconds: result.seconds, peak_kib: result.peak_kib,
            image_sha256: result.exit === 0 ? sha(image) : null, bytes: result.exit === 0 ? statSync(image).size : 0 };
        save(join(evidence, phase + ".json"), record);
        require(record.exit === 0 && record.bytes > 0 && record.peak_kib > 0 && record.elapsed_seconds > 0,
            "Incomplete " + phase + " build: " + evidence);
    }
}

async function main() {
    require(process.argv.length === 4, "Expected replay directory and fresh output directory");
    const prefix = resolve(process.argv[2], "active");
    const output = resolve(process.argv[3]);
    const payload = join(prefix, "share/zeo");
    const receipt = readFields(join(payload, "receipt.txt"), true);
    const revision = execFileSync("git", ["rev-parse", "HEAD"], { cwd: ROOT, encoding: "utf8" }).trim();
    const os = windows ? "windows" : process.platform === "darwin" ? "macos" : process.platform;
    const host = (os + "-" + process.arch) as Host;
    require(hex(receipt.source_archive_sha256), "Invalid archive digest");
    requireCandidate(receipt, host, revision, receipt.source_archive_sha256);
    const compilers = { rust: join(ROOT, "target/release/zeo" + suffix), candidate: join(prefix, "bin/zeo-dev" + suffix) };
    const digests = { candidate: receipt.stage2_sha256, rust: sha(compilers.rust) };
    require(sha(compilers.candidate) === digests.candidate && digests.rust !== digests.candidate,
        "Expected installed Stage 2 and independent reference");
    mkdirSync(output);
    const evidence = join(output, "evidence");
    mkdirSync(evidence);
    const source = join(output, "source");
    const packages = join(output, "packages");
    cpSync(join(payload, "source"), source, { recursive: true });
    cpSync(join(payload, "packages"), packages, { recursive: true });
    const identity = () => shaBytes(fileInventorySha256(inventory(source)) + fileInventorySha256(inventory(packages)));
    const input = identity();
    const fixtures = join(output, "fixtures");
    const inputs = prepareFixtures(fixtures);
    Object.assign(process.env, cache);
    save(join(evidence, "inputs.json"), { revision, host, receipt, input, inputs, cache,
        rust_sha256: digests.rust, installer_receipt_sha256: sha(join(payload, "receipt.txt")) });
    const observations = [];
    for (const lane of lanes) {
        console.log(lane, "release corpus");
        const dir = join(evidence, lane);
        mkdirSync(dir);
        const result = await replay(compilers[lane], output, lane, fixtures, inputs, packages, 180);
        cpSync(join(output, lane, "evidence"), join(dir, "corpus"), { recursive: true });
        save(join(dir, "failures.json"), result[1]);
        require(!result[1].length && Object.keys(result[0]).length === 52, lane + ": incomplete release corpus");
        for (const [step, kind] of Object.entries(result[2])) {
            if (kind === "c") retainEmittedC(join(output, lane), dir, step, result[0][step].exit);
        }
        observations.push(result);
    }
    const [rust, candidate] = observations;
    require(equal(rust[2], candidate[2]), "Artifact kinds differ");
    const report = compare(rust[0], candidate[0], rust[2], true);
    save(join(evidence, "comparison.json"), report);
    for (const [name, fields] of Object.entries(report.mismatches)) {
        require(report.c_layout_differences.includes(name) && equal(fields, ["files"]),
            name + ": unexpected parity difference, see comparison.json");
    }
    for (const lane of lanes) {
        await measureBuilds(compilers[lane], join(output, lane + "-build"), source, packages, input, join(evidence, lane), identity);
        require(identity() === input, "Inputs changed during " + lane);
        retainCompiler(compilers[lane], join(evidence, lane, "compiler" + suffix), digests[lane]);
    }
    if (host === "macos-arm64" || host === "linux-arm64") {
        checkWarmObjects(readJson(join(evidence, "candidate", "warm.json")).stderr);
    }
    if (Object.keys(report.mismatches).length) console.warn("Independent review required", report);
}

export function checkWarmObjects(stderr: string) {
    const timings = lines(stderr).filter(line => line.startsWith("{")).map(line => JSON.parse(line))
        .filter(row => row.kind === "zeo.timings.v1");
    require(timings.length === 1 && timings[0].success === true, "Missing successful warm timings");
    const counts = timings[0].counts;
    require(Number.isSafeInteger(counts.c_units) && counts.c_units > 0
        && counts.objects_reused === counts.c_units && (counts.objects_compiled ?? 0) === 0,
        "Warm build did not reuse all generated objects");
}

if (import.meta.main) await main();

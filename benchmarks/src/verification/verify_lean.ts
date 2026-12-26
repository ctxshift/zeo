import { writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { prependPath, resolveLeanBin } from "../../../scripts/cli/lean.ts";
import { cli, command, digest, median, newDirectory, readJson, runCli } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { countOption, cpu, durationOption, host, repo, requireExit, textOption } from "../shared/specialty.ts";

const schema = "zeo.verify.timings.v1";
const profile = "iteration";
const phases = ["snapshot_copy", "installation_hash", "installation_revalidate", "support_compile",
    "generated_inputs", "source_proof", "translation_proof"] as const;
type Phase = typeof phases[number];
type Timing = { elapsed_ns: number; bytes: number; compiled: number; reused: number };
type Timings = Record<Phase, Timing>;

export function readTimings(stderr: string): Timings {
    const entries = new Map<string, Timing>();
    for (const line of stderr.split(/\r?\n/)) {
        if (!line.includes(`"${schema}"`)) continue;
        const { schema: kind, phase, elapsed_ns, bytes, compiled, reused } = JSON.parse(line);
        if (kind !== schema || !phases.some(name => name === phase) || entries.has(phase)
            || ![elapsed_ns, bytes, compiled, reused].every(value => Number.isSafeInteger(value) && value >= 0)) {
            throw Error(`Invalid verification timing: ${line}`);
        }
        entries.set(phase, { elapsed_ns, bytes, compiled, reused });
    }
    for (const phase of phases) {
        if (!entries.has(phase)) throw Error(`Missing verification timing for ${phase}`);
    }
    return Object.fromEntries(entries) as Timings;
}

type ProofInput = { filename: string; sha256: string };
type SourceInput = { logical: string; sha256: string };
type ExpectedProof = {
    leanVersion: string; leanExecutable: ProofInput; compilerSha256: string;
    source: SourceInput; lawsSha256: string; proofs: ProofInput[];
};
type ProofReport = {
    schema?: string; command?: string; state?: string; failure?: unknown;
    lean?: { version?: string; installation_files?: Record<string, string> };
    inputs?: {
        proofs?: ProofInput[]; effective_profile?: { name?: string; runtime_checks?: boolean };
        sources?: SourceInput[]; laws_sha256?: string; zeo_executable_sha256?: string;
    };
    theorem_axioms?: Record<string, string[]>;
    translation_theorem_axioms?: Record<string, string[]>;
};

export function requireProof(report: ProofReport, expected: ExpectedProof) {
    if (report.schema !== "zeo-verify-report-v2" || report.command !== "check" || report.state !== "verified"
        || report.failure !== null || report.lean?.version !== expected.leanVersion
        || report.lean.installation_files?.[`bin/${expected.leanExecutable.filename}`] !== expected.leanExecutable.sha256) {
        throw Error("Expected a verified check report from the pinned Lean executable");
    }
    const effective = report.inputs?.effective_profile;
    if (effective?.name !== profile || effective.runtime_checks !== true) {
        throw Error(`Expected a verified ${profile} check with runtime checks enabled`);
    }
    if (report.inputs?.zeo_executable_sha256 !== expected.compilerSha256) {
        throw Error("Verified report does not match the selected Zeo executable hash");
    }
    if (report.inputs?.laws_sha256 !== expected.lawsSha256) {
        throw Error("Verified report does not match the expected law set hash");
    }
    const sources = report.inputs?.sources;
    if (!Array.isArray(sources) || sources.length !== 1
        || sources[0]?.logical !== expected.source.logical || sources[0].sha256 !== expected.source.sha256) {
        throw Error("Verified report does not match the expected Zeo source hash");
    }
    const actual = report.inputs?.proofs;
    if (!Array.isArray(actual) || actual.length !== expected.proofs.length
        || !expected.proofs.every(proof => actual.some(entry => entry.filename === proof.filename && entry.sha256 === proof.sha256))) {
        throw Error("Verified report does not cover the expected proof files");
    }
    const source = report.theorem_axioms;
    if (!Array.isArray(source?.["ZeoProofs.law_arrival.hasInput"])
        || !Array.isArray(source["ZeoProofs.law_arrival.property"])
        || !Array.isArray(report.translation_theorem_axioms?.["ZeoEquivalenceProofs.f_0"])) {
        throw Error("Verified report is missing the expected source and translation theorem audits");
    }
}

function sampleEnvironment(binDir: string, temp: string): NodeJS.ProcessEnv {
    const env = prependPath(process.env, binDir, process.platform);
    const overrides = {
        TMPDIR: temp, TMP: temp, TEMP: temp, ZEO_VERIFY_TIMINGS: "1", ZEO_VERIFY_TIMEOUT_MS: "120000",
        ZEO_VERIFY_SEMANTICS: join(repo, "verification/lean"),
    };
    if (process.platform === "win32") {
        for (const key of Object.keys(env)) {
            if (Object.hasOwn(overrides, key.toUpperCase())) delete env[key];
        }
    }
    return { ...env, ...overrides };
}

type Sample = {
    compiler: string; pair: number; cache: "cold" | "warm"; command: string[];
    working_directory: string; temporary_directory: string;
    wall_seconds: number; exit: number | null; timings?: Timings;
};

await runCli(import.meta.main, async () => {
    const args = cli("src/verification/verify_lean.ts --rust PATH --self-hosted PATH --output DIR [--samples N] [--timeout SECONDS] [--notes TEXT]", {
        rust: textOption, "self-hosted": textOption, output: textOption,
        samples: countOption(1), timeout: durationOption(300), notes: textOption,
    });
    if (!args) return 0;
    const samples = Number(args.required("samples")), timeout = Number(args.required("timeout"));
    const compilers = ["rust", "self-hosted"].map(label => {
        const path = resolve(args.required(label));
        return { label, path, sha256: digest(path) };
    });
    if (compilers[0].sha256 === compilers[1].sha256) throw Error("Provide distinct Rust and self-hosted binaries");
    const lean = resolveLeanBin();
    const executable = { filename: basename(lean.leanPath), sha256: digest(lean.leanPath) };
    const fixture = join(repo, "examples/verified-occupancy");
    const input = "src/app/occupancy.zeo", laws = "laws.toml";
    const proofs = ["law-arrival.lean", "law-arrival.witness.lean"].map(filename => ({
        filename, sha256: digest(join(fixture, "proofs", filename)),
    }));
    const output = resolve(args.required("output"));
    newDirectory(output);
    const summary = join(output, "summary.json");
    const report = {
        schema: "zeo.verify-lean-benchmark.v1", host: host(), cpu: cpu(), notes: args.values.notes,
        compilers, lean: { path: lean.leanPath, version: lean.leanVersion, sha256: executable.sha256 },
        fixture: { source: input, source_sha256: digest(join(fixture, input)), laws, laws_sha256: digest(join(fixture, laws)), proofs },
        samples, profile, runtime_checks: "on", timeout_seconds: timeout, lean_timeout_ms: 120000,
        runs: [] as Sample[], medians: undefined as unknown, error: undefined as string | undefined,
    };
    try {
        for (let pair = 1; pair <= samples; pair++) {
            for (const { label, path, sha256 } of compilers) {
                const group = join(output, label, String(pair));
                const temp = join(group, "temp");
                newDirectory(temp);
                const env = sampleEnvironment(lean.binDir, temp);
                const expected = {
                    leanVersion: lean.leanVersion, leanExecutable: executable, compilerSha256: sha256,
                    source: { logical: basename(input), sha256: report.fixture.source_sha256 },
                    lawsSha256: report.fixture.laws_sha256, proofs,
                };
                for (const cache of ["cold", "warm"] as const) {
                    const logs = join(group, cache);
                    newDirectory(logs);
                    const proofOutput = join(logs, "proof");
                    const check = [path, "verify", "check", input, "--laws", laws, "--proofs", "proofs",
                        "--profile", report.profile, "--runtime-checks", report.runtime_checks, "-o", proofOutput];
                    if (label === "self-hosted") check.push("--lean", lean.leanPath);
                    console.log(`${label} pair ${pair}/${samples} ${cache}`);
                    const result = await command(check, timeout, env, undefined, { cwd: fixture, recordInterrupt: true });
                    writeFileSync(join(logs, "stdout.txt"), result.stdout);
                    writeFileSync(join(logs, "stderr.txt"), result.stderr);
                    const sample: Sample = { compiler: label, pair, cache, command: check, working_directory: fixture,
                        temporary_directory: temp, wall_seconds: result.seconds, exit: result.exit };
                    report.runs.push(sample);
                    requireExit(result, check);
                    requireProof(readJson<ProofReport>(join(proofOutput, "report.json")), expected);
                    sample.timings = readTimings(result.stderr);
                    const { compiled, reused } = sample.timings.support_compile;
                    if (compiled + reused === 0 || (cache === "cold" && reused > 0)) {
                        throw Error(`${label} ${cache} has unexpected Lean support counts: ${compiled} compiled, ${reused} reused`);
                    }
                    console.log(`  ${result.seconds.toFixed(3)} s, ${sample.timings.snapshot_copy.bytes} snapshot bytes, ${compiled} compiled, ${reused} reused`);
                }
            }
        }
        report.medians = Object.fromEntries(compilers.map(({ label }) => [label, Object.fromEntries(
            (["cold", "warm"] as const).map(cache => {
                const runs = report.runs.filter(run => run.compiler === label && run.cache === cache);
                return [cache, { wall_seconds: median(runs.map(run => run.wall_seconds)),
                    phase_ns: Object.fromEntries(phases.map(phase => [phase, median(runs.map(run => run.timings![phase].elapsed_ns))])) }];
            }),
        )]));
    } catch (error) {
        report.error = error instanceof Error ? error.message : String(error);
        console.error(`Benchmark failed. See ${summary}`);
    } finally {
        save(summary, report);
    }
    return Number(report.error !== undefined);
});

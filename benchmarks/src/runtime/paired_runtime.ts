import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, extname, join, resolve } from "node:path";
import { cli, command, digest, files, integer, median, readJson, relativePath, runCli, sha256, UsageError } from "../shared/harness.ts";
import { dumps } from "../shared/report_paths.ts";
import { observation, oracle, runtimeEnvironment } from "./runtime.ts";
import type { Fixture } from "../../fixtures/generators/source.ts";

const profiles = ["iteration", "shipping"] as const;
type Profile = typeof profiles[number];
type Pair = { order: Profile[] } & Partial<Record<Profile, number>>;

await runCli(import.meta.main, async () => {
    const args = cli("src/runtime/paired_runtime.ts --fixture PATH --iteration PATH --shipping PATH --rounds N --output PATH --notes TEXT [--variant N] [--pairs N]", {
        fixture: { type: "string" }, iteration: { type: "string" }, shipping: { type: "string" },
        rounds: { type: "string" }, variant: { type: "string", default: "0" }, pairs: { type: "string", default: "15" },
        output: { type: "string" }, notes: { type: "string" },
    });
    if (!args) return 0;
    const rounds = integer(args.required("rounds")), variant = integer(args.values.variant!), count = integer(args.values.pairs!);
    const output = resolve(args.required("output")), fixture = resolve(args.required("fixture")), notes = args.required("notes");
    const binaries = { iteration: resolve(args.required("iteration")), shipping: resolve(args.required("shipping")) };
    if (count < 1 || rounds < 1 || existsSync(output)) throw new UsageError("pairs and rounds must be positive and output must be new");
    const spec = readJson<Fixture>(join(fixture, "fixture.json"));
    const expected = oracle(spec, 7, rounds, variant);
    const sources = files(fixture).filter(path => extname(path) === ".zeo");
    const sourceBytes = sources.map(path => `${relativePath(fixture, path)} ${digest(path)}\n`).join("");
    const env = runtimeEnvironment(7, rounds, variant, expected);
    const pairs: Pair[] = [];
    const report = {
        measured_utc: new Date().toISOString().replace("Z", "+00:00"), notes, fixture,
        source_tree_sha256: sha256(sourceBytes), source_files: sources.length,
        binaries: Object.fromEntries(Object.entries(binaries).map(([name, path]) => [name, { path, sha256: digest(path) }])),
        rounds, variant, seed: 7, expected_checksum: expected, pairs,
    };
    for (let index = 0; index < count; index++) {
        const order = index % 2 === 0 ? [...profiles] : profiles.toReversed();
        const pair: Pair = { order };
        for (const name of order) {
            const result = await command([binaries[name]], Infinity, env);
            if (result.exit !== 42) throw new Error(`${name} run ${index} exited ${result.exit}: ${result.stderr}`);
            const value = observation(result.stdout);
            if (value.checksum !== expected) throw new Error(`${name} run ${index} failed checksum oracle`);
            pair[name] = value.runtime_seconds;
        }
        pairs.push(pair);
    }
    const medians = {
        iteration: median(pairs.map(pair => pair.iteration!))!,
        shipping: median(pairs.map(pair => pair.shipping!))!,
    };
    if (medians.shipping === 0) throw new Error("shipping median is zero");
    const ratio = medians.iteration / medians.shipping;
    mkdirSync(dirname(output), { recursive: true });
    writeFileSync(output, dumps({ ...report, median_seconds: medians, ratio }) + "\n", { flag: "wx" });
    console.log(spec.name, medians, "ratio", Number(ratio.toFixed(4)));
    return 0;
});

import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { platform, release, tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { checkImports, checkLaunch, compileModule, instantiate, invoke, readRequest } from "../../../tools/zeo-policy/zeo_policy.ts";

type Mode = "plain" | "policy";
const smallFiles = 128;
const smallBytes = 64;
const largeBytes = 8 << 20;

function sample(mode: Mode, guest: string, manifest: string, assets: string): Record<string, number> {
    const times: Record<string, number> = {};
    function time<T>(key: string, action: () => T): T {
        const start = process.hrtime.bigint();
        const result = action();
        times[key] = Number(process.hrtime.bigint() - start) / 1000;
        return result;
    }

    const request = mode === "policy" ? time("manifest_us", () => readRequest(manifest)) : undefined;
    const compiled = time("compile_us", () => compileModule(guest));
    if (request !== undefined) {
        time("imports_us", () => checkImports(compiled));
        time("launch_check_us", () => {
            checkLaunch(request, compiled, assets, "small");
            checkLaunch(request, compiled, assets, "large");
        });
    }
    const { instance, close } = time("instantiate_us", () => instantiate(compiled, assets));
    try {
        times.startup_us = Object.values(times).reduce((sum, elapsed) => sum + elapsed, 0);
        for (const [entry, expected] of [["small", smallFiles * smallBytes], ["large", largeBytes]] as const) {
            if (invoke(instance, entry) !== expected) throw new Error(`${entry}: warmup byte count mismatch`);
            const start = process.hrtime.bigint();
            const count = invoke(instance, entry);
            const nanoseconds = Number(process.hrtime.bigint() - start);
            if (count !== expected) throw new Error(`${entry}: expected ${expected} bytes, got ${count}`);
            if (entry === "small") {
                times.small_us_per_file = nanoseconds / 1000 / smallFiles;
            } else {
                times.bulk_MiB_s = (largeBytes / (1 << 20)) / (nanoseconds / 1e9);
            }
        }
        return times;
    } finally {
        close();
    }
}

function main(): void {
    const { positionals, values } = parseArgs({
        allowPositionals: true,
        options: { pairs: { type: "string", default: "40" }, help: { type: "boolean", short: "h" } },
    });
    const usage = "Usage: node benchmarks/src/runtime/policy_io.ts <guest.wasm> <output.json> [--pairs <count>]";
    if (values.help) {
        console.log(usage);
        return;
    }
    if (positionals.length !== 2) throw new Error(usage);
    const pairs = Number(values.pairs);
    if (!Number.isSafeInteger(pairs) || pairs < 2 || pairs % 2) throw new Error("--pairs must be a positive even count");

    const [guest, output] = positionals;
    const contents = readFileSync(guest);
    const samples: Record<Mode, ReturnType<typeof sample>>[] = [];
    const root = mkdtempSync(join(tmpdir(), "zeo-policy-io-"));
    try {
        const assets = join(root, "assets");
        const manifest = join(root, "policy.toml");
        mkdirSync(assets);
        const small = Buffer.alloc(smallBytes, "x");
        for (let index = 0; index < smallFiles; index++) {
            writeFileSync(join(assets, "s" + String(index).padStart(3, "0")), small);
        }
        writeFileSync(join(assets, "bulk"), Buffer.alloc(largeBytes, "x"));
        writeFileSync(manifest, 'assets = "required"');

        for (let pair = -2; pair < pairs; pair++) {
            const row = pair % 2 === 0
                ? { plain: sample("plain", guest, manifest, assets), policy: sample("policy", guest, manifest, assets) }
                : { policy: sample("policy", guest, manifest, assets), plain: sample("plain", guest, manifest, assets) };
            if (pair >= 0) samples.push(row);
        }
    } finally {
        rmSync(root, { force: true, recursive: true });
    }

    const report = {
        host: platform(),
        kernel: release(),
        node: process.versions.node,
        v8: process.versions.v8,
        bytes: contents.length,
        sha256: createHash("sha256").update(contents).digest("hex"),
        samples,
    };
    writeFileSync(output, JSON.stringify(report, null, 2) + "\n", { flag: "wx" });
    for (const mode of ["plain", "policy"] as const) {
        const medians = Object.fromEntries(Object.keys(samples[0][mode]).map(key => {
            const sorted = samples.map(row => row[mode][key]).sort((left, right) => left - right);
            const midpoint = pairs / 2;
            return [key, Number(((sorted[midpoint - 1] + sorted[midpoint]) / 2).toFixed(2))];
        }));
        console.log(mode, medians);
    }
}

try {
    main();
} catch (error) {
    console.error((error as Error).message);
    process.exitCode = 1;
}

import { mkdirSync, mkdtempSync, readFileSync, statSync, realpathSync } from "node:fs";
import { machine } from "node:os";
import { join, resolve } from "node:path";
import { cli, digest, median, newDirectory, runCli } from "../shared/harness.ts";
import { save } from "../shared/report_paths.ts";
import { checked, choiceOption, countOption, exeSuffix, host, option, textOption, writeText } from "../shared/specialty.ts";
import { fixtureRoot } from "../shared/paths.ts";

const source = join(fixtureRoot, "optimizer-loop.zeo");

const nativeDriver = String.raw`
#ifndef _WIN32
#define _POSIX_C_SOURCE 200809L
#endif
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#ifdef _WIN32
#include <windows.h>
#else
#include <time.h>
#endif

extern uint32_t mix(uint32_t rounds, uint32_t seed);

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    uint32_t rounds = (uint32_t)strtoul(argv[1], NULL, 10);
    uint32_t seed = (uint32_t)strtoul(argv[2], NULL, 10);
#ifdef _WIN32
    LARGE_INTEGER frequency, start, end;
    if (!QueryPerformanceFrequency(&frequency) || !QueryPerformanceCounter(&start)) return 3;
    uint32_t actual = mix(rounds, seed);
    if (!QueryPerformanceCounter(&end)) return 3;
    double elapsed = (double)(end.QuadPart - start.QuadPart) * 1e9 / (double)frequency.QuadPart;
#else
    struct timespec start, end;
    if (clock_gettime(CLOCK_MONOTONIC, &start)) return 3;
    uint32_t actual = mix(rounds, seed);
    if (clock_gettime(CLOCK_MONOTONIC, &end)) return 3;
    double elapsed = (double)(end.tv_sec - start.tv_sec) * 1e9 + (double)(end.tv_nsec - start.tv_nsec);
#endif
    printf("%" PRIu32 " %.9f\n", actual, elapsed);
    return 0;
}
`;

export function reference(rounds: number, seed: number): number {
    let left = seed;
    let right = 123456789;
    for (let i = 0; i < rounds; i++) {
        if (left < right) left = (left + right) >>> 0;
        else right = (right + left) >>> 0;
        left = (left + i) >>> 0;
    }
    return (left + right) >>> 0;
}

function wasmCodeBytes(bytes: Uint8Array, path: string): number {
    // The core module is validated before reading section IDs and ULEB lengths.
    let offset = 8;
    while (offset < bytes.length) {
        const section = bytes[offset++];
        let length = 0;
        for (let shift = 0; ; shift += 7) {
            const byte = bytes[offset++];
            length += (byte & 127) * 2 ** shift;
            if (byte < 128) break;
        }
        if (section === 10) return length;
        offset += length;
    }
    throw new Error(`missing Wasm code section: ${path}`);
}

type Measure = (rounds: number, seed: number) => [number, number] | Promise<[number, number]>;

await runCli(import.meta.main, async () => {
    const args = cli("src/interop/optimizer_quality.ts --compiler PATH [--clang PATH] [--wasm-clang PATH] [--wasm-opt PATH] [--goal speed|size] [--output DIR] [--samples N]", {
        compiler: textOption, clang: option(process.env.CLANG || "clang"), "wasm-clang": textOption,
        "wasm-opt": option(process.env.WASM_OPT || "wasm-opt"), goal: choiceOption(["speed", "size"], "speed"), output: textOption, samples: countOption(20),
    });
    if (!args) return 0;
    const goal = args.required("goal");
    const samples = Number(args.required("samples"));
    const compiler = realpathSync(args.required("compiler"));
    const clang = args.required("clang");
    const wasmClang = args.values["wasm-clang"] ?? (process.env.WASM_CLANG || clang);
    const wasmOpt = args.required("wasm-opt");
    const level = goal === "speed" ? "-O3" : "-Oz";
    const parent = resolve("build/optimizer");
    let out: string;
    if (args.values.output !== undefined) {
        out = resolve(args.values.output);
        newDirectory(out);
    } else {
        mkdirSync(parent, { recursive: true });
        out = mkdtempSync(join(parent, goal + "-"));
    }

    const generated = join(out, "kernel.c");
    const driver = join(out, "driver.c");
    const object = join(out, "kernel.o");
    const native = join(out, "kernel" + exeSuffix);
    const llvm = join(out, "llvm.wasm");
    const direct = join(out, "direct.wasm");
    await checked([compiler, "emit-c", source, "-o", generated, "--profile", "shipping", "--runtime-checks", "on"]);
    writeText(driver, nativeDriver);
    const clangEnvironment = { ...process.env, TMPDIR: out, TEMP: out, TMP: out };
    // emit-c supplies its own main. Rename it in the kernel object so the
    // executable enters the driver while leaving the emitted C intact for Wasm.
    await checked([clang, "-std=c17", level, "-Dmain=zeo_optimizer_fixture_main", "-c", generated, "-o", object],
        { env: clangEnvironment });
    await checked([clang, "-std=c17", level, object, driver, "-o", native], { env: clangEnvironment });
    await checked([wasmClang, "--target=wasm32-unknown-unknown", "-ffreestanding", "-std=c17", level,
        "-nostdlib", "-Wl,--no-entry", "-Wl,--export=mix", generated, "-o", llvm], { env: clangEnvironment });
    await checked([compiler, "build", source, "--kind", "shared-library", "--profile", "shipping",
        "--runtime-checks", "on", "--platform", "wasm32-freestanding", "--backend", "direct-wasm", "-o", direct]);
    const modules = new Map([["llvm", llvm], ["direct", direct]]);
    for (const [name, path] of [...modules]) {
        const optimized = join(out, `${name}-opt.wasm`);
        await checked([wasmOpt, level, path, "-o", optimized]);
        modules.set(name + "+opt", optimized);
    }

    const calls = new Map<string, Measure>();
    calls.set("native", async (rounds, seed) => {
        const { stdout } = await checked([native, String(rounds), String(seed)]);
        const match = /^(\d+) (\d+(?:\.\d+)?)$/.exec(stdout.trim());
        if (!match) throw new Error(`unexpected native timing output: ${stdout}`);
        return [Number(match[1]), Number(match[2])];
    });
    const codeBytes = new Map<string, number>();
    for (const [name, path] of modules) {
        const bytes = readFileSync(path);
        const { exports } = new WebAssembly.Instance(new WebAssembly.Module(bytes));
        const mix = exports.mix as (rounds: number, seed: number) => number;
        codeBytes.set(name, wasmCodeBytes(bytes, path));
        calls.set(name, (rounds, seed) => {
            const start = process.hrtime.bigint();
            const actual = mix(rounds, seed) >>> 0;
            return [actual, Number(process.hrtime.bigint() - start)];
        });
    }

    const rounds = 1_000_000;
    const seeds = [0, 41, 0x80000001, 0xffffffff];
    const expected = new Map(seeds.map(seed => [seed, reference(rounds, seed)]));
    const names = [...calls.keys()];
    const timings = Object.fromEntries(names.map(name => [name, [] as number[]]));
    for (let sample = -1; sample < samples; sample++) {
        const offset = (sample + names.length) % names.length;
        const seed = seeds[(sample + seeds.length) % seeds.length];
        for (const name of [...names.slice(offset), ...names.slice(0, offset)]) {
            const [actual, elapsed] = await calls.get(name)!(rounds, seed);
            if (actual !== expected.get(seed)) {
                throw new Error(`${name}: seed ${seed}: expected ${expected.get(seed)}, got ${actual}`);
            }
            if (sample >= 0) timings[name].push(elapsed / rounds);
        }
    }
    const results = Object.fromEntries([["native", native], ...modules].map(([name, path]) => [name, {
        artifact_bytes: statSync(path).size, artifact_sha256: digest(path),
        ns_per_iteration: timings[name], median_ns: median(timings[name])!,
        wasm_code_bytes: codeBytes.get(name),
    }]));
    const version = async (path: string) => (await checked([path, "--version"])).stdout.trim();
    const reportPath = join(out, "report.json");
    save(reportPath, {
        platform: host(), machine: machine(), goal, rounds, seeds, source_sha256: digest(source),
        zeo: await version(compiler), zeo_sha256: digest(compiler), clang: (await version(clang)).split(/\r?\n/)[0],
        wasm_clang: (await version(wasmClang)).split(/\r?\n/)[0], wasm_opt: await version(wasmOpt),
        wasm_runtime: "node " + process.version, results,
    });
    for (const [name, row] of Object.entries(results)) {
        console.log(`${name.padEnd(12)} ${row.median_ns.toFixed(3)} ns/iteration  ${row.artifact_bytes} bytes`);
    }
    console.log(reportPath);
    return 0;
});

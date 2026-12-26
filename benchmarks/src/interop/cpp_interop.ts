import { statSync, writeFileSync } from "node:fs";
import { machine } from "node:os";
import { join, resolve } from "node:path";
import { cli, command, digest, files, median, newDirectory, relativePath, runCli } from "../shared/harness.ts";
import { measuredCommand } from "../shared/process_memory.ts";
import { save } from "../shared/report_paths.ts";
import { countOption, exeSuffix, host, outputOptions, requireExit, timings, windows, writeText } from "../shared/specialty.ts";

const variants = ["generated", "handwritten"] as const;
type Variant = typeof variants[number];

function fixture(root: string, variant: Variant, calls: number) {
    writeText(join(root, "package.toml"), "manifest-version = 1\n[package]\nname = 'cpp-bench'\nversion = '0.1.0'\n"
        + "source-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\nsources = ['src/native/helper.cpp']\n"
        + "[targets.app]\nkind = 'executable'\nroot-module = 'app'\n");
    writeText(join(root, "src/native/math.hpp"), "namespace demo { inline int next(int value) noexcept { return value + 1; } }\n");
    const helper = `#include "math.hpp"
#include <cstdlib>
#include <new>
static int allocations = 0;
void* operator new(std::size_t size) { ++allocations; if (void* p = std::malloc(size)) return p; throw std::bad_alloc(); }
void operator delete(void* p) noexcept { std::free(p); }
extern "C" int allocation_count() { return allocations; }
`;
    writeText(join(root, "src/native/helper.cpp"), helper + (variant === "handwritten"
        ? 'extern "C" int next(int value) noexcept { return demo::next(value); }\n' : ""));
    const prefix = variant === "generated" ? 'cpp import api from "math.hpp" { demo::next; }\n' : "extern C fn next(value: i32) -> i32;\n";
    const call = variant === "generated" ? "api.next(value)" : "next(value)";
    const zeo = (edited: boolean) => prefix + `extern C fn allocation_count() -> i32;
fn main() -> i32 { unsafe {
    const before = allocation_count();
    var value: i32 = 0;
    while value < ${calls} { value = ${call}; }
    ${edited ? "const result = value;\n    " : ""}const after = allocation_count();
    if ${edited ? "result" : "value"} != ${calls} || before != after { return 1; }
    return 0;
} }
`;
    writeText(join(root, "src/app/main.zeo"), zeo(false));
    return zeo;
}

const hasMemoryTool = windows || (process.platform === "linux" && statSync("/usr/bin/time", { throwIfNoEntry: false })?.isFile());

async function capture(args: string[], path: string) {
    const measured = hasMemoryTool ? await measuredCommand(args, undefined, 120) : { ...await command(args, 120), peak_kib: null };
    writeFileSync(path + ".out", measured.stdout);
    writeFileSync(path + ".err", measured.stderr);
    if (measured.launch_error || measured.timeout) requireExit(measured, args);
    return { command: args, seconds: measured.seconds, exit: measured.exit,
        peak_rss_kib: measured.peak_kib, stderr: measured.stderr.slice(-4000), timings: timings(measured.stderr) };
}

await runCli(import.meta.main, async () => {
    const args = cli("src/interop/cpp_interop.ts --compiler PATH --output DIR --notes TEXT [--samples N] [--calls N]", {
        ...outputOptions, samples: countOption(3), calls: countOption(20_000_000, 1, 0x7fffffff),
    });
    if (!args) return 0;
    const compiler = resolve(args.required("compiler")), output = resolve(args.required("output")), notes = args.required("notes");
    const samples = Number(args.required("samples")), calls = Number(args.required("calls"));
    newDirectory(output);
    const records = [];
    for (let sample = 0; sample < samples; sample++) {
        for (const variant of sample % 2 === 0 ? variants : variants.toReversed()) {
            const root = join(output, `${variant}-${sample}`);
            const zeo = fixture(root, variant, calls);
            const hashes = Object.fromEntries(files(root).map(path => [relativePath(root, path), digest(path)]));
            const exe = join(root, "app" + exeSuffix), manifest = join(root, "package.toml"), source = join(root, "src/app/main.zeo");
            const build = [compiler, "build", manifest, "-o", exe, "--profile", "shipping", "--timings"];
            async function checkedBuild(phase: string) {
                const result = await capture(build, join(root, phase));
                if (result.exit !== 0) throw new Error(`${variant} ${phase}: ${result.stderr}`);
                return result;
            }
            const cold = await checkedBuild("cold"), warm = await checkedBuild("warm");
            writeFileSync(source, zeo(true));
            const edit = await checkedBuild("edit");
            const runs = [];
            for (let index = 0; index < 5; index++) runs.push(await capture([exe], join(root, `runtime-${index}`)));
            const failed = runs.find(row => row.exit !== 0);
            if (failed) throw new Error(`${variant} runtime oracle exited ${failed.exit}: ${failed.stderr}`);
            const runtime = { seconds: median(runs.map(row => row.seconds)), exit: 0 };
            writeFileSync(source, zeo(true).replace("demo::next", "demo::missing"));
            const diagnostic = variant === "generated" ? await capture([compiler, "check", manifest, "--timings"], join(root, "diagnostic")) : null;
            if (diagnostic && (diagnostic.exit === null || diagnostic.exit <= 0)) {
                throw new Error(`invalid C++ selection did not produce a compiler diagnostic: ${diagnostic.stderr}`);
            }
            const counts = edit.timings?.counts;
            if (counts?.cpp_source_objects_compiled || counts?.cpp_adapter_objects_compiled) {
                throw new Error("private Zeo edit launched C++ compilation");
            }
            records.push({ variant, sample, source_sha256: hashes, cold, warm, edit, runtime_runs: runs, runtime, diagnostic });
        }
    }
    const medians = Object.fromEntries(variants.map(variant => [
        variant, Object.fromEntries((["cold", "warm", "edit", "runtime", "diagnostic"] as const)
            .filter(phase => phase !== "diagnostic" || variant === "generated")
            .map(phase => [phase, median(records.filter(row => row.variant === variant).map(row => row[phase]!.seconds!))])),
    ]));
    save(join(output, "report.json"), {
        schema: 1, host: host(), machine: machine(), compiler, compiler_sha256: digest(compiler), notes, calls,
        method: "cold is an empty Zeo cache with warm OS cache; each build starts a new compiler process; runtime includes process launch; operating-system peak RSS when available; variants alternate order",
        cxx: process.env.CXX ?? (windows ? "cl" : "c++"), libclang_path: process.env.LIBCLANG_PATH ?? null, records, medians,
    });
    console.log(JSON.stringify(medians, null, 2));
    return 0;
});

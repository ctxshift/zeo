import { copyFileSync, existsSync, linkSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { cli, command, digest, integer, median, newDirectory, runCli, UsageError } from "../shared/harness.ts";
import type { CommandResult } from "../shared/harness.ts";
import { runtimeDirectory, stageRuntimeRoot } from "../shared/runtime_inputs.ts";

export const phases = ["special_cases", "decode", "product", "accumulate", "leading_bit", "round"];
const windowsGuard = /^#if !defined\(_WIN32\)\r?\n#error C target OS disagrees with the selected Zeo target\r?\n#endif\r?\n/m;
const darwinGuard = /^#if !defined\(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__\)\r?\n#error C target OS disagrees with the selected Zeo target\r?\n#endif\r?\n/m;
const arm64Guard = /^#if \(defined\(_M_ARM64EC\) \|\| defined\(__arm64ec__\)\) \|\| !\(defined\(__aarch64__\) \|\| defined\(_M_ARM64\)\)\r?\n#error C target architecture disagrees with the selected Zeo target\r?\n#endif\r?\n/m;
const definition = /^#line [^\r\n]+\r?\n[a-z_][^\r\n]+?\b(zeo_fn_\w+)\([^\r\n]*\) \{\r?\n/gm;

export function units(source: string, split: boolean, posix: boolean) {
    const functions = [...source.matchAll(definition)];
    const first = functions[0]?.index;
    if (first === undefined || !functions.some(match => match[1].endsWith("_wasm_fma_bits"))) {
        throw new Error("expected a generated Wasm FMA translation unit with debug mappings");
    }
    let preamble = source.slice(0, first);
    if (!preamble.trimEnd().endsWith("#endif")) throw new Error("expected a generated C preamble");
    if (posix) {
        if (!windowsGuard.test(preamble)) throw new Error("expected a Windows-generated target guard");
        preamble = preamble.replace(windowsGuard, "");
    }
    if (!split) return new Map([["grouped", preamble + source.slice(first)]]);

    const parts = new Map<string, string>();
    for (const [index, match] of functions.entries()) {
        const phase = phases.find(name => match[1].endsWith(`_wasm_fma_${name}`)) ?? "main";
        parts.set(phase, (parts.get(phase) ?? "") + source.slice(match.index, functions[index + 1]?.index));
    }
    if (parts.size !== phases.length + 1) throw new Error("expected every FMA phase and the remaining functions");
    return new Map([...parts].map(([name, body]) => [name, preamble + body]));
}

export function nativeJobUnits(source: string, platform: NodeJS.Platform, architecture: string) {
    if (platform === "darwin" && architecture === "arm64") {
        const first = source.search(definition);
        const preamble = source.slice(0, first < 0 ? 0 : first);
        if (!darwinGuard.test(preamble) || !arm64Guard.test(preamble)) {
            throw new UsageError("Darwin arm64 requires a native macOS arm64 Wasm FMA capture");
        }
        return units(source, true, false);
    }
    return units(source, true, platform !== "win32");
}

function saveRun(directory: string, name: string, result: CommandResult) {
    writeFileSync(join(directory, `${name}.json`), JSON.stringify(result, null, 2) + "\n");
    if (result.exit !== 0) throw new Error(`${name} failed. See ${join(directory, `${name}.json`)}`);
}

function includes(tool: string, root: string) {
    return ["compiler/src/native", runtimeDirectory(root)].map(path => `${tool === "msvc" ? "/I" : "-I"}${join(root, path)}`);
}

function compileArgs(tool: string, flags: string[], source: string, output: string, root: string) {
    if (tool === "msvc") return ["cl.exe", "/nologo", "/std:c17", "/utf-8", "/fp:strict", ...flags,
        ...includes(tool, root), "/c", source, `/Fo${output}`];
    return [tool, "-std=c17", "-Wno-parentheses-equality", "-fno-fast-math", ...flags, ...includes(tool, root), "-c", source, "-o", output];
}

async function measure(out: string, tool: string, root: string, samples: number, timeout: number, baseline?: string, candidate?: string) {
    if (!["msvc", "gcc", "clang"].includes(tool)) throw new UsageError("--tool must be msvc, gcc, or clang");
    if (!baseline && !candidate) throw new UsageError("supply --baseline, --candidate, or both");
    const sources = new Map<string, string[]>();
    for (const [label, path] of [["baseline", baseline], ["candidate", candidate]]) {
        if (!path) continue;
        const source = readFileSync(resolve(path), "utf8");
        for (const layout of label === "candidate" ? ["grouped", "split"] : ["grouped"]) {
            const variant = `${label}-${layout}`;
            const files = [];
            for (const [name, text] of units(source, layout === "split", tool !== "msvc")) {
                const file = join(out, `${variant}-${name}.c`);
                writeFileSync(file, text);
                files.push(file);
            }
            sources.set(variant, files);
        }
    }
    const options = tool === "msvc" ? ["/Od", "/O2"] : ["-O0", "-O1", "-O2"];
    const records = [];
    for (let sample = 0; sample < samples; sample++) {
        const variants = [...sources];
        if (sample % 2) variants.reverse();
        for (const [index, [variant, files]] of variants.entries()) {
            const optimizations = (sample + index) % 2 ? [...options].reverse() : options;
            for (const optimization of optimizations) {
                const tag = `${sample + 1}-${variant}-${optimization.slice(1)}`;
                const compiled = [];
                for (const [index, source] of files.entries()) {
                    const output = join(out, `${tag}-${index}.obj`);
                    const flags = tool === "msvc" ? ["/Bt+", optimization] : [optimization];
                    const args = compileArgs(tool, flags, source, output, root);
                    const result = await command(args, timeout);
                    saveRun(out, `${tag}-${index}`, { ...result, command: args });
                    compiled.push({ source: basename(source), sha256: digest(source), objectBytes: statSync(output).size, seconds: result.seconds });
                }
                const seconds = compiled.reduce((total, unit) => total + unit.seconds, 0);
                records.push({ sample: sample + 1, variant, optimization, seconds, units: compiled });
                console.log(`${tag}: ${seconds.toFixed(3)}s (${compiled.length} sequential compiler invocations)`);
            }
        }
    }
    const summary = [...sources.keys()].flatMap(variant => options.map(optimization => ({ variant, optimization,
        medianSeconds: median(records.filter(record => record.variant === variant && record.optimization === optimization).map(record => record.seconds)),
    })));
    writeFileSync(join(out, "report.json"), JSON.stringify({ tool, summary, records }, null, 2) + "\n");
}

function stageInputs(stage: string) {
    return readdirSync(stage).filter(name => /^\d+\.obj$|^library-.*\.lib$/.test(name)).sort();
}

async function captureNativeInputs(args: string[], directory: string, timeout: number, cwd: string) {
    const inputs = join(directory, "inputs");
    mkdirSync(inputs);
    let captured: string[] | undefined;
    let failure: unknown;
    // As soon as linking starts, the objects are complete and the driver still owns its stage.
    const timer = setInterval(() => {
        if (captured || failure) return;
        try {
            const stage = readdirSync(directory).find(name => name.startsWith(".zeo-build-") && existsSync(join(directory, name, "image.exe")));
            if (!stage) return;
            const path = join(directory, stage);
            const names = stageInputs(path);
            if (!names.some(name => name.endsWith(".obj"))) throw new Error("native stage contains no objects");
            for (const name of names) linkSync(join(path, name), join(inputs, name));
            captured = names;
        } catch (error) {
            failure = error;
        }
    }, 20);
    try {
        const result = await command(args, timeout, undefined, undefined, { cwd });
        saveRun(directory, "seed-build", { ...result, command: args });
        if (failure) throw failure;
        if (!captured) throw new Error("missed the native link stage while capturing its inputs");
        return captured;
    } finally {
        clearInterval(timer);
    }
}

async function capture(out: string, seed: string, root: string, packages: string, timeout: number) {
    const cache = join(out, "cache");
    const runtimeRoot = stageRuntimeRoot(join(out, "runtime-inputs"), root);
    const args = [seed, "build", "compiler/package.toml", "--target", "zeo-dev", "--locked", "--profile", "debug",
        "--runtime-checks", "on", "--float-mode", "strict", "--linker", "system", "--package-cache", packages,
        "--runtime-root", runtimeRoot, "--cache-dir", cache, "--timings", "--explain", "-o", join(out, "zeo-dev.exe")];
    const inputs = await captureNativeInputs(args, out, timeout, root);
    const generated = join(cache, "generated");
    const matches = readdirSync(generated).filter(name => {
        if (!name.endsWith(".c")) return false;
        return [...readFileSync(join(generated, name), "utf8").matchAll(definition)]
            .some(match => match[1].endsWith("_wasm_fma_bits"));
    });
    if (matches.length !== 1) throw new Error(`expected one cached FMA translation unit, found ${matches.length}`);
    const source = join(out, "fma.c");
    copyFileSync(join(generated, matches[0]), source);
    const symbol = [...readFileSync(source, "utf8").matchAll(definition)].find(match => match[1].endsWith("_wasm_fma_bits"))![1];
    const objects = inputs.filter(name => name.endsWith(".obj") && readFileSync(join(out, "inputs", name)).includes(symbol));
    if (objects.length !== 1) throw new Error(`expected one FMA object, found ${objects.length}`);
    writeFileSync(join(out, "capture.json"), JSON.stringify({ inputs, fmaObject: objects[0], sourceSha256: digest(source), seedSha256: digest(seed) }, null, 2) + "\n");
}

async function relink(out: string, input: string, root: string, timeout: number) {
    const source = join(input, "fma.c");
    const captured = JSON.parse(readFileSync(join(input, "capture.json"), "utf8"));
    const directory = join(input, "inputs");
    const inputs = stageInputs(directory);
    if (JSON.stringify(captured.inputs) !== JSON.stringify(inputs) || !inputs.includes(captured.fmaObject) || captured.sourceSha256 !== digest(source)) {
        throw new Error("captured native inputs do not match capture.json");
    }
    for (const optimization of ["Od", "O2"]) {
        const object = join(out, `fma-${optimization}.obj`);
        const compile = compileArgs("msvc", ["/Z7", `/${optimization}`], source, object, root);
        saveRun(out, `compile-${optimization}`, { ...await command(compile, timeout), command: compile });
        const executable = join(out, `zeo-${optimization}.exe`);
        const pdb = join(out, `zeo-${optimization}.pdb`);
        const flags = ["/NOLOGO", "/MACHINE:X64", "/INCREMENTAL:NO", "/STACK:8388608", "/Brepro", "/DEBUG",
            `/PDB:${pdb}`, `/OUT:${executable}`, "ws2_32.lib", "delayimp.lib", "/DELAYLOAD:ws2_32.dll", "/IGNORE:4199"];
        const objects = inputs.map(name => name === captured.fmaObject ? object : join(directory, name));
        const response = join(out, `link-${optimization}.rsp`);
        writeFileSync(response, [...flags, ...objects].map(value => `"${value}"`).join("\r\n") + "\r\n");
        const link = ["link.exe", `@${response}`];
        saveRun(out, `link-${optimization}`, { ...await command(link, timeout), command: link });
        saveRun(out, `identity-${optimization}`, await command([executable, "--build-info"], timeout));
        console.log(`${optimization}: ${digest(executable)}`);
    }
}

await runCli(import.meta.main, async () => {
    const action = process.argv[2];
    const common = { output: { type: "string" }, source: { type: "string", default: "." }, timeout: { type: "string" } } as const;
    const commands = {
        capture: { ...common, seed: { type: "string" }, "package-cache": { type: "string" } },
        measure: { ...common, baseline: { type: "string" }, candidate: { type: "string" }, tool: { type: "string" }, samples: { type: "string", default: "3" } },
        relink: { ...common, capture: { type: "string" } },
    } as const;
    if (action === "--help" || action === "-h") {
        console.log("Usage: fma_units.ts capture|measure|relink --help");
        return 0;
    }
    if (!action || !Object.hasOwn(commands, action)) throw new UsageError("expected capture, measure, or relink");
    const mode = action as keyof typeof commands;
    const args = cli(`src/self-host/fma_units.ts ${mode} ${Object.keys(commands[mode]).map(key => `--${key} VALUE`).join(" ")}`, commands[mode], false, process.argv.slice(3));
    if (!args) return 0;
    if (mode !== "measure" && (process.platform !== "win32" || process.arch !== "x64")) {
        throw new UsageError("capture and relink require Windows x64 and MSVC");
    }
    const root = resolve(args.required("source"));
    const out = resolve(args.required("output"));
    const timeout = integer(args.values.timeout ?? (mode === "capture" ? "1800" : "600"));
    if (timeout < 1) throw new UsageError("--timeout must be positive");
    newDirectory(out);
    if (mode === "capture") await capture(out, resolve(args.required("seed")), root, resolve(args.required("package-cache")), timeout);
    if (mode === "measure") {
        const samples = integer(args.required("samples"));
        if (samples < 1) throw new UsageError("--samples must be positive");
        await measure(out, args.required("tool"), root, samples, timeout, args.values.baseline, args.values.candidate);
    }
    if (mode === "relink") await relink(out, resolve(args.required("capture")), root, timeout);
    return 0;
});

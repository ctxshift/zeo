import { copyFileSync, cpSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { cli, runCli } from "../shared/harness.ts";
import { countOption, writeText } from "../shared/specialty.ts";
import { basicOptions, componentBenchmark, config, measureArtifact, names, replaceOnce, run, validate } from "./wasi_bench.ts";
import type { Sample, Toolchain } from "./wasi_bench.ts";
import { fixtureRoot } from "../shared/paths.ts";

const fixture = join(fixtureRoot, "wasi-custom");
const world = "demo:answer/app@0.1.0";

function sourceProject(directory: string): void {
    for (const [relative, file] of [["src/app", "main.zeo"], ["wit", "api.wit"]]) {
        const target = join(directory, relative);
        mkdirSync(target, { recursive: true });
        copyFileSync(join(fixture, file), join(target, file));
    }
    writeText(join(directory, "package.toml"),
        'manifest-version = 1\n[package]\nname = "custom-wit-benchmark"\n'
        + 'version = "0.1.0"\nsource-root = "src"\n[targets.app]\n'
        + 'kind = "component"\nroot-module = "app"\n'
        + `world = "${world}"\n`);
}

async function sample(compiler: string, tools: Toolchain, seed: string, work: string,
    profile: string, launches: number): Promise<Sample> {
    const project = join(work, "zeo"), c = join(work, "c"), generated = join(c, "generated");
    cpSync(seed, project, { recursive: true });
    mkdirSync(generated, { recursive: true });
    const cSource = join(c, "main.c");
    copyFileSync(join(fixture, "main.c"), cSource);
    const artifacts = { zeo: join(project, "build/app.wasm"), c: join(c, "app.wasm") };
    const zeoBuild = [compiler, "build", "--locked", "--profile", profile];
    const generate = [tools.bindgen.path, "c", fixture, "--world", world, "--out-dir", generated];
    const cBuild = [tools.sdk.path, "--target=wasm32-wasip3", "-mexec-model=reactor", "-std=c17",
        profile === "iteration" ? "-O1" : "-Oz", "-I", generated, cSource, join(generated, "app.c"),
        join(generated, "app_component_type.o"), "-o", artifacts.c];
    const zeoCold = await run(zeoBuild, project), generatedSeconds = await run(generate, c);
    const row: Sample = {
        profile, commands: { zeo_build: zeoBuild, c_generate: generate, c_build: cBuild },
        zeo_cold_seconds: zeoCold, c_generate_seconds: generatedSeconds, c_cold_seconds: generatedSeconds + await run(cBuild, c),
        zeo_unchanged_seconds: await run(zeoBuild, project), c_rebuild_seconds: await run(cBuild, c),
        zeo_edit_seconds: 0, c_edit_seconds: 0, artifacts: {} as Sample["artifacts"],
    };
    replaceOnce(join(project, "src/app/main.zeo"), "42", "43");
    replaceOnce(cSource, "42", "43");
    row.zeo_edit_seconds = await run(zeoBuild, project);
    row.c_edit_seconds = await run(cBuild, c);
    for (const name of names) {
        const artifact = artifacts[name];
        await validate(tools, artifact, work, "export run: func() -> u32;");
        row.artifacts[name] = await measureArtifact(artifact, [tools.runtime.path, "run", "--invoke", "run()", artifact], work, launches, "43\n");
    }
    return row;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/wasi/wasi_custom.ts --compiler PATH --output DIR --notes TEXT [--samples N] [--launches N]", {
        ...basicOptions, launches: countOption(5),
    });
    if (!args) return 0;
    const settings = config(args), launches = Number(args.required("launches"));
    return componentBenchmark(settings, fixture, ["main.zeo", "main.c", "api.wit"],
        "fresh project per sample; C cold includes WIT binding generation; unchanged Zeo uses component cache; C rebuild invokes clang; startup includes new Wasmtime process; peak includes Wasmtime",
        sourceProject, (tools, seed, work, profile) => sample(settings.compiler, tools, seed, work, profile, launches));
});

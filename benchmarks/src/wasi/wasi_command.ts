import { copyFileSync, cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { cli, digest, runCli } from "../shared/harness.ts";
import { choiceOption, countOption, windows, writeText } from "../shared/specialty.ts";
import { basicOptions, componentBenchmark, config, measureArtifact, names, replaceOnce, run, validate } from "./wasi_bench.ts";
import type { Sample, Toolchain } from "./wasi_bench.ts";
import { fixtureRoot } from "../shared/paths.ts";

const fixture = join(fixtureRoot, "wasi-command");
const message = "Hello from Zeo WASI!";
const edited = "Hello from Zeo WASI?";

function sourceProject(directory: string, version: string): void {
    const source = join(directory, "src/app");
    mkdirSync(source, { recursive: true });
    copyFileSync(join(fixture, "main.zeo"), join(source, "main.zeo"));
    writeText(join(directory, "package.toml"),
        'manifest-version = 1\n[package]\nname = "wasi-command-benchmark"\n'
        + 'version = "0.1.0"\nsource-root = "src"\n[dependencies]\n'
        + 'std = { registry = "zeo", package = "zeo-std", version = "0.2.2" }\n'
        + '[targets.app]\nkind = "component"\nroot-module = "app"\n'
        + `world = "wasi:cli/command@${version}"\n`);
}

function patchStartup(tools: Toolchain, destination: string): void {
    const source = join(tools.sysroot, "lib/wasm32-wasip3/crt1-command.o");
    const [expectedInput, expectedOutput] = windows
        ? ["8a19f6bf568481e2d7a91caa3b80da7d912a36649db870176f12881f1dd5f420", "bec7be94f51e1a72cb3932ccb708c5eaeb4b2a1f9a1bf0043b3dacefed5e4011"]
        : ["c04481eba27a3401d63e9d1bdbaeb00c08860ae01899688e148e6ce993501454", "e9ed6a43ad9653368c61afce18ebf3904cf785cc37cbe073a16283a4e0f904a4"];
    if (digest(source) !== expectedInput) throw new Error("SDK 34 command startup differs from pinned patch input");
    const bytes = readFileSync(source).toString("latin1").replaceAll("0.3.0", "0.3.1");
    writeFileSync(destination, bytes, "latin1");
    if (digest(destination) !== expectedOutput) throw new Error("SDK 34 command startup patch differs from pinned output");
}

async function sample(compiler: string, tools: Toolchain, seed: string, work: string,
    profile: string, launches: number, version: string): Promise<Sample> {
    const project = join(work, "zeo");
    cpSync(seed, project, { recursive: true });
    const cSource = join(work, "main.c"), cOutput = join(work, "c.wasm"), zeoOutput = join(project, "build/app.wasm");
    copyFileSync(join(fixture, "main.c"), cSource);
    const zeoBuild = [compiler, "build", "--locked", "--profile", profile];
    const cBuild = [tools.sdk.path, "--target=wasm32-wasip3", "-std=c17",
        "-fno-fast-math", "-ffp-contract=off", profile === "iteration" ? "-O1" : "-Oz"];
    if (version === "0.3.1") {
        const startup = join(work, "crt1-command-0.3.1.o");
        patchStartup(tools, startup);
        cBuild.push("-nostartfiles", startup);
    }
    cBuild.push(cSource, "-o", cOutput);
    const row: Sample = {
        profile, commands: { zeo_build: zeoBuild, c_build: cBuild },
        zeo_cold_seconds: await run(zeoBuild, project), c_cold_seconds: await run(cBuild, work),
        zeo_unchanged_seconds: await run(zeoBuild, project), c_rebuild_seconds: await run(cBuild, work),
        zeo_edit_seconds: 0, c_edit_seconds: 0, artifacts: {} as Sample["artifacts"],
    };
    replaceOnce(join(project, "src/app/main.zeo"), message, edited);
    replaceOnce(cSource, message, edited);
    row.zeo_edit_seconds = await run(zeoBuild, project);
    row.c_edit_seconds = await run(cBuild, work);
    const artifacts = { zeo: zeoOutput, c: cOutput };
    for (const name of names) {
        const artifact = artifacts[name];
        await validate(tools, artifact, work, `export wasi:cli/run@${version};`);
        const runtime = [tools.runtime.path, "run", "-S", "p3=y", "-S", "inherit-env=n", artifact];
        row.artifacts[name] = await measureArtifact(artifact, runtime, work, launches, edited + "\n");
    }
    return row;
}

await runCli(import.meta.main, async () => {
    const args = cli("src/wasi/wasi_command.ts --compiler PATH --output DIR --notes TEXT [--samples N] [--launches N] [--version 0.3.0|0.3.1]", {
        ...basicOptions, launches: countOption(5), version: choiceOption(["0.3.0", "0.3.1"], "0.3.0"),
    });
    if (!args) return 0;
    const settings = config(args), launches = Number(args.required("launches")), version = args.required("version");
    return componentBenchmark(settings, fixture, ["main.zeo", "main.c"],
        "fetch before timing; independent cold project per sample; unchanged Zeo build reuses front-end cache but recompiles and links; C rebuild invokes clang again; startup includes a new Wasmtime process and excludes compilation",
        directory => sourceProject(directory, version),
        (tools, seed, work, profile) => sample(settings.compiler, tools, seed, work, profile, launches, version),
        { world_version: version });
});

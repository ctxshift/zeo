import assert from "node:assert/strict";
import { mkdirSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { read, reject, succeed, write, type Context } from "./support.ts";
import type { Suite } from "./run.ts";

const TEMPLATE = `tool = 'zeo:template'
inputs = ['main.tpl', 'value.h']
environment = ['VALUE']
outputs = { generated = 'main.tpl' }
`;

type Workspace = ReturnType<Context["workspace"]>;

function stepsWorkspace(context: Context, step: string) {
    const workspace = context.workspace();
    workspace.write("src/main.zeo", "use generated; fn main() -> i32 { return generated.answer(); }");
    workspace.write("package.toml", `manifest-version = 1
[package]
name = 'steps'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = ''
[build-steps.generate]
${step}`);
    return workspace;
}

function buildStep(context: Context, workspace: Workspace, value: string) {
    return context.zeo(["build", workspace.path("package.toml"), "-o", workspace.path("app.exe"),
        "--cache-dir", workspace.path("cache"), "--explain"], { env: { VALUE: value } });
}

function runStep(context: Context, workspace: Workspace, value: string, exit: number): string {
    const result = buildStep(context, workspace, value);
    succeed(result);
    assert.equal(context.run(workspace.path("app.exe")).status, exit);
    return result.stderr;
}

const hostTool = join(import.meta.dirname, "build-step-tool.mjs");

export const cases: Suite = {
    caches_declared_inputs_and_revalidates_included_headers(context) {
        const workspace = stepsWorkspace(context, TEMPLATE);
        workspace.write("main.tpl", "pub fn answer() -> i32 { return {{include:value.h}} + {{env:VALUE}}; }");
        workspace.write("value.h", "40");
        assert.match(runStep(context, workspace, "2", 42), /build step generate: ran/);
        const warm = runStep(context, workspace, "2", 42);
        assert.match(warm, /build step generate: reused/);
        assert.match(warm, /check: reused/);
        const root = workspace.path("cache/host-steps");
        const generations = readdirSync(root, { withFileTypes: true }).filter(entry => entry.isDirectory());
        assert.ok(generations.length);
        for (const generation of generations) {
            const directory = join(root, generation.name);
            for (const module of readdirSync(directory, { withFileTypes: true }).filter(entry => entry.isDirectory())) {
                write(join(directory, module.name, "extra.zeo"), "this is not valid Zeo");
            }
        }
        assert.match(runStep(context, workspace, "2", 42), /check: reused/);
        workspace.write("value.h", "39");
        assert.match(runStep(context, workspace, "2", 41), /build step generate: ran/);
        assert.match(runStep(context, workspace, "3", 42), /build step generate: ran/);
        rmSync(workspace.path("value.h"));
        const missing = buildStep(context, workspace, "3");
        reject(missing);
        assert.match(missing.stderr, /build input 'value\.h'/);
    },
    host_tool(context) {
        const workspace = context.workspace();
        mkdirSync(workspace.path("output"));
        succeed(context.exec(process.execPath, [hostTool], {
            env: { ZEO_OUTPUT_DIR: workspace.path("output"), ZEO_PACKAGE_DIR: workspace.directory },
        }));
        assert.equal(read(workspace.path("runs")), "1");
        assert.equal(read(workspace.path("output/first.zeo")), "pub fn answer() -> i32 { return 42; }");
        assert.equal(read(workspace.path("output/second.zeo")), "pub fn value() -> i32 { return 1; }");
    },
    reruns_uncontrolled_tools_and_publishes_complete_output_sets(context) {
        const tomlPath = (path: string) => JSON.stringify(path.replaceAll("\\", "/"));
        const workspace = stepsWorkspace(context, `tool = ${tomlPath(process.execPath)}
cache = false
args = [${tomlPath(hostTool)}]
outputs = { generated = 'first.zeo', additional = 'second.zeo' }
`);
        runStep(context, workspace, "2", 42);
        const warm = runStep(context, workspace, "2", 42);
        assert.match(warm, /cache = false/);
        assert.match(warm, /check: reused/);
        assert.equal(read(workspace.path("runs")), "2");
        workspace.write("fail", "");
        const failed = buildStep(context, workspace, "2");
        reject(failed);
        assert.match(failed.stderr, /missing generated output 'second\.zeo'/);
        assert.equal(context.run(workspace.path("app.exe")).status, 42);
        rmSync(workspace.path("fail"));
        assert.match(runStep(context, workspace, "2", 42), /check: reused/);
    },
    rejects_untracked_reads_and_unsupported_controlled_tools(context) {
        let workspace = stepsWorkspace(context, TEMPLATE);
        workspace.write("value.h", "42");
        for (const [template, message] of [["{{include:secret.txt}}", "untracked build read"], ["{{env:SECRET}}", "untracked environment read"], ["{{include:main.tpl}}", "include cycle"]]) {
            workspace.write("main.tpl", template);
            const output = buildStep(context, workspace, "2");
            reject(output);
            assert.ok(output.stderr.includes(message), `${output.stderr}`);
        }
        workspace = stepsWorkspace(context, `tool = 'external-tool'
outputs = { generated = 'out.zeo' }
`);
        const output = buildStep(context, workspace, "2");
        reject(output);
        assert.ok(output.stderr.includes("controlled execution of external tools is unsupported"));
    },
};

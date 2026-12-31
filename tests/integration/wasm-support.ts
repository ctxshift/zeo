import assert from "node:assert/strict";
import { join } from "node:path";
import { coreModule } from "./core-wasm.ts";
import { succeed, type Context } from "./support.ts";

export type Workspace = ReturnType<Context["workspace"]>;

export function directEnvironment(workspace: Workspace) {
    return {
        ZEO_WASM_TOOLCHAIN_DIR: workspace.path("absent-sdk"),
        CC: workspace.path("absent-compiler"),
        PATH: workspace.path("empty-tool-path"),
    };
}

export function buildCore(
    context: Context,
    workspace: Workspace,
    source: string,
    backend: string,
    checks: boolean,
) {
    workspace.write("input.zeo", source);
    return compileCore(context, workspace, "wasm32-freestanding", backend, checks, ["-o", "output.wasm"]);
}

export function compileCore(
    context: Context,
    workspace: Workspace,
    platform: string,
    backend: string,
    checks: boolean,
    options: string[],
) {
    const args = [
        "build",
        "input.zeo",
        "--platform",
        platform,
        "--kind",
        "shared-library",
        "--runtime-checks",
        checks ? "on" : "off",
        ...options,
    ];
    if (backend === "direct-wasm") args.push("--backend", backend);
    return context.zeo(args, {
        cwd: workspace.directory,
        env: backend === "direct-wasm" ? directEnvironment(workspace) : undefined,
    });
}

export function instantiateBytes(bytes: Uint8Array<ArrayBuffer>) {
    return [new WebAssembly.Instance(new WebAssembly.Module(bytes))] as const;
}

export function compile64(
    context: Context,
    workspace: Workspace,
    backend: string,
    checks: boolean,
    options: string[],
) {
    return compileCore(context, workspace, "wasm64-freestanding", backend, checks, options);
}

export function instantiateCore(
    context: Context,
    workspace: Workspace,
    source: string,
    backend: string,
    checks: boolean,
) {
    succeed(buildCore(context, workspace, source, backend, checks));
    const module = coreModule(workspace.path("output.wasm"));
    const instance = new WebAssembly.Instance(module, { env: { host_step: (x: number) => x ^ 42 } });
    return [module, instance] as const;
}

export function checkExports(module: WebAssembly.Module, backend: string, name: string): void {
    const actual = WebAssembly.Module.exports(module)
        .map((item) => item.name)
        .sort();
    const expected = ["memory", name];
    if (backend === "c") expected.push("__stack_pointer");
    assert.deepEqual(actual, expected.sort());
}

export function validateWasm(context: Context, path: string): void {
    succeed(context.exec(context.wasmTool("validator"), ["validate", path]));
}

export function wasmText(context: Context, path: string): string {
    const result = context.exec(context.wasmTool("validator"), ["print", path]);
    succeed(result);
    return result.stdout;
}

export function exportedBody(wat: string, name: string): string {
    const quote = JSON.stringify(name);
    const declaration = wat.split("\n").find((line) => line.startsWith(`  (export ${quote} (func `));
    const target = declaration?.split("(func ")[1]?.split(")")[0];
    assert.ok(target, `missing Wasm function export ${name}`);
    const functions = wat.split(/^  (?=\()/m);
    const body = functions.find((item) => {
        if (!item.startsWith("(func ")) return false;
        const signature = item.split("\n", 1)[0];
        const index = /^\(func (?:\$\S+ )?\(;(\d+);\)/.exec(signature)?.[1];
        const symbol = /^\(func (\$[^\s()]+)/.exec(signature)?.[1];
        return target === index || target === symbol;
    });
    assert.ok(body, `missing Wasm body for export ${name} (${target})`);
    return body;
}

export function wasiTrial(context: Context, world?: string) {
    const trial = context.wasi().trial(world);
    return { ...trial, path: (relative: string) => join(trial.directory, relative) };
}

export function managedWasiTools(context: Context) {
    return {
        sdk: context.wasmTool("sdk"),
        runtime: context.wasmTool("runtime"),
        validator: context.wasmTool("validator"),
        bindgen: context.wasmTool("bindgen"),
    };
}

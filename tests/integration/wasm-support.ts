import { join } from "node:path";
import { succeed, type Context } from "./support.ts";

export type Workspace = ReturnType<Context["workspace"]>;

export function validateWasm(context: Context, path: string): void {
    succeed(context.exec(context.wasmTool("validator"), ["validate", path]));
}

export function wasmText(context: Context, path: string): string {
    const result = context.exec(context.wasmTool("validator"), ["print", path]);
    succeed(result);
    return result.stdout;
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

import { copyFileSync, cpSync, existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { repositoryRoot } from "./paths.ts";

export const runtime = "runtime";
export const legacyRuntime = "src/codegen/runtime";
const native = "compiler/src/native";
export const runtimeAssets = ["assets/wasi-wit-0.3.0.tar.gz", "assets/wasi-wit-0.3.1.tar.gz"];

export function runtimeDirectory(root: string) {
    return existsSync(join(root, runtime, "integer.c")) ? runtime : legacyRuntime;
}

export function copyRuntimeTree(source: string, destination: string) {
    cpSync(source, destination, { recursive: true, force: false, errorOnExist: true });
}

export function stageRuntimeRoot(destination: string, source = repositoryRoot) {
    mkdirSync(destination);
    copyRuntimeTree(join(source, native), join(destination, native));
    const shared = join(source, runtimeDirectory(source));
    const staged = join(destination, runtime);
    copyRuntimeTree(shared, staged);
    copyRuntimeTree(staged, join(destination, legacyRuntime));
    for (const asset of runtimeAssets) {
        if (existsSync(join(source, asset))) {
            mkdirSync(join(destination, "assets"), { recursive: true });
            copyFileSync(join(source, asset), join(destination, asset));
        }
    }
    return destination;
}

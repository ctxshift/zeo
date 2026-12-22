import { existsSync, lstatSync, rmSync } from "node:fs";
import { join } from "node:path";
import { output, root } from "./runtime.ts";

export function clean(dryRun: boolean) {
    for (const dir of [join(root, "build"), output]) {
        if (!existsSync(dir)) return;
        const stat = lstatSync(dir);
        if (!stat.isDirectory() || stat.isSymbolicLink()) throw Error("Unsafe output directory " + dir);
    }
    console.log(dryRun ? "Would remove" : "Removing", output);
    if (!dryRun) rmSync(output, {recursive: true});
}

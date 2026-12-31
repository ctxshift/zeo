import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const { ZEO_OUTPUT_DIR: output, ZEO_PACKAGE_DIR: workspace } = process.env;
assert.ok(output && workspace, "the build step must supply its output and package directories");
const runs = join(workspace, "runs");
const count = existsSync(runs) ? Number(readFileSync(runs, "utf8")) : 0;
assert.ok(Number.isSafeInteger(count) && count >= 0);
writeFileSync(runs, String(count + 1));
writeFileSync(join(output, "first.zeo"), "pub fn answer() -> i32 { return 42; }");
if (!existsSync(join(workspace, "fail"))) {
    writeFileSync(join(output, "second.zeo"), "pub fn value() -> i32 { return 1; }");
}

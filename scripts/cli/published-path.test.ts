import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { root } from "./runtime.ts";

test("published source opens only retry transient Windows sharing violations", {
    skip: process.platform !== "win32",
}, t => {
    const cwd = mkdtempSync(join(tmpdir(), "zeo-published-"));
    t.after(() => rmSync(cwd, { recursive: true, force: true }));
    const exe = join(cwd, "published.exe");
    const build = spawnSync(process.execPath, ["scripts/dev.ts", "toolchain", "cl", "/nologo", "/std:c11",
        "/Icompiler/src/native", "tests/fixtures/native-bootstrap/native/published_path.c",
        "/Fo" + join(cwd, "published.obj"), "/Fe" + exe, "psapi.lib"],
        { cwd: root, encoding: "utf8", timeout: 30000 });
    assert.equal(build.status, 0, build.error?.message ?? build.stdout + build.stderr);
    const run = spawnSync(exe, [], { cwd, timeout: 5000 });
    assert.equal(run.status, 0, run.error?.message);
});

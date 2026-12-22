import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { root } from "./runtime.ts";

function cli(...args: string[]) {
    return spawnSync(process.execPath, [join(root, "scripts/dev.ts"), ...args], { encoding: "utf8", cwd: root });
}

test("CLI help and invalid groups do not run workflows", () => {
    const result = cli("--help");
    assert.equal(result.status, 0);
    assert.match(result.stdout, /examples verify/);
    assert.equal(cli("build", "clean", "--unknown").status, 1);
    assert.equal(cli("verify", "../dev").status, 1);
});

test("toolchain forwards arguments and preserves the command status", () => {
    const result = cli("toolchain", process.execPath, "-e", "console.log(process.argv[1]); process.exit(19)", "a b & c");
    assert.equal(result.status, 19, result.stderr);
    assert.equal(result.stdout.trim(), "a b & c");
});

test("skill checks detect drift without changing the destination", t => {
    const dest = mkdtempSync(join(tmpdir(), "zeo skills-"));
    t.after(() => rmSync(dest, { recursive: true, force: true }));
    const run = (action: string) => cli("skills", action, "--dest", dest);
    assert.equal(run("check").status, 1);
    assert.equal(run("sync").status, 0);
    assert.equal(run("check").status, 0);
    writeFileSync(join(dest, "zeo-port/SKILL.md"), "changed");
    assert.equal(run("check").status, 1);
    assert.equal(run("check").status, 1);
    assert.equal(run("sync").status, 0);
    assert.equal(run("check").status, 0);
});

test("the environment command emits JSON for a shell", () => {
    const result = cli("env");
    assert.equal(result.status, 0, result.stderr);
    const env = JSON.parse(result.stdout);
    if (process.platform === "win32") {
        assert.ok(env.PATH.length);
        assert.deepEqual(env.PATH, env.Path);
    } else assert.deepEqual(env, {});
});

test("history dispatch and asynchronous example errors reach the CLI", () => {
    const history = cli("bench", "history", "--help");
    assert.equal(history.status, 0, history.stderr);
    assert.match(history.stdout, /benchmark_history/);
    const result = spawnSync(process.execPath,
        ["--unhandled-rejections=warn", "scripts/dev.ts", "examples", "package", "clean"],
        { encoding: "utf8", cwd: root });
    assert.equal(result.status, 1);
    assert.doesNotMatch(result.stderr, /UnhandledPromiseRejectionWarning/);
    assert.match(result.stderr, /Unknown clean target|example package|examples directory|example directory/i);
});

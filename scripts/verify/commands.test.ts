import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { Evidence } from "./compiler-prerequisite-workload.ts";

test("verification commands describe their inputs without preparing a toolchain", () => {
    for (const name of ["compiler-driver", "compiler-prerequisite-workload", "compiler-prerequisites",
        "hosted-init", "native-cross", "wasi-http-init"]) {
        const result = spawnSync(process.execPath, [join(import.meta.dirname, name + ".ts"), "--help"], {encoding: "utf8"});
        assert.equal(result.status, 0, result.stderr);
        assert.ok(result.stdout.startsWith("usage: " + name), result.stdout);
    }
});

test("evidence keeps original bytes and exit status on failure", t => {
    const cwd = mkdtempSync(join(tmpdir(), "zeo probe-"));
    t.after(() => rmSync(cwd, {recursive: true, force: true}));
    const dir = join(cwd, "evidence");
    const evidence = new Evidence(dir);
    const command = [process.execPath, "-e", "process.stdout.write(Buffer.from([0,255])); process.exitCode = 13"];
    assert.throws(() => evidence.run("reject", command, cwd), /exited 13/);
    assert.deepEqual(JSON.parse(readFileSync(join(dir, "reject.json"), "utf8")), {command, cwd, exit: 13});
    assert.deepEqual(readFileSync(join(dir, "reject.stdout")), Buffer.from([0, 255]));
    evidence.run("expected", command, cwd, {codes: [13]});
});

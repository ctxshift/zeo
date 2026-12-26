import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { root } from "./runtime.ts";

function cli(...args: string[]) {
    return spawnSync(process.execPath, [join(root, "scripts/dev.ts"), ...args], { encoding: "utf8", cwd: root });
}

function copyIdentitySource(t: TestContext, modules: string[]) {
    const copy = mkdtempSync(join(tmpdir(), "zeo build identity-"));
    t.after(() => rmSync(copy, { recursive: true, force: true }));
    const source = join(copy, "compiler/src");
    for (const module of ["build_identity", "lsp", "resolver", ...modules]) {
        cpSync(join(root, "compiler/src", module), join(source, module), { recursive: true });
    }
    return { copy, source, stamp: join(source, "build_identity/build_identity.zeo") };
}

test("CLI help and invalid groups do not run workflows", () => {
    const result = cli("--help");
    assert.equal(result.status, 0);
    assert.match(result.stdout, /examples verify/);
    assert.equal(cli("build", "clean", "--unknown").status, 1);
    assert.equal(cli("verify", "../dev").status, 1);
});

test("build identity checks source fingerprints and refuses to edit stale stamps", t => {
    const current = cli("compiler", "build-identity", "--check");
    assert.equal(current.status, 0, current.stderr);
    const { copy, source, stamp } = copyIdentitySource(t, ["lexer", "parser"]);

    const check = () => cli("compiler", "build-identity", "--check", "--source-root", copy);
    const fresh = check();
    assert.equal(fresh.status, 0, fresh.stderr);
    assert.equal(fresh.stdout, current.stdout);
    const original = readFileSync(stamp);
    appendFileSync(join(source, "resolver/manifest.zeo"), "\n// Source changed.\n");
    const stale = check();
    assert.equal(stale.status, 1);
    assert.match(stale.stderr, /Build-info source fingerprints are stale/);
    assert.deepEqual(readFileSync(stamp), original);

    const update = cli("compiler", "build-identity", "--source-root", copy);
    assert.equal(update.status, 0, update.stderr);
    assert.equal(check().stdout, update.stdout);
    assert.equal(JSON.parse(update.stdout).LANGUAGE_SURFACE, JSON.parse(current.stdout).LANGUAGE_SURFACE);
    assert.notEqual(JSON.parse(update.stdout).MANIFEST_PARSER, JSON.parse(current.stdout).MANIFEST_PARSER);
});

test("build identity rejects invalid UTF-8 without rewriting the stamp", t => {
    const { copy, stamp } = copyIdentitySource(t, ["lexer", "parser"]);
    appendFileSync(stamp, Buffer.from([0xff]));
    const invalid = readFileSync(stamp);
    for (const options of [[], ["--check"]]) {
        const result = cli("compiler", "build-identity", "--source-root", copy, ...options);
        assert.equal(result.status, 1);
        assert.match(result.stderr, /not valid for encoding utf-8/i);
        assert.deepEqual(readFileSync(stamp), invalid);
    }
});

test("build identity hashes mixed-case paths in canonical order", t => {
    const { copy, source } = copyIdentitySource(t, []);
    mkdirSync(join(source, "lexer"));
    mkdirSync(join(source, "parser"));
    writeFileSync(join(source, "lexer/alpha.zeo"), "lower\n");
    writeFileSync(join(source, "lexer/Zupper.zeo"), "upper\r\n");
    writeFileSync(join(source, "parser/Alpha.zeo"), "parser\n");
    writeFileSync(join(source, "lsp/frontend.zeo"), "frontend\n");
    const result = cli("compiler", "build-identity", "--source-root", copy);
    assert.equal(result.status, 0, result.stderr);
    // SHA-256 of length-framed upper, lower, parser, and frontend lines.
    assert.equal(JSON.parse(result.stdout).LANGUAGE_SURFACE, "adf9b326fbd7");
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

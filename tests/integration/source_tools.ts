import assert from "node:assert/strict";
import { mkdirSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { Client } from "../editor/harness.ts";
import { read, write, succeed, reject, suffix, type Context } from "./support.ts";
import type { Suite } from "./run.ts";

function initPackage(context: Context) {
    const workspace = context.workspace();
    workspace.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'checks'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[targets.checks]\nkind = 'executable'\nroot-module = 'checks'\n",
    );
    for (const target of ["app", "checks"]) {
        workspace.write(`src/${target}/main.zeo`, "fn main() -> i32 { return 0; }\n");
    }
    return workspace;
}

async function diagnostics(context: Context, workspace: ReturnType<Context["workspace"]>, module: string) {
    const server = join(dirname(context.compiler), `zeo-lsp${suffix}`);
    assert.ok(existsSync(server), "the selected compiler installation must include zeo-lsp");
    const client = new Client(server, context.workspace().directory);
    try {
        const rootUri = pathToFileURL(workspace.directory).href;
        const init = await client.request("initialize", { rootUri, capabilities: {} });
        assert.equal(init.error, undefined);
        assert.ok(init.result?.capabilities);
        client.notify("initialized", {});
        const source = workspace.path(`src/${module}/main.zeo`);
        const uri = pathToFileURL(source).href;
        client.open(uri, read(source));
        const result = await client.diagnostics(uri, 1);
        await client.shutdown();
        return result;
    } finally {
        await client.dispose();
    }
}

export const cases: Suite = {
    check_validates_all_targets_without_native_artifacts(context) {
        const packageText = initPackage(context);
        const checks = packageText.path("src/checks/main.zeo");
        write(
            checks,
            `fn main() -> i32 { return false; }
`,
        );
        const selected = packageText.zeo(["check", "package.toml", "--target", "app"]);
        succeed(selected);
        const all = packageText.zeo(["check", "package.toml", "--diagnostic-format=json"]);
        assert.equal(all.status, 1, all.stderr);
        const diagnostics = JSON.parse(all.stderr);
        assert.equal(diagnostics["diagnostics"][0]["code"], "E0301");
        assert.ok(!existsSync(packageText.path("build")));
        assert.ok(!existsSync(packageText.path(".zeo-cache")));
    },
    check_and_lint_accept_options_before_the_default_manifest(context) {
        const packageText = initPackage(context);
        const locked = packageText.zeo(["lock", "package.toml"]);
        succeed(locked);
        for (const command of ["check", "lint"]) {
            const implicit = packageText.zeo([command, "--locked", "--target", "app"]);
            succeed(implicit);
            const explicit = packageText.zeo([command, "--locked", "--target", "app", "package.toml"]);
            succeed(explicit);
        }
        const unknown = packageText.zeo(["check", "--unknown"]);
        reject(unknown);
        assert.ok(unknown.stderr.includes("unknown or incomplete option"));
    },
    missing_imports_point_to_the_source_in_local_and_dependency_modules(context) {
        const packageText = initPackage(context);
        const app = packageText.path("src/app/main.zeo");
        write(
            app,
            `use absent;
fn main() -> i32 { return 0; }
`,
        );
        let check = packageText.zeo(["check", "--target", "app", "--diagnostic-format=json"]);
        assert.equal(check.status, 1, check.stderr);
        let report = JSON.parse(check.stderr);
        let diagnostic = report["diagnostics"][0];
        assert.equal(diagnostic["code"], "E0204");
        assert.equal(diagnostic["message"], "module 'absent' not found");
        assert.equal(diagnostic["primary"]["line"], 1);
        assert.ok(diagnostic["primary"]["path"].endsWith("main.zeo"));
        mkdirSync(packageText.path("fake-std/src"), { recursive: true });
        write(
            packageText.path("fake-std/package.toml"),
            `manifest-version = 1
[package]
name = 'zeo-std'
version = '0.1.0'
source-root = 'src'
`,
        );
        const manifest = packageText.path("package.toml");
        let contents = read(manifest);
        contents += `[dependencies]
std = { path = 'fake-std' }
`;
        write(manifest, contents);
        write(
            app,
            `use std.decimal as decimal;
fn main() -> i32 { return 0; }
`,
        );
        const lock = packageText.zeo(["lock", "package.toml"]);
        succeed(lock);
        check = packageText.zeo(["check", "--locked", "--target", "app", "--diagnostic-format=json"]);
        assert.equal(check.status, 1, check.stderr);
        report = JSON.parse(check.stderr);
        diagnostic = report["diagnostics"][0];
        assert.equal(diagnostic["code"], "E0204");
        assert.equal(diagnostic["message"], "module 'std.decimal' not found");
        assert.equal(diagnostic["primary"]["line"], 1);
    },
    lint_reports_source_warnings_and_can_fail_ci(context) {
        const packageText = initPackage(context);
        write(
            packageText.path("src/app/main.zeo"),
            `fn main() -> i32 {
	return 0;\x20\x20
}
`,
        );
        const normal = packageText.zeo(["lint", "package.toml", "--target", "app"]);
        succeed(normal);
        const text = normal.stderr;
        assert.ok(text.includes("W0001"), `${text}`);
        assert.ok(text.includes("W0002"), `${text}`);
        const denied = packageText.zeo([
            "lint",
            "package.toml",
            "--target",
            "app",
            "--deny-warnings",
            "--diagnostic-format=json",
        ]);
        assert.equal(denied.status, 1, denied.stderr);
        const diagnostics = JSON.parse(denied.stderr);
        assert.equal(diagnostics["diagnostics"][0]["severity"], "warning");
        assert.equal(diagnostics["diagnostics"][1]["severity"], "warning");
        assert.ok(!existsSync(packageText.path("build")));
    },
    async wit_preparation_agrees_across_emit_check_and_analysis(context) {
        const packageText = initPackage(context);
        const manifest = packageText.path("package.toml");
        write(
            manifest,
            `manifest-version = 1
[package]
name = 'wit-preparation'
version = '0.1.0'
source-root = 'src'
[targets.a_zeo]
kind = 'component'
root-module = 'app'
world = 'demo:api/hello@0.1.0'
[targets.b_native]
kind = 'component'
root-module = 'native'
world = 'demo:api/hello@0.1.0'
wit-bindings = 'native'
[targets.c_command]
kind = 'component'
root-module = 'checks'
world = 'wasi:cli/command@0.3.0'
`,
        );
        mkdirSync(packageText.path("wit"), { recursive: true });
        const wit = packageText.path("wit/api.wit");
        write(
            wit,
            "package demo:api@0.1.0; world hello { import add: func(value: s32) -> s32; export run: func(value: s32) -> s32; }",
        );
        const zeo = packageText.path("src/app/main.zeo");
        write(zeo, "use wit; pub fn run(value: i32) -> i32 { return wit.add(value); }");
        mkdirSync(packageText.path("src/native"), { recursive: true });
        write(packageText.path("src/native/main.zeo"), "pub fn run(value: i32) -> i32 { return value; }");
        succeed(packageText.zeo(["check", "package.toml"]));
        for (const [target, module] of [
            ["a_zeo", "app"],
            ["b_native", "native"],
            ["c_command", "checks"],
        ]) {
            const output = `${target}-c`;
            const emit = packageText.zeo(["emit-c", "package.toml", "-o", output, "--target", target]);
            succeed(emit);
            assert.deepEqual(await diagnostics(context, packageText, module), [], target);
        }
        const command = packageText.path("src/checks/main.zeo");
        write(command, "use wit; fn main() -> i32 { return 0; }");
        const leaked = packageText.zeo(["check", "package.toml"]);
        reject(leaked);
        assert.ok(leaked.stderr.includes("wit"));
        write(command, "fn main() -> i32 { return 0; }");
        write(
            wit,
            "package demo:api@0.1.0; world hello { import sum: func(value: s32) -> s32; export run: func(value: s32) -> s32; }",
        );
        const check = packageText.zeo(["check", "package.toml", "--target", "a_zeo"]);
        reject(check);
        assert.ok(check.stderr.includes("add"));
        const emit = packageText.zeo(["emit-c", "package.toml", "-o", "a_zeo-after-c", "--target", "a_zeo"]);
        reject(emit);
        assert.ok(emit.stderr.includes("add"));
        const result = await diagnostics(context, packageText, "app");
        assert.ok(
            result.some(diagnostic => diagnostic.severity === 1 && diagnostic.code === "E0201" &&
                /unknown function 'wit\.add'/.test(diagnostic.message)),
            JSON.stringify(result),
        );
        assert.ok(!result.some(diagnostic => diagnostic.code === "E0204"), JSON.stringify(result));
        write(zeo, "use wit; pub fn run(value: i32) -> i32 { return wit.sum(value); }");
        succeed(packageText.zeo(["check", "package.toml"]));
        assert.deepEqual(await diagnostics(context, packageText, "app"), []);
    },
};

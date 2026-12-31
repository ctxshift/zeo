import assert from "node:assert/strict";
import { mkdirSync, existsSync, statSync } from "node:fs";
import { join } from "node:path";
import { read, write, succeed, reject, root } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    initializes_standalone_project_with_compatible_std(context) {
        const trial = context.workspace();
        const packageText = trial.path("Fresh Project");
        const init = context.zeo(["init", "Fresh Project"], { cwd: trial.directory });
        succeed(init);
        const formatted = context.zeo(["fmt", "--check"], { cwd: packageText });
        succeed(formatted);
        const manifest = read(join(packageText, "package.toml"));
        assert.ok(manifest.includes('name = "fresh-project"'));
        const version =
            process.platform === "win32" && process.arch === "arm64"
                ? "0.2.11"
                : process.platform === "linux" && process.arch === "arm64"
                  ? "0.2.8"
                  : process.platform === "darwin" && process.arch === "arm64"
                    ? "0.2.7"
                    : "0.2.6";
        assert.ok(
            manifest.includes(`std = { registry = "zeo", package = "zeo-std", version = "${version}" }`),
        );
        assert.ok(read(join(packageText, "src/app/main.zeo")).includes("use std;"));
        assert.ok(read(join(packageText, ".gitignore")).includes("/build/"));
        const readme = read(join(packageText, "README.md"));
        assert.ok(
            readme.includes(`zeo fetch
`),
        );
        assert.ok(readme.includes("`zeo fetch package.toml`"));
        assert.ok(readme.includes("zeo check package.toml --target app --locked"));
    },
    fetch_uses_the_current_manifest_and_accepts_an_explicit_path(context) {
        const trial = context.workspace();
        const missing = context.zeo(["fetch"], { cwd: trial.directory });
        reject(missing);
        assert.ok(missing.stderr.includes("no package.toml"));
        const nested = trial.path("nested");
        mkdirSync(nested, { recursive: true });
        mkdirSync(join(nested, "src"), { recursive: true });
        write(
            join(nested, "package.toml"),
            `manifest-version = 1
[package]
name = 'fetch-test'
version = '0.1.0'
source-root = 'src'
`,
        );
        const defaultFetch = context.zeo(["fetch", "--package-cache", "cache"], { cwd: nested });
        succeed(defaultFetch);
        assert.ok(statSync(join(nested, "package.lock")).isFile());
        const explicit = context.zeo(["fetch", join(nested, "package.toml")], { cwd: trial.directory });
        succeed(explicit);
    },
    does_not_overwrite_an_existing_project(context) {
        const trial = context.workspace();
        const packageText = trial.path("existing");
        mkdirSync(packageText, { recursive: true });
        const manifest = join(packageText, "package.toml");
        write(manifest, "keep this file");
        const init = context.zeo(["init", packageText]);
        reject(init);
        assert.ok(init.stderr.includes("not empty"));
        assert.equal(read(manifest), "keep this file");
    },
    initializes_wasi_command_with_pinned_std_and_named_test(context) {
        const trial = context.workspace();
        const project = trial.path("wasi-command");
        const init = context.zeo(["init", "wasi-command", "--template", "wasi-command"], {
            cwd: trial.directory,
        });
        succeed(init);
        const manifest = read(join(project, "package.toml"));
        assert.ok(manifest.includes('kind = "component"'));
        assert.ok(manifest.includes('world = "wasi:cli/command@0.3.1"'));
        assert.ok(manifest.includes('package = "zeo-std", version = "0.2.4"'));
        const app = read(join(project, "src/app/main.zeo"));
        assert.ok(app.includes("std.console.println"));
        assert.ok(app.includes('test "command smoke"'));
        assert.ok(!existsSync(join(project, "src/app/math")));
        const readme = read(join(project, "README.md"));
        assert.ok(readme.includes("Zeo std 0.2.4 preview"));
        assert.ok(readme.includes("zeo setup wasm"));
        assert.ok(readme.includes("--allow-dir PATH"));
    },
    initializes_wasi_http_command_without_c_adapter(context) {
        const trial = context.workspace();
        const project = trial.path("http-command");
        const init = context.zeo(["init", project, "--template", "wasi-http-command"]);
        succeed(init);
        const manifest = read(join(project, "package.toml"));
        assert.ok(manifest.includes('package = "zeo-http", version = "0.2.5"'));
        assert.ok(manifest.includes('world = "zeo:http/command@0.3.1"'));
        const test_manifest = read(join(project, "tests/package.toml"));
        assert.ok(test_manifest.includes('world = "wasi:cli/command@0.3.1"'));
        const app = read(join(project, "src/app/main.zeo"));
        assert.ok(app.includes("export C fn http_command_main"));
        assert.ok(app.includes("client.read_some"));
        assert.ok(!existsSync(join(project, "src/native")));
        assert.ok(existsSync(join(project, "tests/src/app/main.zeo")));
        const listed = context.zeo(["test", "--list", "--locked"], { cwd: project });
        succeed(listed);
        assert.ok(listed.stdout.includes("std text is available in the guest"));
    },
};

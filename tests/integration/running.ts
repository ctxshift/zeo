import assert from "node:assert/strict";
import { mkdirSync, existsSync, statSync } from "node:fs";
import { read, write, succeed, reject, root, initMinimalApp, type Context } from "./support.ts";
import type { Suite } from "./run.ts";

function initTrial(context: Context) {
    const trial = initMinimalApp(context);
    trial.write(
        "src/app/main.zeo",
        "use app.math as math;\nfn main() -> i32 { if math.answer() == 42 { return 0; } return 1; }\n",
    );
    return trial;
}

export const cases: Suite = {
    build_uses_project_defaults_and_requires_a_choice_between_apps(context) {
        const trial = initTrial(context);
        const built = trial.zeo(["build", "--explain"]);
        succeed(built);
        const report = `${built.stdout}${built.stderr}`;
        assert.ok(report.includes("profile: iteration"), `${report}`);
        const app = trial.path(process.platform === "win32" ? "build/app.exe" : "build/app");
        assert.equal(context.run(app).status, 0);
        const manifest = trial.path("package.toml");
        let text = read(manifest);
        text += `
[targets.other]
kind = 'executable'
root-module = 'other'
`;
        write(manifest, text);
        mkdirSync(trial.path("src/other"), { recursive: true });
        write(trial.path("src/other/main.zeo"), "fn main() -> i32 { return 0; }");
        const ambiguous = trial.zeo(["build"]);
        reject(ambiguous);
        assert.ok(ambiguous.stderr.includes("--target NAME"));
        const selected = trial.zeo(["build", "--target", "other"]);
        succeed(selected);
        assert.ok(
            statSync(trial.path(process.platform === "win32" ? "build/other.exe" : "build/other")).isFile(),
        );
        write(trial.path("standalone.zeo"), "fn main() -> i32 { return 0; }");
        const standalone = trial.zeo(["build", "standalone.zeo"]);
        succeed(standalone);
        assert.ok(
            statSync(
                trial.path(process.platform === "win32" ? "build/standalone.exe" : "build/standalone"),
            ).isFile(),
        );
    },
    compiles_selected_named_tests_without_a_written_main(context) {
        const trial = initTrial(context);
        write(
            trial.path("src/app/main.zeo"),
            `test "passes with spaces" { if 2 + 2 != 4 { return Result.Err(1); } }
test "returns failure" { return Result.Err(7); }
`,
        );
        const executable = process.platform === "win32" ? "build/named.exe" : "build/named";
        const build = (name: string) => {
            return trial.zeo([
                "build",
                "package.toml",
                "-o",
                executable,
                "--target",
                "app",
                "--profile",
                "iteration",
                "--test-name",
                name,
            ]);
        };
        for (const [name, expected] of [
            ["passes with spaces", 0],
            ["returns failure", 101],
        ] as const) {
            const result = build(name);
            succeed(result);
            const status = context.run(trial.path(executable)).status;
            assert.equal(status, expected);
        }
        const missing = build("missing");
        reject(missing);
        assert.ok(missing.stderr.includes("expected exactly one named test"));
        const without_main = trial.zeo([
            "build",
            "package.toml",
            "-o",
            executable,
            "--target",
            "app",
            "--profile",
            "iteration",
        ]);
        reject(without_main);
        assert.ok(without_main.stderr.includes("missing entry point"));
        write(
            trial.path("src/app/main.zeo"),
            `fn main() -> i32 { return 0; }
test "passes with spaces" { if 2 + 2 != 4 { return Result.Err(1); } }
test "type error" { const invalid: bool = 1; }
`,
        );
        const ordinary = trial.zeo([
            "build",
            "package.toml",
            "-o",
            executable,
            "--target",
            "app",
            "--profile",
            "iteration",
        ]);
        succeed(ordinary);
        assert.equal(context.run(trial.path(executable)).status, 0);
        const invalid_test = build("type error");
        reject(invalid_test);
        assert.ok(invalid_test.stderr.includes("expected bool"));
    },
    runs_a_standalone_package_with_profiles_and_persistent_cache(context) {
        const trial = initTrial(context);
        const iteration = trial.zeo(["run", "--profile", "iteration"]);
        succeed(iteration);
        assert.ok(existsSync(trial.path(process.platform === "win32" ? "build/app.exe" : "build/app")));
        assert.ok(existsSync(trial.path("build/.zeo-cache")));
        const shipping = trial.zeo(["run", "--profile", "shipping", "--", "arg with spaces"]);
        succeed(shipping);
    },
    propagates_program_status_and_never_runs_stale_output(context) {
        const trial = initTrial(context);
        const source = trial.path("src/app/main.zeo");
        write(
            source,
            `fn main() -> i32 { return 42; }
`,
        );
        let result = trial.zeo(["run"]);
        assert.equal(result.status, 42);
        write(
            source,
            `fn main() -> i32 { return false; }
`,
        );
        result = trial.zeo(["run"]);
        assert.equal(result.status, 1);
        const error = result.stderr;
        assert.ok(error.includes("expected i32, found bool"), `${error}`);
        assert.ok(error.includes("program was not run"), `${error}`);
    },
    explains_cold_warm_edit_and_profile_builds: {
        unavailable: () => (process.platform === "win32" ? undefined : "requires windows"),
        run(context) {
            const trial = initTrial(context);
            const build = (profile: string) => {
                const result = trial.zeo([
                    "build",
                    "package.toml",
                    "-o",
                    "build/app.exe",
                    "--target",
                    "app",
                    "--profile",
                    profile,
                    "--cache-dir",
                    "build/custom-cache",
                    "--explain",
                ]);
                succeed(result);
                return result.stderr;
            };
            const cold = build("iteration");
            assert.ok(cold.includes("summary: check checked;"), `${cold}`);
            assert.ok(cold.includes("link linked (cold cache)"), `${cold}`);
            assert.ok(cold.includes("artifacts: output build/app.exe; cache"), `${cold}`);
            assert.ok(cold.includes("custom-cache"), `${cold}`);
            const warm = build("iteration");
            assert.ok(warm.includes("summary: check reused;"), `${warm}`);
            assert.ok(warm.includes("link reused"), `${warm}`);
            assert.ok(warm.includes("objects 2 reused, 0 compiled"), `${warm}`);
            write(
                trial.path("src/app/math/answer.zeo"),
                `pub fn answer() -> i32 { return 43; }
`,
            );
            const edited = build("iteration");
            assert.ok(edited.includes("summary: check checked;"), `${edited}`);
            assert.ok(edited.includes("link linked (objects changed)"), `${edited}`);
            const switched = build("shipping");
            assert.ok(switched.includes("summary: check reused;"), `${switched}`);
            assert.ok(switched.includes("link linked (profile changed)"), `${switched}`);
        },
    },
};

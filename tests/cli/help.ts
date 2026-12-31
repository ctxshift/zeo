import assert from "node:assert/strict";
import { checkedIn, commandNames, commandRows, describe, failure, includes, lines, success } from "./support.ts";
import type { Suite } from "./support.ts";

export const help: Suite = {
    lists_current_commands_in_order({ zeo }) {
        const output = zeo(["--help"]);
        assert.equal(output.status, 0, describe(output));
        assert.deepEqual(commandRows(output.stdout).map(row => row.trimStart().split(/\s+/)[0]), commandNames);
    },

    reports_version_and_build_identity({ zeo, lsp }) {
        const source = checkedIn("compiler/src/build_identity/build_identity.zeo");
        const version = /^pub const VERSION: Text = "([^"]+)";$/m.exec(source)?.[1];
        assert.ok(version, "source build identity has no version");
        assert.equal(success(zeo(["--version"])).trim(), `zeo ${version}`);
        const compiler = success(zeo(["--build-info"]));
        const server = success(lsp(["--build-info"]));
        assert.equal(lines(compiler)[0], `zeo ${version}`);
        assert.equal(lines(server)[0], `zeo-lsp ${version}`);
        const parser = lines(compiler).find(line => line.startsWith("manifest parser: "));
        assert.ok(parser, compiler);
        assert.equal(lines(server).find(line => line.startsWith("manifest parser: ")), parser);
        const surface = /^language surface: ([a-fA-F0-9]{12})\r?$/m.exec(compiler)?.[1];
        assert.ok(surface, compiler);
        assert.ok(lines(server).includes(`language surface: ${surface}`), server);
        includes(compiler, "executable: ");
        includes(server, "executable: ");
    },

    gives_command_options_and_identifies_unknown_commands({ zeo }) {
        for (const [command, expected] of [
            ["init", "empty"], ["check", "native C compiler"],
            ["map", "zeo map [SOURCE_OR_MANIFEST] [OPTIONS]"],
            ["show", "zeo show [SOURCE_OR_MANIFEST] <SYMBOL> [OPTIONS]"],
            ["lint", "--deny-warnings"], ["fmt", "--check"], ["test", "test_*"], ["run", "PROGRAM_ARGS"],
            ["serve", "--shutdown-addr"], ["guide", "zeo guide [TOPIC] [--format=human|json]"],
            ["explain", "zeo explain CODE|--list [--format=human|json]"], ["env", "Invoke-Expression"],
            ["setup", "--sdk-dir"], ["doctor", "receipt"], ["component", "WIT_WORLD"],
            ["build", "--profile"], ["emit-c", "native C compiler"], ["verify", "--proofs"],
            ["lock", "--package-cache"], ["fetch", "--package-cache"],
        ]) {
            const output = zeo([command, "--help"]);
            assert.equal(output.status, 0, describe(output));
            includes(output.stdout, expected, command);
        }
        const unknown = zeo(["frobnicate"]);
        assert.notEqual(unknown.status, 0, describe(unknown));
        includes(unknown.stderr, "unknown command 'frobnicate'");
        includes(unknown.stderr, "zeo --help");
    },

    explain_help_accepts_both_spellings_and_rejects_diagnostic_format({ zeo }) {
        const help = success(zeo(["explain", "--help"]));
        assert.equal(success(zeo(["explain", "-h"])), help);
        for (const args of [
            ["explain", "--help", "--diagnostic-format=json"],
            ["explain", "--diagnostic-format=compact", "-h"],
            ["explain", "-h", "--diagnostic-format", "human"],
        ]) failure(zeo(args), 2);
    },

    code_query_help_rejects_explicit_diagnostic_formats({ zeo }) {
        for (const command of ["map", "show"]) {
            const help = success(zeo([command, "--help"]));
            assert.equal(success(zeo([command, "-h"])), help);
            for (const args of [
                [command, "--help", "--diagnostic-format=json"],
                [command, "--diagnostic-format=compact", "-h"],
                [command, "-h", "--diagnostic-format", "human"],
            ]) includes(failure(zeo(args)), "--diagnostic-format is not supported with help");
        }
    },

    verification_subcommand_help_matches_command_help({ zeo }) {
        const help = success(zeo(["verify", "--help"]));
        for (const action of ["export", "check", "suggest"]) {
            for (const flag of ["--help", "-h"]) assert.equal(success(zeo(["verify", action, flag])), help, `${action} ${flag}`);
        }
    },

    verification_help_rejects_diagnostic_format_options({ zeo }) {
        for (const args of [
            ["verify", "export", "--help", "--diagnostic-format=json"],
            ["verify", "--diagnostic-format=json", "check", "-h"],
            ["verify", "suggest", "--diagnostic-format", "human", "--help"],
        ]) failure(zeo(args), 2);
    },

    verification_help_only_advertises_supported_options({ zeo, write }) {
        const output = zeo(["verify", "--help"]);
        assert.equal(output.status, 0, describe(output));
        write("input.zeo", "fn id(x: i32) -> i32 ensures(result == x) { return x; }\nfn main() -> i32 { return id(0); }\n");
        const options = [
            ["--platform PLATFORM", "--platform", "host"], ["--comptime-steps N", "--comptime-steps", "10"],
            ["--comptime-memory N", "--comptime-memory", "1048576"], ["--comptime-ms N", "--comptime-ms", "1000"],
        ];
        for (const [index, [helpToken, flag, value]] of options.entries()) {
            const probe = zeo(["verify", "export", "input.zeo", "--contracts", "-o", `out-${index}`, flag, value]);
            assert.equal(probe.status, output.stdout.includes(helpToken) ? 0 : 2, `${helpToken}\n${describe(probe)}`);
        }
    },

    wasm_subcommand_help_matches_command_help({ zeo }) {
        for (const command of ["setup", "doctor"]) {
            const help = zeo([command, "--help"]);
            for (const flag of ["--help", "-h"]) assert.equal(success(zeo([command, "wasm", flag])), help.stdout);
        }
    },

    wasm_doctor_explains_a_missing_explicit_installation({ zeo, path }) {
        const output = zeo(["doctor", "wasm"], { env: { ZEO_WASM_TOOLCHAIN_DIR: path("missing-wasm") } });
        assert.notEqual(output.status, 0, describe(output));
        includes(output.stderr, "zeo setup wasm");
    },
};

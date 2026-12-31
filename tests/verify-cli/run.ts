import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { root } from "../cli/support.ts";
import { checker } from "./checker.ts";
import { exports } from "./exports.ts";
import { models } from "./models.ts";
import { sourceLaws } from "./source-laws.ts";
import { windows, workspace, type Cases } from "./support.ts";

const cases: Cases = { ...sourceLaws, ...exports, ...checker, ...models };
const native = new Set([
    "inline_laws_discover_deterministically_and_keep_law_dependencies_out_of_builds",
    "paired_laws_discover_and_validate_in_the_selected_module",
    "paired_laws_reject_production_inputs_under_alternate_spellings",
    "package_law_targets_stay_out_of_ordinary_build_and_test_without_lean",
    "ordinary_compiler_runs_without_a_lean_installation",
    "exports_shared_library_targets_to_a_directory",
    "checked_native_parity_matches_the_proved_law_on_bounded_inputs",
    "checked_native_count_matches_proved_boundary_results",
    "borrowed_update_exports_without_lean_and_runs_with_checks",
    "sequence_search_native_and_export_agree_on_the_signature",
    "exports_large_array_literals_with_checked_native_parity",
    "exports_nested_array_literals_with_checked_native_parity",
    "paired_laws_recheck_standalone_discovery_before_publishing_success",
    "rejects_comptime_inputs_aliasing_verifier_outputs",
    "bounds_checker_resources_and_fails_closed_on_process_errors",
    "rejects_law_proof_comptime_and_installation_edits_during_validation",
    "serializes_attempts_and_withholds_success_while_checking",
    "rechecks_package_resolution_and_module_membership_before_success",
]);

function configureWindowsSdk() {
    const setup = spawnSync(process.execPath, [join(root, "scripts/dev.ts"), "env"], {
        cwd: root, encoding: "utf8", timeout: 30_000, killSignal: "SIGKILL",
        maxBuffer: 1024 * 1024, windowsHide: true,
    });
    assert.ok(!setup.error && setup.status === 0, `Windows SDK setup failed: ${setup.error ?? setup.stderr}`);
    const { PATH, Path, ...variables } = JSON.parse(setup.stdout);
    const configuredPath = PATH ?? Path;
    assert.ok(Array.isArray(configuredPath), "Windows SDK setup did not return PATH");
    Object.assign(process.env, variables, { PATH: configuredPath.join(delimiter) });
}

async function main(): Promise<number> {
    const { values } = parseArgs({ options: {
        compiler: { type: "string" }, list: { type: "boolean" }, case: { type: "string", multiple: true },
    } });
    const names = Object.keys(cases);
    assert.ok(names.length > 0, "verification CLI inventory is empty");
    if (values.list) {
        assert.equal(Object.keys(values).length, 1, "--list takes no other options");
        for (const name of names) console.log(name);
        return 0;
    }

    assert.ok(values.compiler, "--compiler PATH is required");
    const requested = values.case ?? [];
    assert.equal(new Set(requested).size, requested.length, "duplicate case names");
    for (const name of requested) assert.ok(Object.hasOwn(cases, name), `unknown case ${name}`);
    const selected = requested.length ? names.filter(name => requested.includes(name)) : names;
    assert.ok(selected.length > 0, "selection contains no runnable cases");

    const compiler = resolve(values.compiler);
    const digest = createHash("sha256").update(readFileSync(compiler)).digest("hex");
    console.log(`compiler SHA-256 ${digest} ${compiler}`);
    if (windows && selected.some(name => native.has(name))) configureWindowsSdk();
    process.env.ZEO_VERIFY_SEMANTICS ??= join(root, "verification", "lean");
    delete process.env.ZEO_VERIFY_TIMEOUT_MS;

    const suiteDeadline = performance.now() + 480_000;
    let passed = 0;
    let executed = 0;
    for (const name of selected) {
        const started = performance.now();
        if (started >= suiteDeadline) break;
        const deadline = Math.min(started + 120_000, suiteDeadline);
        const directory = mkdtempSync(join(tmpdir(), "zeo-verify-cli-"));
        executed++;
        try {
            await cases[name](workspace(compiler, directory, deadline));
            assert.ok(performance.now() <= deadline, "case deadline exceeded");
            passed++;
            console.log(`PASS ${name} (${Math.round(performance.now() - started)} ms)`);
        } catch (error) {
            const detail = error instanceof Error ? error.stack ?? error.message : String(error);
            console.error(`FAIL ${name}\n${detail.slice(0, 8_000)}`);
        } finally {
            rmSync(directory, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
        }
    }
    console.log(`${passed}/${selected.length} passed, ${executed} executed`);
    assert.ok(performance.now() < suiteDeadline, "verification CLI suite deadline exceeded");
    return passed === selected.length ? 0 : 1;
}

try {
    process.exitCode = await main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}

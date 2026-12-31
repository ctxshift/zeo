import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { root } from "../cli/support.ts";
import { checker } from "./checker.ts";
import { exports } from "./exports.ts";
import { models } from "./models.ts";
import { sourceLaws } from "./source-laws.ts";
import { windows, type Cases } from "./support.ts";
import { runCases, selectCases } from "./suite.ts";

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
    if (values.list) {
        assert.equal(Object.keys(values).length, 1, "--list takes no other options");
        for (const name of selectCases(cases, [])) console.log(name);
        return 0;
    }

    assert.ok(values.compiler, "--compiler PATH is required");
    const selected = selectCases(cases, values.case ?? []);

    const compiler = resolve(values.compiler);
    const digest = createHash("sha256").update(readFileSync(compiler)).digest("hex");
    console.log(`compiler SHA-256 ${digest} ${compiler}`);
    if (windows && selected.some(name => native.has(name))) configureWindowsSdk();
    process.env.ZEO_VERIFY_SEMANTICS ??= join(root, "verification", "lean");
    delete process.env.ZEO_VERIFY_TIMEOUT_MS;

    const { counts } = await runCases(compiler, cases, selected);
    return Number(counts.failed > 0);
}

try {
    process.exitCode = await main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}

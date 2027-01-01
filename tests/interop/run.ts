import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { configureLibclang } from "../../scripts/cli/runtime.ts";
import { c_boundaries } from "./c_boundaries.ts";
import { cpp_basics } from "./cpp_basics.ts";
import { cpp_classes_reuse } from "./cpp_classes_reuse.ts";
import { cpp_exceptions } from "./cpp_exceptions.ts";
import { native_artifacts } from "./native_artifacts.ts";
import { native_cross } from "./native_cross.ts";
import { configureWindowsSdk, macos, root, success, testContext, UnavailableCase, windows, type Suite } from "./support.ts";

const suites: Record<string, Suite> = {
    c_boundaries, cpp_basics, cpp_classes_reuse, cpp_exceptions, native_artifacts, native_cross,
};
const windowsCases = new Set([
    "reuses_validated_msvc_image_and_relinks_changed_native_input",
    "relinks_when_an_implicit_msvc_library_changes",
    "restores_import_library_when_the_dll_is_locked",
    "uppercase_source_alias_reports_duplicate_before_extension_error",
    "builds_distinct_kelvin_sign_and_ascii_c_filenames",
]);
const appleArmCases = new Set([
    "bounds_apple_static_generated_preprocessing",
    "reuses_editable_c_sources_across_checkouts_with_apple_debug_info",
    "reuses_editable_common_source_with_apple_sdk_headers",
    "revalidates_apple_sdk_lookups_in_relocated_c_include_roots",
    "preserves_apple_sdk_source_paths_in_file_macros",
    "keeps_apple_sdk_preprocessor_fallback_checkout_specific",
    "keeps_apple_sdk_objects_with_custom_assembler_headers_checkout_specific",
    "relinks_external_debug_object_after_timestamp_change_in_no_debug_build",
    "zig_matching_macos_target_uses_the_host_sdk",
    "zig_macos_retry_preserves_the_deployment_target_and_existing_image",
]);

function platformRestriction(name: string) {
    if (windowsCases.has(name)) return { host: "windows", applies: windows };
    if (appleArmCases.has(name)) return { host: "macos-arm64", applies: macos && process.arch === "arm64" };
    if (name === "macos_shared_library_loads_beside_its_consumer_and_rejects_undefined_symbols") {
        return { host: "macos", applies: macos };
    }
    if (name === "native_cross_build_does_not_publish_wrong_linker_output") return { host: "unix", applies: !windows };
    return { host: "all", applies: true };
}

const inventory = Object.entries(suites).flatMap(([suite, cases]) =>
    Object.entries(cases).map(([name, run]) => ({
        suite, id: `${suite}::${name}`, run, platform: platformRestriction(name),
        zig: suite === "native_cross" && name.startsWith("zig_"),
    })))
    .sort((a, b) => a.id.localeCompare(b.id));

async function main(): Promise<number> {
    const { values } = parseArgs({ options: {
        compiler: { type: "string" }, list: { type: "boolean" },
        suite: { type: "string", multiple: true }, case: { type: "string", multiple: true },
        zig: { type: "boolean" }, "all-platforms": { type: "boolean" },
    } });
    if (values.list) {
        assert.ok(Object.keys(values).every(key => key === "list" || key === "all-platforms"),
            "--list accepts only --all-platforms");
        for (const { id, platform, zig } of inventory) {
            if (!values["all-platforms"] && !platform.applies) continue;
            const host = values["all-platforms"] && platform.host !== "all" ? ` [${platform.host}]` : "";
            console.log(`${id}${host}${zig ? " [zig]" : ""}`);
        }
        return 0;
    }
    assert.ok(!values["all-platforms"], "--all-platforms requires --list");
    assert.ok(values.compiler, "--compiler PATH is required");
    const requestedSuites = values.suite ?? [];
    const requestedCases = values.case ?? [];
    const filters = [...requestedSuites, ...requestedCases];
    assert.equal(filters.length, new Set(filters).size, "duplicate selection");
    for (const suite of requestedSuites) assert.ok(Object.hasOwn(suites, suite), `unknown suite ${suite}`);
    for (const id of requestedCases) {
        const entry = inventory.find(candidate => candidate.id === id);
        assert.ok(entry, `unknown case ${id}`);
        assert.ok(entry.platform.applies, `${id} requires ${entry.platform.host}`);
        assert.equal(entry.zig, !!values.zig, `${id} belongs to the ${entry.zig ? "Zig (--zig)" : "default"} lane`);
    }
    const selected = inventory.filter(({ suite, id, platform, zig }) =>
        platform.applies && zig === !!values.zig &&
        (filters.length === 0 || requestedSuites.includes(suite) || requestedCases.includes(id)));
    assert.ok(selected.length, "selection contains no runnable cases");

    const compiler = realpathSync(resolve(values.compiler));
    console.log(`compiler SHA-256 ${createHash("sha256").update(readFileSync(compiler)).digest("hex")} ${compiler}`);
    configureLibclang();
    if (windows) configureWindowsSdk();
    // A host SDK override can change Zig's cross-target link inputs.
    if (macos && !values.zig && process.env.SDKROOT === undefined) {
        const sdk = testContext(compiler, root, performance.now() + 30_000)
            .execute("xcrun", ["--sdk", "macosx", "--show-sdk-path"]);
        success(sdk);
        const sdkRoot = sdk.stdout.trim();
        assert.ok(isAbsolute(sdkRoot), `xcrun did not return an absolute macOS SDK path: ${sdk.stdout}`);
        process.env.SDKROOT = sdkRoot;
    }
    const probe = join(root, "tests/fixtures/test_layout/src/app/counter.zeo");
    const probeContext = testContext(compiler, root, performance.now() + 30_000);
    const compilerProbe = probeContext.zeo(["source", probe]);
    success(compilerProbe);
    assert.equal(compilerProbe.stdout, readFileSync(probe, "utf8"), "expected the self-hosted source stage");
    assert.equal(compilerProbe.stderr, "", "expected a clean self-hosted source probe");
    if (values.zig) {
        const zig = process.env.ZEO_TEST_ZIG;
        assert.ok(zig, "--zig requires ZEO_TEST_ZIG to name the Zig executable");
        const version = probeContext.execute(zig, ["version"]);
        success(version);
        console.log(`Zig ${version.stdout.trim()} (${zig})`);
    }

    const suiteDeadline = performance.now() + 900_000;
    let passed = 0;
    let skipped = 0;
    let finished = 0;
    for (const { id, run } of selected) {
        if (performance.now() >= suiteDeadline) break;
        const start = performance.now();
        const deadline = Math.min(start + (values.zig ? 300_000 : 120_000), suiteDeadline);
        // The formatter rejects source paths that traverse a symlink, including macOS /var.
        const directory = realpathSync(mkdtempSync(join(tmpdir(), "zeo-interop-")));
        try {
            await run(testContext(compiler, directory, deadline));
            assert.ok(performance.now() <= deadline, "case deadline exceeded");
            passed++;
            console.log(`PASS ${id} (${Math.round(performance.now() - start)} ms)`);
        } catch (error) {
            if (error instanceof UnavailableCase) {
                skipped++;
                console.log(`SKIP ${id} (${error.message})`);
            } else {
                console.error(`FAIL ${id}\n${error instanceof Error ? error.stack : error}`);
            }
        } finally {
            finished++;
            rmSync(directory, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
        }
    }
    console.log(`${passed}/${selected.length} passed, ${finished - passed - skipped} failed, ${skipped} skipped, ${selected.length - finished} unexecuted`);
    assert.ok(finished === selected.length && performance.now() <= suiteDeadline, "interop suite deadline exceeded");
    return passed === selected.length ? 0 : 1;
}

try {
    process.exitCode = await main();
} catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
}

import assert from "node:assert/strict";
import { existsSync, unlinkSync } from "node:fs";
import { testCase, describe } from "./harness.ts";
import { array, range } from "./values.ts";

testCase("workspace_targets::multi_target_manifest_selects_open_document_target", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        'manifest-version = 1\n[package]\nname = "editor-trial"\nversion = "0.1.0"\nsource-root = "src"\n[targets.app]\nkind = "executable"\nroot-module = "app"\n[targets.test_app]\nkind = "executable"\nroot-module = "tests.app"\n',
    );
    project.write("src/app/main.zeo", "fn main() -> i32 { return 0; }");
    project.write("src/tests/app/main.zeo", 'test "bad type" { if 1 {} }');
    const uri = project.uri("src/app/main.zeo");
    const client = await t.client();
    client.open(uri, "fn main() -> i32 { return 0; }");
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    const test_uri = project.uri("src/tests/app/main.zeo");
    client.notify("textDocument/didOpen", {
        textDocument: { uri: test_uri, version: 1, text: 'test "bad type" { if 1 {} }' },
    });
    const diagnostics = await client.diagnostics(test_uri, 1);
    assert.ok(describe(diagnostics).includes("expected bool, found"), describe(diagnostics));
    await client.shutdown();
});

testCase("workspace_targets::multi_target_manifest_selects_target_importing_shared_document", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'editor-trial'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.first]\nkind = 'executable'\nroot-module = 'tests.first'\nintegration-test = true\n[targets.second]\nkind = 'executable'\nroot-module = 'tests.second'\nintegration-test = true\n",
    );
    project.write("src/tests/first/first.zeo", 'test "first" {  }');
    project.write(
        "src/tests/second/second.zeo",
        'use shared; test "second" { if !(shared.value() == 42) { return Result.Err(1); } }',
    );
    const source = "pub fn value() -> i32 { return true; }";
    project.write("src/shared/shared.zeo", source);
    const uri = project.uri("src/shared/shared.zeo");
    const client = await t.client();
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.ok(describe(diagnostics).includes("expected i32, found bool"), describe(diagnostics));
    assert.ok(!describe(diagnostics).includes("select a manifest target"));
    await client.shutdown();
});

testCase("workspace_targets::multi_target_manifest_analyzes_unreferenced_unit_module", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'editor-trial'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.first]\nkind = 'executable'\nroot-module = 'tests.first'\nintegration-test = true\n[targets.second]\nkind = 'executable'\nroot-module = 'tests.second'\nintegration-test = true\n",
    );
    project.write("src/tests/first/first.zeo", 'test "first" {  }');
    project.write("src/tests/second/second.zeo", 'test "second" {  }');
    const source = "fn value() -> i32 { return true; }";
    project.write("src/standalone/standalone.zeo", source);
    const uri = project.uri("src/standalone/standalone.zeo");
    const client = await t.client();
    client.open(uri, source);
    const diagnostics = await client.diagnostics(uri, 1);
    assert.ok(describe(diagnostics).includes("expected i32, found bool"), describe(diagnostics));
    assert.ok(!describe(diagnostics).includes("select a manifest target"));
    await client.shutdown();
});

testCase("workspace_targets::multi_target_manifest_analyzes_unit_sidecar_without_entry_errors", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'editor-trial'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.integration]\nkind = 'executable'\nroot-module = 'tests.integration'\nintegration-test = true\n[targets.other]\nkind = 'executable'\nroot-module = 'tests.other'\nintegration-test = true\n",
    );
    project.write("src/tests/integration/integration.zeo", 'test "integration" {  }');
    project.write("src/tests/other/other.zeo", 'test "other" {  }');
    project.write("src/standalone/standalone.zeo", "fn value() -> i32 { return 42; }");
    const sidecar = 'test "private helper" { if !(value() == 42) { return Result.Err(1); } }';
    project.write("src/standalone/standalone_test.zeo", sidecar);
    const uri = project.uri("src/standalone/standalone_test.zeo");
    const client = await t.client();
    client.open(uri, sidecar);
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    await client.shutdown();
});

testCase(
    "workspace_targets::unsaved_imports_restore_disk_on_close_without_spurious_entry_errors",
    async (t) => {
        const project = t.workspace("zeo lsp ü");
        const main = project.uri("main.zeo");
        const helper = project.uri("helper/value.zeo");
        project.write("helper/value.zeo", "pub fn value() -> i32 { return true; }");
        const client = await t.client();
        client.notify("textDocument/didOpen", {
            textDocument: {
                uri: main,
                version: 1,
                text: "use helper; fn main() -> i32 { return helper.value(); }",
            },
        });
        while (true) {
            const message = await client.receive();
            if (message.params?.uri === helper) {
                assert.ok(array(message.params?.diagnostics).length > 0);
                break;
            }
        }
        client.notify("textDocument/didOpen", {
            textDocument: { uri: helper, version: 1, text: "pub fn value() -> i32 { return 42; }" },
        });
        assert.deepEqual(await client.diagnostics(helper, 1), []);
        client.notify("textDocument/didClose", { textDocument: { uri: helper } });
        while (true) {
            const message = await client.receive();
            if (message.params?.uri === helper && message.params?.["version"] === undefined) {
                assert.ok(array(message.params?.diagnostics).length > 0);
                break;
            }
        }
        unlinkSync(project.join("helper/value.zeo"));
        client.notify("workspace/didChangeWatchedFiles", { changes: [{ uri: helper, type: 3 }] });
        let cleared = false;
        let missing = false;
        while (!cleared || !missing) {
            const message = await client.receive();
            if (message.params?.uri === helper) {
                assert.deepEqual(message.params?.diagnostics, []);
                cleared = true;
            }
            if (message.params?.uri === main && array(message.params?.diagnostics).length > 0) {
                missing = true;
            }
        }
        await client.shutdown();
        assert.ok(!existsSync(project.join(".zeo-cache")));
    },
);

testCase("workspace_targets::unsaved_diagnostics_use_utf16_and_clear_after_fix", async (t) => {
    const client = await t.client();
    const uri = "untitled:unicode.zeo";
    client.open(uri, "// 🦀\r\nfn main() -> i32 { /* 🦀 */ return true; }");
    const diagnostics = await client.diagnostics(uri, 1);
    assert.equal(array(diagnostics).length, 1);
    assert.deepEqual(diagnostics[0].range.start, { line: 1, character: 35 });
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: "fn main() -> i32 { return 42; }" }],
    });
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    await client.shutdown();
});

testCase("workspace_targets::workspace_targets_are_isolated_and_removal_clears_diagnostics", async (t) => {
    const small = t.workspace("zeo lsp ü");
    const large = t.workspace("zeo lsp ü");
    const small_root = small.uri("");
    const large_root = large.uri("");
    const client = await t.client({
        capabilities: {},
        workspaceFolders: [{ uri: small_root }, { uri: large_root }],
        initializationOptions: {
            projects: { [small_root]: { pointerBits: 16 }, [large_root]: { pointerBits: 64 } },
        },
    });
    const source = "fn main() -> i32 { const value: usize = 70000; return 42; }";
    const small_uri = small.uri("main.zeo");
    const large_uri = large.uri("main.zeo");
    client.notify("textDocument/didOpen", { textDocument: { uri: small_uri, version: 1, text: source } });
    assert.ok((await client.diagnostics(small_uri, 1)).length > 0);
    client.notify("textDocument/didOpen", { textDocument: { uri: large_uri, version: 1, text: source } });
    assert.deepEqual(await client.diagnostics(large_uri, 1), []);
    client.notify("workspace/didChangeWorkspaceFolders", {
        event: { removed: [{ uri: small_root }], added: [] },
    });
    while (true) {
        const message = await client.receive();
        if (message.params?.uri === small_uri && message.params?.["version"] === undefined) {
            assert.deepEqual(message.params?.diagnostics, []);
            break;
        }
    }
    await client.shutdown();
});

testCase("workspace_targets::an_imported_workspace_still_uses_its_own_target_settings", async (t) => {
    const app = t.workspace("zeo lsp ü");
    const dependency = t.workspace("zeo lsp ü");
    dependency.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n",
    );
    const source =
        "pub fn value() -> i32 { const big: usize = 70000; return 42; } fn main() -> i32 { return value(); }";
    dependency.write("src/main.zeo", source);
    app.write(
        "package.toml",
        `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = '.'
[targets.app]
kind = 'executable'
root-module = ''
[dependencies.dep]
path = ${JSON.stringify(dependency.root)}
`,
    );
    const main = "use dep; fn main() -> i32 { return dep.value(); }";
    app.write("main.zeo", main);
    for (const project of [app, dependency]) {
        const output = t.compiler(["lock", project.join("package.toml")]);
        assert.ok(output.status === 0, describe(output.stderr));
    }
    const app_root = app.uri("");
    const dep_root = dependency.uri("");
    const app_uri = app.uri("main.zeo");
    const dep_uri = dependency.uri("src/main.zeo");
    const client = await t.client({
        capabilities: {},
        workspaceFolders: [{ uri: app_root }, { uri: dep_root }],
        initializationOptions: {
            projects: { [app_root]: { pointerBits: 64 }, [dep_root]: { pointerBits: 16 } },
        },
    });
    client.notify("textDocument/didOpen", { textDocument: { uri: app_uri, version: 1, text: main } });
    assert.deepEqual(await client.diagnostics(app_uri, 1), []);
    client.notify("textDocument/didOpen", { textDocument: { uri: dep_uri, version: 1, text: source } });
    const diagnostics = await client.diagnostics(dep_uri, 1);
    assert.ok(describe(diagnostics).includes("outside usize range"), describe(diagnostics));
    await client.shutdown();
});

testCase("workspace_targets::newest_dependency_version_wins_and_outdated_changes_are_ignored", async (t) => {
    const project = t.workspace("zeo lsp ü");
    const main = project.uri("main.zeo");
    const helper = project.uri("helper/value.zeo");
    const client = await t.client();
    client.notify("textDocument/didOpen", {
        textDocument: {
            uri: main,
            version: 1,
            text: "use helper; fn main() -> i32 { return helper.value(); }",
        },
    });
    client.notify("textDocument/didOpen", {
        textDocument: { uri: helper, version: 1, text: "pub fn value() -> i32 { return true; }" },
    });
    assert.ok((await client.diagnostics(helper, 1)).length > 0);
    for (const version of range(2, 40)) {
        client.notify("textDocument/didChange", {
            textDocument: { uri: helper, version },
            contentChanges: [{ text: "pub fn value() -> i32 { return false; }" }],
        });
    }
    client.notify("textDocument/didChange", {
        textDocument: { uri: helper, version: 40 },
        contentChanges: [{ text: "pub fn value() -> i32 { return 42; }" }],
    });
    client.notify("textDocument/didChange", {
        textDocument: { uri: helper, version: 39 },
        contentChanges: [{ text: "pub fn value() -> i32 { return false; }" }],
    });
    assert.deepEqual(await client.diagnostics(helper, 40), []);
    client.notify("workspace/didChangeWatchedFiles", { changes: [] });
    assert.deepEqual(await client.diagnostics(helper, 40), []);
    await client.shutdown();
});

testCase("workspace_targets::watched_inputs_reload_and_project_errors_do_not_write_files", async (t) => {
    const project = t.workspace("zeo lsp ü");
    project.write("choice.txt", "true");
    const uri = project.uri("main.zeo");
    const root = project.uri("");
    const client = await t.client({
        capabilities: {},
        rootUri: root,
        initializationOptions: { comptimeInputs: { choice: "choice.txt" } },
    });
    client.open(uri, "use intrinsic; fn main() -> i32 { return intrinsic.comptime.input.choice(); }");
    assert.ok((await client.diagnostics(uri, 1)).length > 0);
    project.write("choice.txt", "42");
    client.notify("workspace/didChangeWatchedFiles", {
        changes: [{ uri: project.uri("choice.txt"), type: 2 }],
    });
    assert.deepEqual(await client.diagnostics(uri, 1), []);
    project.write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\nmissing = { path = 'missing' }\n",
    );
    client.notify("workspace/didChangeWatchedFiles", {
        changes: [{ uri: project.uri("package.toml"), type: 1 }],
    });
    const missing = await client.diagnostics(uri, 1);
    assert.ok(describe(missing).includes("lockfile"), describe(missing));
    await client.shutdown();
    assert.ok(!existsSync(project.join("package.lock")));
    assert.ok(!existsSync(project.join(".zeo-packages")));
    assert.ok(!existsSync(project.join(".zeo-cache")));
});

testCase("workspace_targets::ownership_related_locations_and_close_clearing_use_editor_uri", async (t) => {
    const client = await t.client();
    const uri = "untitled:ownership.zeo";
    client.open(
        uri,
        "use intrinsic; resource struct Thing { value: i32 }\r\nfn main() -> i32 { const value = Thing { value: 1 }; intrinsic.ownership.leak(move value); return value.value; }",
    );
    const diagnostics = await client.diagnostics(uri, 1);
    const related = array(diagnostics).flatMap((d) => array(d.relatedInformation));
    assert.ok(related.length > 0, describe(diagnostics));
    assert.ok(related.every((label) => label.location.uri === uri));
    client.close(uri);
    while (true) {
        const message = await client.receive();
        if (message.params?.uri === uri) {
            assert.deepEqual(message.params?.diagnostics, []);
            break;
        }
    }
    await client.shutdown();
});

testCase("workspace_targets::comptime_is_bounded_and_server_recovers_from_an_invalid_program", async (t) => {
    const client = await t.client({ capabilities: {}, initializationOptions: { comptimeSteps: 100 } });
    const uri = "untitled:loop.zeo";
    client.open(
        uri,
        "use intrinsic; fn loop_forever() -> i32 { while true {} return 0; } fn main() -> i32 { return intrinsic.comptime.eval(loop_forever()); }",
    );
    const diagnostics = await client.diagnostics(uri, 1);
    assert.ok(describe(diagnostics).includes("limit"), describe(diagnostics));
    client.notify("textDocument/didChange", {
        textDocument: { uri, version: 2 },
        contentChanges: [{ text: "fn main() -> i32 { return 0; }" }],
    });
    assert.deepEqual(await client.diagnostics(uri, 2), []);
    await client.shutdown();
});

testCase(
    "workspace_targets::shared_module_prefers_host_target_and_respects_explicit_freestanding_wasm",
    async (t) => {
        const project = t.workspace("zeo lsp ü");
        project.write(
            "package.toml",
            "manifest-version = 1\n[package]\nname = 'typhon'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.typhon]\nkind = 'static-library'\nroot-module = 'typhon'\n[targets.wasm32]\nkind = 'shared-library'\nplatform = 'wasm32-freestanding'\nroot-module = 'typhon'\n[targets.wasm64]\nkind = 'shared-library'\nplatform = 'wasm64-freestanding'\nroot-module = 'typhon'\n",
        );
        const mod_source =
            "use intrinsic;\nexport C fn answer() -> i32 {\n    comptime if (intrinsic.comptime.is_wasm()) {\n        return 32;\n    }\n    return 64;\n}\n";
        const test_source =
            'use intrinsic;\ntest "host sidecar fs check" {\n    const sz = intrinsic.fs.stat_size("missing");\n    match sz { _ => {} }\n}\n';
        project.write("src/typhon/mod.zeo", mod_source);
        project.write("src/typhon/mod_test.zeo", test_source);
        const mod_uri = project.uri("src/typhon/mod.zeo");
        const test_uri = project.uri("src/typhon/mod_test.zeo");
        const root = project.uri("");
        const host_client = await t.client({ capabilities: {}, rootUri: root });
        host_client.notify("textDocument/didOpen", {
            textDocument: { uri: mod_uri, version: 1, text: mod_source },
        });
        assert.deepEqual(await host_client.diagnostics(mod_uri, 1), []);
        host_client.notify("textDocument/didOpen", {
            textDocument: { uri: test_uri, version: 1, text: test_source },
        });
        assert.deepEqual(await host_client.diagnostics(test_uri, 1), []);
        await host_client.shutdown();
        const wasm_client = await t.client({
            capabilities: {},
            rootUri: root,
            initializationOptions: { target: "wasm32" },
        });
        wasm_client.notify("textDocument/didOpen", {
            textDocument: { uri: mod_uri, version: 1, text: mod_source },
        });
        assert.deepEqual(await wasm_client.diagnostics(mod_uri, 1), []);
        await wasm_client.shutdown();
    },
);

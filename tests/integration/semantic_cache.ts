import assert from "node:assert/strict";
import { rmSync, statSync, readdirSync, existsSync, readFileSync } from "node:fs";
import { read, succeed, reject, lines, writeSource, type Context, type Output } from "./support.ts";
import { cacheEntries, count, timing } from "./cache-report.ts";
import type { Suite } from "./run.ts";

type Workspace = ReturnType<Context["workspace"]>;

function manifest(workspace: Workspace): void {
    workspace.write("app/package.toml", "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n");
}

function cachedCommand(context: Context, workspace: Workspace, command: "build" | "emit-c", run: number, timeoutMs?: number) {
    return context.zeo([command, workspace.path("app/package.toml"), "-o",
        workspace.path(command === "build" ? `out-${run}.exe` : `out-${run}`), "--cache-dir",
        workspace.path("cache"), "--target", "app", "--timings", ...(command === "emit-c" ? ["--explain"] : [])], { timeoutMs });
}

function buildCached(context: Context, workspace: Workspace, run: number) {
    return cachedCommand(context, workspace, "build", run);
}

function emitCached(context: Context, workspace: Workspace, run: number) {
    return cachedCommand(context, workspace, "emit-c", run);
}

function runCached(context: Context, workspace: Workspace, run: number) {
    return context.run(workspace.path(`out-${run}.exe`)).status;
}

function measureCached(context: Context, workspace: Workspace, run: number) {
    const result = emitCached(context, workspace, run);
    succeed(result);
    return timing(result);
}

function diagnostic(result: Output): string {
    return lines(result.stderr).filter(line =>
        !line.startsWith("load:") && !line.startsWith("check:") && !line.includes('"kind":"zeo.timings.v1"'),
    ).join("\n");
}

function managedFiles(workspace: Workspace): number {
    const buckets = ["parsed", "checked", "checked-units", "semantic-state", "semantic-units",
        "source-manifests", "codegen", "generated", "objects", "links", "object-closures",
        "link-closures", "wasm-components", "cpp-import", "cpp-objects", "cpp-source-objects"];
    return buckets.reduce((count, bucket) => {
        const directory = workspace.path(`cache/${bucket}`);
        return count + (existsSync(directory) ? readdirSync(directory, { recursive: true, withFileTypes: true })
            .filter(entry => entry.isFile()).length : 0);
    }, 0);
}

export const cases: Suite = {
    contract_changes_and_incomplete_dependency_edges_fail_closed: {
        referenceOnly: "uses the Rust cache mutator to remove one dependency edge from a valid Rust semantic snapshot",
    },
    malformed_and_stale_semantic_facts_fail_closed_across_semantic_categories: {
        referenceOnly: "uses the Rust cache mutator to change individual facts inside Rust semantic snapshots",
    },
    private_edit_rechecks_real_function_units_and_reuses_unrelated_bodies(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/main.zeo", "fn main() -> i32 { return answer() + unrelated(); }");
        workspace.write("app/helpers.zeo", "fn answer() -> i32 { return 20; } fn unrelated() -> i32 { return 22; }");
        const cold = measureCached(context, workspace, 0);
        assert.equal(count(cold, "semantic_units_rechecked"), 3);
        assert.equal(count(cold, "semantic_units_reused"), 0);
        assert.equal(count(measureCached(context, workspace, 1), "checker_invocations"), 0);

        workspace.write("app/helpers.zeo", "fn answer() -> i32 { return 21; } fn unrelated() -> i32 { return 22; }");
        const edited = measureCached(context, workspace, 2);
        assert.equal(count(edited, "semantic_units_rechecked"), 1);
        assert.equal(count(edited, "semantic_units_reused"), 2);
        assert.equal(count(edited, "checker_invocations"), 1);

        const shards = cacheEntries(workspace.path("cache/checked-units"), ".bin");
        for (const path of shards) writeSource(path, "corrupt checked unit");
        assert.equal(count(measureCached(context, workspace, 3), "checker_invocations"), 1);
        assert.equal(count(measureCached(context, workspace, 4), "checker_invocations"), 0);
    },
    cache_prunes_oldest_unpinned_entries_under_configured_limits(context) {
        const workspace = context.workspace();
        manifest(workspace);
        const emit = (label: string, env: Record<string, string>) => {
            const output = context.zeo(["emit-c", workspace.path("app/package.toml"), "-o", workspace.path(label),
                "--cache-dir", workspace.path("cache"), "--target", "app", "--timings"], { env });
            succeed(output);
            return count(timing(output), "cache_entries_evicted");
        };
        let evicted = 0;
        for (let revision = 0; revision < 6; revision++) {
            workspace.write("app/main.zeo", `fn main() -> i32 { return ${40 + revision}; }`);
            evicted += emit(`out-entry-${revision}`, { ZEO_CACHE_MAX_ENTRIES: "12" });
            const managed = managedFiles(workspace);
            assert.ok(managed <= 12, `cache exceeded entry cap: ${managed}`);
        }
        assert.ok(evicted > 0, "expected entry-cap eviction across revisions");
        workspace.write("app/main.zeo", "fn main() -> i32 { return 42; }");
        assert.ok(emit("out-byte-cap", { ZEO_CACHE_MAX_BYTES: "2048" }) > 0, "expected byte-cap eviction");
        succeed(buildCached(context, workspace, 99));
        assert.equal(runCached(context, workspace, 99), 42);
    },
    reuses_unchanged_c_units_without_reading_generated_c(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/main.zeo", "fn main() -> i32 { return answer() + 22; }");
        workspace.write("app/helper.zeo", "fn answer() -> i32 { return 20; }");
        const cold = buildCached(context, workspace, 0);
        succeed(cold);
        assert.equal(count(timing(cold), "c_units_emitted"), 2);
        assert.equal(runCached(context, workspace, 0), 42);
        const warm = buildCached(context, workspace, 1);
        succeed(warm);
        const warm_timing = timing(warm);
        assert.equal(count(warm_timing, "c_units_reused"), 2);
        assert.equal(count(warm_timing, "c_units_emitted"), 0);
        const native_object_reuse = count(warm_timing, "reused_objects") === 2;
        assert.ok(native_object_reuse || (!(process.platform === "win32") && !(process.platform === "linux")), `validated Windows and Linux toolchains must reuse native objects: ${warm_timing}`);
        assert.equal(count(warm_timing, "generated_c_probes"), (native_object_reuse ? 0 : 2));
        assert.equal(runCached(context, workspace, 1), 42);
        // Portable emit-c can publish a separate index. Damage only the native snapshot here.
        const indexes = cacheEntries(workspace.path("cache/codegen"), ".index");
        assert.equal(indexes.length, 1);
        const proofs = cacheEntries(workspace.path("cache/generated"), ".proof");
        assert.equal(proofs.length, 2);
        writeSource(indexes[0], "corrupt index");
        writeSource(proofs[0], "corrupt proof");
        const repaired_metadata = buildCached(context, workspace, 6);
        succeed(repaired_metadata);
        const recovery = timing(repaired_metadata);
        assert.equal(count(recovery, "source_manifest_hits"), 1);
        assert.equal(count(recovery, "c_units_emitted"), 1);
        assert.equal(count(recovery, "c_units_reused"), 1);
        assert.equal(runCached(context, workspace, 6), 42);
        const restored = buildCached(context, workspace, 7);
        succeed(restored);
        const restoredTiming = timing(restored);
        assert.equal(count(restoredTiming, "checker_invocations"), 0);
        assert.equal(count(restoredTiming, "c_units_emitted"), 0);
        assert.equal(count(restoredTiming, "c_units_reused"), 2);
        assert.equal(runCached(context, workspace, 7), 42);
        const emitted = emitCached(context, workspace, 2);
        succeed(emitted);
        for (const entry of cacheEntries(workspace.path("out-2"), ".c")) {
            assert.ok(statSync(entry).size > 0);
        }
        workspace.write("app/helper.zeo", "fn answer() -> i32 { return 21; }");
        const edited = buildCached(context, workspace, 3);
        succeed(edited);
        assert.equal(count(timing(edited), "c_units_emitted"), 1);
        assert.equal(count(timing(edited), "c_units_reused"), 1);
        assert.equal(count(timing(edited), "compiled_objects"), (native_object_reuse ? 1 : 2));
        assert.equal(runCached(context, workspace, 3), 43);
        const payloads = cacheEntries(workspace.path("cache/generated"), ".c")
            .map(path => ({ path, bytes: readFileSync(path) }));
        for (const { path: entry } of payloads) {
            writeSource(entry, "corrupt C");
        }
        const intact_objects = buildCached(context, workspace, 4);
        succeed(intact_objects);
        const regenerated = timing(intact_objects);
        assert.equal(count(regenerated, "c_units_emitted"), 2);
        assert.equal(count(regenerated, "c_units_reused"), 0);
        assert.equal(payloads.filter(({ path, bytes }) => readFileSync(path).equals(bytes)).length, 2);
        assert.equal(count(regenerated, "reused_objects"), native_object_reuse ? 2 : 0);
        assert.equal(count(regenerated, "compiled_objects"), native_object_reuse ? 0 : 2);
        assert.equal(runCached(context, workspace, 4), 43);
        for (const entry of cacheEntries(workspace.path("cache/objects"), ".obj")) {
            writeSource(entry, "corrupt object");
        }
        const repaired = buildCached(context, workspace, 5);
        succeed(repaired);
        const rebuilt = timing(repaired);
        assert.equal(count(rebuilt, "c_units_reused"), 2);
        assert.equal(count(rebuilt, "c_units_emitted"), 0);
        assert.equal(count(rebuilt, "compiled_objects"), 2);
        assert.equal(count(rebuilt, "reused_objects"), 0);
        assert.equal(runCached(context, workspace, 5), 43);
    },
    invalidates_codegen_for_global_contracts_and_external_frames(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/main.zeo", "fn main() -> i32 { const future = work(40); var storage = intrinsic.task.storage(work); const running = intrinsic.task.start(&mut storage, move future); return intrinsic.task.run(move running); }");
        workspace.write("app/worker.zeo", "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); return value + 2; }");
        const cold = buildCached(context, workspace, 0);
        succeed(cold);
        assert.equal(runCached(context, workspace, 0), 42);
        workspace.write("app/worker.zeo", "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); const result = value + 2; return result; }");
        const frame = buildCached(context, workspace, 1);
        succeed(frame);
        assert.equal(count(timing(frame), "c_units_emitted"), 2);
        assert.equal(runCached(context, workspace, 1), 42);
        workspace.write("app/worker.zeo", "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); const result = value + 2; return result; } struct Extra { value: i32 } fn unused(value: i32) -> i32 { return value; }");
        const layout = buildCached(context, workspace, 2);
        succeed(layout);
        const layout_timing = timing(layout);
        assert.equal(count(layout_timing, "c_units_emitted"), 1);
        assert.equal(count(layout_timing, "c_units_reused"), 1);
        assert.equal(runCached(context, workspace, 2), 42);
        workspace.write("app/worker.zeo", "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); const result = value + 2; return result; } struct Extra { value: i32 } fn unused(value: i64) -> i64 { return value; }");
        const signature = buildCached(context, workspace, 3);
        succeed(signature);
        const signature_timing = timing(signature);
        assert.equal(count(signature_timing, "c_units_emitted"), 1);
        assert.equal(count(signature_timing, "c_units_reused"), 1);
        assert.equal(runCached(context, workspace, 3), 42);
        const options = context.zeo(["build", workspace.path("app/package.toml"), "-o", workspace.path("out-4.exe"), "--cache-dir", workspace.path("cache"), "--target", "app", "--runtime-checks", "off", "--timings"]);
        succeed(options);
        assert.equal(count(timing(options), "c_units_emitted"), 2);
        assert.equal(runCached(context, workspace, 4), 42);
        workspace.write("app/main.zeo", "fn main() -> i32 { return make().value; }");
        workspace.write("app/worker.zeo", "struct Payload { value: i32 } fn make() -> Payload { return Payload { value: 42 }; }");
        const initial_payload = buildCached(context, workspace, 5);
        succeed(initial_payload);
        assert.equal(runCached(context, workspace, 5), 42);
        workspace.write("app/worker.zeo", "struct Payload { pad: i32, value: i32 } fn make() -> Payload { return Payload { pad: 0, value: 42 }; }");
        const referenced_layout = buildCached(context, workspace, 6);
        succeed(referenced_layout);
        assert.equal(count(timing(referenced_layout), "c_units_emitted"), 2);
        assert.equal(runCached(context, workspace, 6), 42);
    },
    invalidates_specialized_and_comptime_codegen(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/main.zeo", "fn main() -> i32 { return id::<i32>(20) + intrinsic.comptime.eval(base()); }");
        workspace.write("app/helper.zeo", "fn base() -> i32 { return 22; } fn id<T>(value: T) -> T { return move value; }");
        const cold = buildCached(context, workspace, 0);
        succeed(cold);
        assert.equal(runCached(context, workspace, 0), 42);
        workspace.write("app/helper.zeo", "fn base() -> i32 { return 22; } fn id<T>(value: T) -> T { const copy = move value; return move copy; }");
        const specialized = buildCached(context, workspace, 1);
        succeed(specialized);
        assert.ok(count(timing(specialized), "c_units_emitted") >= 2);
        assert.equal(runCached(context, workspace, 1), 42);
        workspace.write("app/helper.zeo", "fn base() -> i32 { return 23; } fn id<T>(value: T) -> T { const copy = move value; return move copy; }");
        const comptime = buildCached(context, workspace, 2);
        succeed(comptime);
        assert.ok(count(timing(comptime), "c_units_emitted") >= 2);
        assert.equal(runCached(context, workspace, 2), 43);
    },
    reuses_a_lease_backed_raw_slice_body_after_a_caller_edit(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/view.zeo", `
use intrinsic;
fn byte_view<'a>(owner: &'a u8) -> Slice<'a> {
    unsafe {
        const lease = intrinsic.mem.lease(owner);
        return intrinsic.mem.slice_from_raw(lease, intrinsic.mem.raw_ref(owner), 1);
    }
}
`);
        for (const [run, value] of [41, 42].entries()) {
            workspace.write("app/main.zeo", `use intrinsic; fn main() -> i32 { const value: u8 = ${value}; const bytes = byte_view(&value); return intrinsic.num.assert_exact(i32, bytes[0]); }`);
            const built = buildCached(context, workspace, run);
            succeed(built);
            assert.equal(runCached(context, workspace, run), value);
            if (run === 1) {
                assert.equal(count(timing(built), "semantic_units_reused"), 1);
            }
        }
    },
    private_implementation_body_edit_rechecks_its_generated_unit(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/main.zeo", "struct Value{value:i32}interface Read{fn read(value:&Self)->i32;}impl Read for Value{fn read(value:&Self)->i32{return 20;}}fn unrelated()->i32{return 22;}fn main()->i32{return unrelated();}");
        measureCached(context, workspace, 0);
        workspace.write("app/main.zeo", "struct Value{value:i32}interface Read{fn read(value:&Self)->i32;}impl Read for Value{fn read(value:&Self)->i32{return 21;}}fn unrelated()->i32{return 22;}fn main()->i32{return unrelated();}");
        const edited = measureCached(context, workspace, 1);
        assert.equal(count(edited, "generic_validations_reused"), 1);
        assert.equal(count(edited, "semantic_units_rechecked"), 1);
        assert.equal(count(edited, "semantic_units_reused"), 2);
    },
    generic_validation_rechecks_changed_lookup_and_default_body_inputs(context) {
        for (const [initial, invalid, expected] of [["fn helper()->i32{return 42;}fn unused<T>()->i32{return helper();}fn main()->i32{return 0;}", "fn helper()->bool{return true;}fn unused<T>()->i32{return helper();}fn main()->i32{return 0;}", "expected i32, found bool"], ["interface I{fn get(value:&Self)->i32{return 42;}}fn main()->i32{return 0;}", "interface I{fn get(value:&Self)->i32{return true;}}fn main()->i32{return 0;}", "expected i32, found bool"]]) {
            const workspace = context.workspace();
            manifest(workspace);
            workspace.write("app/main.zeo", initial);
            measureCached(context, workspace, 0);
            workspace.write("app/main.zeo", invalid);
            const warm = emitCached(context, workspace, 1);
            reject(warm);
            assert.ok(diagnostic(warm).includes(expected), `${diagnostic(warm)}`);
            rmSync(workspace.path("cache"), { recursive: true });
            const cold = emitCached(context, workspace, 2);
            reject(cold);
            assert.equal(diagnostic(warm), diagnostic(cold));
        }
    },
    shifted_generic_dispatch_bindings_match_cold_runtime_behavior(context) {
        const workspace = context.workspace();
        manifest(workspace);
        const source = "interface Add{fn add(left:Self,right:Self)->Self;}impl Add for i32{fn add(left:Self,right:Self)->Self{return left+right+1;}}fn sum<T:Add>(left:T,right:T)->T{return move left+move right;}fn main()->i32{return sum::<i32>(20,21);}";
        workspace.write("app/main.zeo", source);
        const prime = buildCached(context, workspace, 0);
        succeed(prime);
        assert.equal(runCached(context, workspace, 0), 42);
        workspace.write("app/main.zeo", `
${source}`);
        const warm = buildCached(context, workspace, 1);
        succeed(warm);
        assert.equal(runCached(context, workspace, 1), 42);
        assert.equal(count(timing(warm), "generic_validations_reused"), 0);
        rmSync(workspace.path("cache"), { recursive: true });
        const cold = buildCached(context, workspace, 2);
        succeed(cold);
        assert.equal(runCached(context, workspace, 2), 42);
    },
    incremental_diagnostics_keep_content_order_and_source_locations(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
        workspace.write("app/answer.zeo", "fn answer() -> i32 { return 42; }");
        measureCached(context, workspace, 0);
        workspace.write("app/answer.zeo", "fn answer() -> i32 { return true; }");
        let first = emitCached(context, workspace, 1);
        let second = emitCached(context, workspace, 2);
        reject(first);
        reject(second);
        const normalize = (output: Output) => {
            return lines(output.stderr).filter(line => !line.includes("\"kind\":\"zeo.timings.v1\"")).join(`
`);
        };
        const diagnostics = normalize(first);
        assert.equal(diagnostics, normalize(second));
        assert.ok(diagnostics.includes("answer.zeo"), `${first}`);
        assert.ok(diagnostics.includes("expected i32, found bool"), `${first}`);
    },
    large_workspace_incremental_edits_avoid_full_reparse_recheck_and_reemit: {
        timeoutMs: 360_000,
        run(context) {
            const workspace = context.workspace();
            manifest(workspace);
            workspace.write("app/mod_000.zeo", `pub fn mod_000_a() -> i32 { return 20; }
    pub fn mod_000_b() -> i32 { return 22; }`);
            for (let index = 1; index < 304; index++) {
                workspace.write(`app/mod_${String(index).padStart(3, "0")}.zeo`, `pub fn mod_${String(index).padStart(3, "0")}_fn() -> i32 { return ${index % 10}; }`);
            }
            workspace.write("app/main.zeo", "fn main() -> i32 { return mod_000_a() + mod_000_b(); }");
            const cold = cachedCommand(context, workspace, "build", 0, 180_000);
            succeed(cold);
            const cold_timing = timing(cold);
            assert.equal(count(cold_timing, "parsed_source_files"), 305);
            assert.equal(count(cold_timing, "c_units_emitted"), 305);
            assert.equal(runCached(context, workspace, 0), 42);
            // Multi-line offset-shifting edit above an unchanged sibling function in mod_000.zeo.
            workspace.write("app/mod_000.zeo", `


    pub fn mod_000_a() -> i32 {
        return 21;
    }
    pub fn mod_000_b() -> i32 { return 22; }`);
            const shifted = buildCached(context, workspace, 1);
            succeed(shifted);
            const shifted_timing = timing(shifted);
            assert.equal(count(shifted_timing, "parsed_ast_hits"), 304);
            assert.equal(count(shifted_timing, "parsed_source_files"), 1);
            assert.equal(count(shifted_timing, "semantic_units_rechecked"), 1);
            assert.equal(count(shifted_timing, "semantic_units_reused"), 305);
            assert.equal(count(shifted_timing, "c_units_emitted"), 1);
            assert.equal(count(shifted_timing, "c_units_reused"), 304);
            assert.equal(runCached(context, workspace, 1), 43);
            // Adding a file-private helper rechecks only the defining file while every other file reuses.
            workspace.write("app/mod_000.zeo", `
    private fn extra_helper() -> i32 { return 7; }

    pub fn mod_000_a() -> i32 {
        return 21;
    }
    pub fn mod_000_b() -> i32 { return 22; }`);
            const added = buildCached(context, workspace, 2);
            succeed(added);
            const added_timing = timing(added);
            assert.equal(count(added_timing, "parsed_ast_hits"), 304);
            assert.equal(count(added_timing, "parsed_source_files"), 1);
            assert.equal(count(added_timing, "semantic_units_rechecked"), 3);
            assert.equal(count(added_timing, "semantic_units_reused"), 304);
            assert.equal(count(added_timing, "c_units_emitted"), 1);
            assert.equal(count(added_timing, "c_units_reused"), 304);
            assert.equal(runCached(context, workspace, 2), 43);
            rmSync(workspace.path("cache"), { recursive: true });
            const cold_verify = cachedCommand(context, workspace, "build", 3, 180_000);
            succeed(cold_verify);
            assert.equal(runCached(context, workspace, 3), 43);
        },
    },
    async_body_edit_rechecks_only_async_dependents_including_storage(context) {
        const workspace = context.workspace();
        manifest(workspace);
        workspace.write("app/worker.zeo", "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); return value + 2; }");
        workspace.write("app/wrapper.zeo", "async fn wrapper(value: i32) -> i32 { return await work(value); }");
        workspace.write("app/main.zeo", "fn main() -> i32 { var storage = intrinsic.task.storage(work); const running = intrinsic.task.start(&mut storage, work(40)); return intrinsic.task.run(move running); }");
        for (let index = 0; index < 4; index++) {
            workspace.write(`app/u${index}.zeo`, `fn unrelated_${index}() -> i32 { return ${index}; }`);
        }
        workspace.write("app/u4.zeo", "async fn unrelated_async() -> i32 { await intrinsic.task.suspend(); return 9; }");
        const cold = buildCached(context, workspace, 0);
        succeed(cold);
        assert.equal(runCached(context, workspace, 0), 42);
        workspace.write("app/worker.zeo", "async fn work(value: i32) -> i32 { const a = 1; await intrinsic.task.suspend(); const b = value + a + 1; return b; }");
        const warm = buildCached(context, workspace, 1);
        succeed(warm);
        const warm_timing = timing(warm);
        assert.equal(count(warm_timing, "semantic_units_rechecked"), 3);
        assert.equal(count(warm_timing, "semantic_units_reused"), 5);
        assert.equal(runCached(context, workspace, 1), 42);
        rmSync(workspace.path("cache"), { recursive: true });
        const cold_after = buildCached(context, workspace, 2);
        succeed(cold_after);
        assert.equal(runCached(context, workspace, 2), 42);
    },
};

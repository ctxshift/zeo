use crate::common;
use common::Workspace;
use std::process::{Command, Output};
use zeo::cache_inspect::{self, SemanticDamage};

fn cache_files(workspace: &Workspace, directory: &str, extension: &str) -> Vec<std::path::PathBuf> {
    let files: Vec<_> = std::fs::read_dir(workspace.0.join("cache").join(directory))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == extension))
        .collect();
    assert!(!files.is_empty(), "missing {directory} .{extension} files");
    files
}

trait SemanticCacheExt {
    fn write(&self, relative: &str, text: &str);
    fn emit(&self, run: usize) -> Output;
    fn build(&self, run: usize) -> Output;
    fn run(&self, run: usize) -> Option<i32>;
    fn timing(&self, run: usize) -> serde_json::Value;
}

impl SemanticCacheExt for Workspace {
    fn write(&self, relative: &str, text: &str) {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        common::write_source(path, text).unwrap();
    }

    fn emit(&self, run: usize) -> Output {
        common::zeo_bin()
            .arg("emit-c")
            .arg(self.0.join("app/package.toml"))
            .arg("-o")
            .arg(self.0.join(format!("out-{run}")))
            .arg("--cache-dir")
            .arg(self.0.join("cache"))
            .args(["--target", "app"])
            .arg("--timings")
            .arg("--explain")
            .output()
            .unwrap()
    }

    fn build(&self, run: usize) -> Output {
        common::zeo_bin()
            .arg("build")
            .arg(self.0.join("app/package.toml"))
            .arg("-o")
            .arg(self.0.join(format!("out-{run}.exe")))
            .arg("--cache-dir")
            .arg(self.0.join("cache"))
            .args(["--target", "app"])
            .arg("--timings")
            .output()
            .unwrap()
    }

    fn run(&self, run: usize) -> Option<i32> {
        Command::new(self.0.join(format!("out-{run}.exe")))
            .status()
            .unwrap()
            .code()
    }

    fn timing(&self, run: usize) -> serde_json::Value {
        let output = self.emit(run);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .find_map(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .ok()
                    .filter(|value| value["kind"] == "zeo.timings.v1")
            })
            .unwrap()
    }
}
fn count(timing: &serde_json::Value, name: &str) -> u64 {
    timing["counts"][name].as_u64().unwrap_or_default()
}

fn timing(output: &Output) -> serde_json::Value {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .find_map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .filter(|value| value["kind"] == "zeo.timings.v1")
        })
        .unwrap()
}

fn diagnostic(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter(|line| {
            !line.starts_with("load:")
                && !line.starts_with("check:")
                && !line.contains("\"kind\":\"zeo.timings.v1\"")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn manifest(workspace: &Workspace) {
    workspace.write(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = '.'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n",
    );
}

#[test]
fn reuses_unchanged_c_units_without_reading_generated_c() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write("app/main.zeo", "fn main() -> i32 { return answer() + 22; }");
    workspace.write("app/helper.zeo", "fn answer() -> i32 { return 20; }");

    let cold = workspace.build(0);
    assert!(cold.status.success(), "{}", diagnostic(&cold));
    assert_eq!(count(&timing(&cold), "c_units_emitted"), 2);
    assert_eq!(workspace.run(0), Some(42));

    let warm = workspace.build(1);
    assert!(warm.status.success(), "{}", diagnostic(&warm));
    let warm_timing = timing(&warm);
    assert_eq!(count(&warm_timing, "c_units_reused"), 2);
    assert_eq!(count(&warm_timing, "c_units_emitted"), 0);
    let native_object_reuse = count(&warm_timing, "reused_objects") == 2;
    assert!(
        native_object_reuse || (!cfg!(windows) && !cfg!(target_os = "linux")),
        "validated Windows and Linux toolchains must reuse native objects: {warm_timing}"
    );
    assert_eq!(
        count(&warm_timing, "generated_c_probes"),
        if native_object_reuse { 0 } else { 2 }
    );
    assert_eq!(workspace.run(1), Some(42));

    // Portable emit-c can publish a second index. Damage only the native snapshot.
    let codegen = if common::self_hosted_cache() {
        let indexes = cache_files(&workspace, "codegen", "index");
        let proofs = cache_files(&workspace, "generated", "proof");
        assert_eq!((indexes.len(), proofs.len()), (1, 2));
        common::write_source(&proofs[0], "corrupt proof").unwrap();
        indexes.into_iter().next().unwrap()
    } else {
        std::fs::read_dir(workspace.0.join("cache/codegen"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    };
    common::write_source(codegen, "corrupt metadata").unwrap();
    let repaired_metadata = workspace.build(6);
    assert!(
        repaired_metadata.status.success(),
        "{}",
        diagnostic(&repaired_metadata)
    );
    assert_eq!(count(&timing(&repaired_metadata), "c_units_emitted"), 1);
    assert_eq!(workspace.run(6), Some(42));

    let emitted = workspace.emit(2);
    assert!(emitted.status.success(), "{}", diagnostic(&emitted));
    for entry in std::fs::read_dir(workspace.0.join("out-2")).unwrap() {
        assert!(std::fs::metadata(entry.unwrap().path()).unwrap().len() > 0);
    }

    workspace.write("app/helper.zeo", "fn answer() -> i32 { return 21; }");
    let edited = workspace.build(3);
    assert!(edited.status.success(), "{}", diagnostic(&edited));
    assert_eq!(count(&timing(&edited), "c_units_emitted"), 1);
    assert_eq!(count(&timing(&edited), "c_units_reused"), 1);
    assert_eq!(
        count(&timing(&edited), "compiled_objects"),
        if native_object_reuse { 1 } else { 2 }
    );
    assert_eq!(workspace.run(3), Some(43));

    let mut payloads = Vec::new();
    for path in cache_files(&workspace, "generated", "c") {
        payloads.push((path.clone(), std::fs::read(&path).unwrap()));
        common::write_source(path, "corrupt C").unwrap();
    }
    let intact_objects = workspace.build(4);
    assert!(
        intact_objects.status.success(),
        "{}",
        diagnostic(&intact_objects)
    );
    let recovery = timing(&intact_objects);
    if common::self_hosted_cache() {
        assert_eq!(count(&recovery, "c_units_emitted"), 2);
        assert_eq!(count(&recovery, "c_units_reused"), 0);
        let reused = if native_object_reuse { 2 } else { 0 };
        assert_eq!(count(&recovery, "reused_objects"), reused);
        assert_eq!(count(&recovery, "compiled_objects"), 2 - reused);
        let restored = payloads
            .iter()
            .filter(|(path, bytes)| std::fs::read(path).unwrap() == *bytes)
            .count();
        assert_eq!(restored, 2);
    } else {
        assert_eq!(count(&recovery, "generated_c_probes"), 2);
        assert_eq!(count(&recovery, "c_units_reused"), 2);
        assert_eq!(count(&recovery, "compiled_objects"), 2);
    }
    assert_eq!(workspace.run(4), Some(43));

    for entry in std::fs::read_dir(workspace.0.join("cache/objects")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "obj") {
            common::write_source(path, "corrupt object").unwrap();
        }
    }
    let repaired = workspace.build(5);
    assert!(repaired.status.success(), "{}", diagnostic(&repaired));
    assert_eq!(count(&timing(&repaired), "compiled_objects"), 2);
    assert_eq!(workspace.run(5), Some(43));
}

#[test]
fn invalidates_codegen_for_global_contracts_and_external_frames() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write(
        "app/main.zeo",
        "fn main() -> i32 { const future = work(40); var storage = intrinsic.task.storage(work); const running = intrinsic.task.start(&mut storage, move future); return intrinsic.task.run(move running); }",
    );
    workspace.write(
        "app/worker.zeo",
        "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); return value + 2; }",
    );
    let cold = workspace.build(0);
    assert!(cold.status.success(), "{}", diagnostic(&cold));
    assert_eq!(workspace.run(0), Some(42));

    workspace.write(
        "app/worker.zeo",
        "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); const result = value + 2; return result; }",
    );
    let frame = workspace.build(1);
    assert!(frame.status.success(), "{}", diagnostic(&frame));
    assert_eq!(count(&timing(&frame), "c_units_emitted"), 2);
    assert_eq!(workspace.run(1), Some(42));

    workspace.write(
        "app/worker.zeo",
        "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); const result = value + 2; return result; } struct Extra { value: i32 } fn unused(value: i32) -> i32 { return value; }",
    );
    let layout = workspace.build(2);
    assert!(layout.status.success(), "{}", diagnostic(&layout));
    let layout_timing = timing(&layout);
    assert_eq!(count(&layout_timing, "c_units_emitted"), 1);
    assert_eq!(count(&layout_timing, "c_units_reused"), 1);
    assert_eq!(workspace.run(2), Some(42));

    workspace.write(
        "app/worker.zeo",
        "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); const result = value + 2; return result; } struct Extra { value: i32 } fn unused(value: i64) -> i64 { return value; }",
    );
    let signature = workspace.build(3);
    assert!(signature.status.success(), "{}", diagnostic(&signature));
    let signature_timing = timing(&signature);
    assert_eq!(count(&signature_timing, "c_units_emitted"), 1);
    assert_eq!(count(&signature_timing, "c_units_reused"), 1);
    assert_eq!(workspace.run(3), Some(42));

    let options = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("app/package.toml"))
        .arg("-o")
        .arg(workspace.0.join("out-4.exe"))
        .arg("--cache-dir")
        .arg(workspace.0.join("cache"))
        .args(["--target", "app", "--runtime-checks", "off", "--timings"])
        .output()
        .unwrap();
    assert!(options.status.success(), "{}", diagnostic(&options));
    assert_eq!(count(&timing(&options), "c_units_emitted"), 2);
    assert_eq!(workspace.run(4), Some(42));

    workspace.write("app/main.zeo", "fn main() -> i32 { return make().value; }");
    workspace.write(
        "app/worker.zeo",
        "struct Payload { value: i32 } fn make() -> Payload { return Payload { value: 42 }; }",
    );
    let initial_payload = workspace.build(5);
    assert!(
        initial_payload.status.success(),
        "{}",
        diagnostic(&initial_payload)
    );
    assert_eq!(workspace.run(5), Some(42));

    workspace.write(
        "app/worker.zeo",
        "struct Payload { pad: i32, value: i32 } fn make() -> Payload { return Payload { pad: 0, value: 42 }; }",
    );
    let referenced_layout = workspace.build(6);
    assert!(
        referenced_layout.status.success(),
        "{}",
        diagnostic(&referenced_layout)
    );
    assert_eq!(count(&timing(&referenced_layout), "c_units_emitted"), 2);
    assert_eq!(workspace.run(6), Some(42));
}

#[test]
fn invalidates_specialized_and_comptime_codegen() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write(
        "app/main.zeo",
        "fn main() -> i32 { return id::<i32>(20) + intrinsic.comptime.eval(base()); }",
    );
    workspace.write(
        "app/helper.zeo",
        "fn base() -> i32 { return 22; } fn id<T>(value: T) -> T { return move value; }",
    );
    let cold = workspace.build(0);
    assert!(cold.status.success(), "{}", diagnostic(&cold));
    assert_eq!(workspace.run(0), Some(42));

    workspace.write(
        "app/helper.zeo",
        "fn base() -> i32 { return 22; } fn id<T>(value: T) -> T { const copy = move value; return move copy; }",
    );
    let specialized = workspace.build(1);
    assert!(specialized.status.success(), "{}", diagnostic(&specialized));
    assert!(count(&timing(&specialized), "c_units_emitted") >= 2);
    assert_eq!(workspace.run(1), Some(42));

    workspace.write(
        "app/helper.zeo",
        "fn base() -> i32 { return 23; } fn id<T>(value: T) -> T { const copy = move value; return move copy; }",
    );
    let comptime = workspace.build(2);
    assert!(comptime.status.success(), "{}", diagnostic(&comptime));
    assert!(count(&timing(&comptime), "c_units_emitted") >= 2);
    assert_eq!(workspace.run(2), Some(43));
}

#[test]
fn private_edit_rechecks_real_function_units_and_reuses_unrelated_bodies() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write(
        "app/main.zeo",
        "fn main() -> i32 { return answer() + unrelated(); }",
    );
    workspace.write(
        "app/helpers.zeo",
        "fn answer() -> i32 { return 20; } fn unrelated() -> i32 { return 22; }",
    );
    let cold = workspace.timing(0);
    assert_eq!(count(&cold, "semantic_units_rechecked"), 3);
    assert_eq!(count(&cold, "semantic_units_reused"), 0);

    // The legacy checked artifact wrapped its payload as an escaped JSON
    // string. Preserve read compatibility for an unchanged full-program hit.
    if !common::self_hosted_cache() {
        cache_inspect::rewrite_checked_as_legacy_json(&workspace.0.join("cache"));
    }
    let legacy = workspace.timing(1);
    assert_eq!(count(&legacy, "checker_invocations"), 0);

    workspace.write(
        "app/helpers.zeo",
        "fn answer() -> i32 { return 21; } fn unrelated() -> i32 { return 22; }",
    );
    let edited = workspace.timing(2);
    assert_eq!(count(&edited, "semantic_units_rechecked"), 1);
    assert_eq!(count(&edited, "semantic_units_reused"), 2);
    assert_eq!(count(&edited, "checker_invocations"), 1);

    if common::self_hosted_cache() {
        for shard in cache_files(&workspace, "checked-units", "bin") {
            common::write_source(shard, "corrupt checked unit").unwrap();
        }
    } else {
        cache_inspect::corrupt_first_checked_unit_shard(&workspace.0.join("cache"));
    }
    let repaired = workspace.timing(3);
    assert_eq!(count(&repaired, "checker_invocations"), 1);
    let warm_after_shard_repair = workspace.timing(4);
    assert_eq!(count(&warm_after_shard_repair, "checker_invocations"), 0);
}

#[test]
fn reuses_a_lease_backed_raw_slice_body_after_a_caller_edit() {
    let workspace = Workspace::new("zeo-semantic-raw-slice");
    manifest(&workspace);
    workspace.write(
        "app/view.zeo",
        r"
use intrinsic;
fn byte_view<'a>(owner: &'a u8) -> Slice<'a> {
    unsafe {
        const lease = intrinsic.mem.lease(owner);
        return intrinsic.mem.slice_from_raw(lease, intrinsic.mem.raw_ref(owner), 1);
    }
}
",
    );
    for (run, value) in [41, 42].into_iter().enumerate() {
        workspace.write(
            "app/main.zeo",
            &format!(
                "use intrinsic; fn main() -> i32 {{ const value: u8 = {value}; const bytes = byte_view(&value); return intrinsic.num.assert_exact(i32, bytes[0]); }}"
            ),
        );
        let built = workspace.build(run);
        assert!(built.status.success(), "{}", diagnostic(&built));
        assert_eq!(workspace.run(run), Some(value));
        if run == 1 {
            assert_eq!(count(&timing(&built), "semantic_units_reused"), 1);
        }
    }
}

#[test]
fn private_implementation_body_edit_rechecks_its_generated_unit() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write(
        "app/main.zeo",
        "struct Value{value:i32}interface Read{fn read(value:&Self)->i32;}impl Read for Value{fn read(value:&Self)->i32{return 20;}}fn unrelated()->i32{return 22;}fn main()->i32{return unrelated();}",
    );
    workspace.timing(0);
    workspace.write(
        "app/main.zeo",
        "struct Value{value:i32}interface Read{fn read(value:&Self)->i32;}impl Read for Value{fn read(value:&Self)->i32{return 21;}}fn unrelated()->i32{return 22;}fn main()->i32{return unrelated();}",
    );
    let edited = workspace.timing(1);
    assert_eq!(count(&edited, "generic_validations_reused"), 1);
    assert_eq!(count(&edited, "semantic_units_rechecked"), 1);
    assert_eq!(count(&edited, "semantic_units_reused"), 2);
}

#[test]
fn generic_validation_rechecks_changed_lookup_and_default_body_inputs() {
    for (initial, invalid, expected) in [
        (
            "fn helper()->i32{return 42;}fn unused<T>()->i32{return helper();}fn main()->i32{return 0;}",
            "fn helper()->bool{return true;}fn unused<T>()->i32{return helper();}fn main()->i32{return 0;}",
            "expected i32, found bool",
        ),
        (
            "interface I{fn get(value:&Self)->i32{return 42;}}fn main()->i32{return 0;}",
            "interface I{fn get(value:&Self)->i32{return true;}}fn main()->i32{return 0;}",
            "expected i32, found bool",
        ),
    ] {
        let workspace = Workspace::new("zeo-semantic-cache");
        manifest(&workspace);
        workspace.write("app/main.zeo", initial);
        workspace.timing(0);

        workspace.write("app/main.zeo", invalid);
        let warm = workspace.emit(1);
        assert!(!warm.status.success(), "warm cache accepted invalid source");
        assert!(
            diagnostic(&warm).contains(expected),
            "{}",
            diagnostic(&warm)
        );

        std::fs::remove_dir_all(workspace.0.join("cache")).unwrap();
        let cold = workspace.emit(2);
        assert!(!cold.status.success(), "cold check accepted invalid source");
        assert_eq!(diagnostic(&warm), diagnostic(&cold));
    }
}

#[test]
fn shifted_generic_dispatch_bindings_match_cold_runtime_behavior() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    let source = "interface Add{fn add(left:Self,right:Self)->Self;}impl Add for i32{fn add(left:Self,right:Self)->Self{return left+right+1;}}fn sum<T:Add>(left:T,right:T)->T{return move left+move right;}fn main()->i32{return sum::<i32>(20,21);}";
    workspace.write("app/main.zeo", source);
    let prime = workspace.build(0);
    assert!(prime.status.success(), "{}", diagnostic(&prime));
    assert_eq!(workspace.run(0), Some(42));

    workspace.write("app/main.zeo", &format!("\n{source}"));
    let warm = workspace.build(1);
    assert!(warm.status.success(), "{}", diagnostic(&warm));
    assert_eq!(workspace.run(1), Some(42));
    assert_eq!(count(&timing(&warm), "generic_validations_reused"), 0);

    std::fs::remove_dir_all(workspace.0.join("cache")).unwrap();
    let cold = workspace.build(2);
    assert!(cold.status.success(), "{}", diagnostic(&cold));
    assert_eq!(workspace.run(2), Some(42));
}

#[test]
fn contract_changes_and_incomplete_dependency_edges_fail_closed() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write(
        "app/main.zeo",
        "fn main() -> i32 { return intrinsic.comptime.eval(answer()) + unrelated(); }",
    );
    workspace.write("app/answer.zeo", "fn answer() -> i32 { return 20; }");
    workspace.write("app/unrelated.zeo", "fn unrelated() -> i32 { return 22; }");
    workspace.timing(0);
    let cache = workspace.0.join("cache");
    let original = cache_inspect::semantic_state_path(&cache);

    workspace.write("app/answer.zeo", "fn answer() -> i32 { return 10 + 10; }");
    let closure = workspace.timing(1);
    assert_eq!(count(&closure, "semantic_units_rechecked"), 2);
    assert_eq!(count(&closure, "semantic_units_reused"), 1);

    // The mutator picks the first manifest. A retained older snapshot can sort first.
    if cache_files(&workspace, "semantic-state", "bin").len() > 1 {
        std::fs::remove_file(original).unwrap();
    }
    assert_eq!(cache_files(&workspace, "semantic-state", "bin").len(), 1);
    cache_inspect::damage_semantic_state(&cache, SemanticDamage::ClearFirstDependencies);

    workspace.write("app/answer.zeo", "fn answer() -> i32 { return 5 * 4; }");
    let omitted_edge = workspace.timing(2);
    assert_eq!(count(&omitted_edge, "semantic_units_rechecked"), 3);
    assert_eq!(count(&omitted_edge, "semantic_units_reused"), 0);

    workspace.write(
        "app/answer.zeo",
        "fn answer(value: i32) -> i32 { return value; }",
    );
    workspace.write(
        "app/main.zeo",
        "fn main() -> i32 { return intrinsic.comptime.eval(answer(20)) + unrelated(); }",
    );
    let contract = workspace.timing(3);
    assert_eq!(count(&contract, "semantic_units_rechecked"), 3);
    assert_eq!(count(&contract, "semantic_units_reused"), 0);
}

#[test]
fn malformed_and_stale_semantic_facts_fail_closed_across_semantic_categories() {
    let cases = [
        (
            "signature",
            "fn answer()->i32{return 42;}fn main()->i32{return answer();}",
            "fn answer()->bool{return true;}fn main()->i32{return answer();}",
            "expected i32",
            SemanticDamage::UnknownSchema,
        ),
        (
            "layout",
            "struct Value{value:i32}fn main()->i32{const v=Value{value:42};return v.value;}",
            "struct Value{value:bool}fn main()->i32{const v=Value{value:42};return 0;}",
            "expected bool",
            SemanticDamage::TruncatedManifest,
        ),
        (
            "unit-shard",
            "fn answer()->i32{return 42;}fn main()->i32{return answer();}",
            "fn answer()->i32{return true;}fn main()->i32{return answer();}",
            "expected i32",
            SemanticDamage::TruncatedUnitShard,
        ),
        (
            "generic-specialization",
            "fn same<T>(value:T)->T{return move value;}fn main()->i32{return same::<i32>(42);}",
            "fn same<T>(value:T)->T{return true;}fn main()->i32{return same::<i32>(42);}",
            "found bool",
            SemanticDamage::MissingUnit,
        ),
        (
            "reflection",
            "struct Source{x:i32}schema Shape=reflect.fields(Source);comptime struct Generated=reflect.record(Shape);fn main()->i32{const v=Generated{x:42};return v.x;}",
            "struct Source{x:i32}schema Shape=reflect.select(reflect.fields(Source),missing);comptime struct Generated=reflect.record(Shape);fn main()->i32{return 0;}",
            "unknown schema field",
            SemanticDamage::WrongSymbol,
        ),
        (
            "async-frame",
            "async fn work()->i32{return 42;}fn main()->i32{return 42;}",
            "async fn work()->i32{return true;}fn main()->i32{return 42;}",
            "expected i32",
            SemanticDamage::WrongSafety,
        ),
        (
            "lifetime-contract",
            "fn borrow<'a>(value:&'a i32)->&'a i32{return value;}fn main()->i32{const v=42;return *borrow(&v);}",
            "fn borrow<'a>(value:&'a i32)->&'b i32{return value;}fn main()->i32{const v=42;return *borrow(&v);}",
            "undeclared",
            SemanticDamage::UnknownEdge,
        ),
        (
            "permission-transfer",
            "struct Handle{value:i32}portable async fn work(handle:Handle)->i32{return handle.value;}fn main()->i32{return 42;}",
            "local struct Handle{value:i32}portable async fn work(handle:Handle)->i32{return handle.value;}fn main()->i32{return 42;}",
            "thread-affine",
            SemanticDamage::WrongPermissionFact,
        ),
    ];
    for (index, (name, initial, invalid, expected, damage)) in cases.into_iter().enumerate() {
        let workspace = Workspace::new("zeo-semantic-cache");
        manifest(&workspace);
        workspace.write("app/main.zeo", initial);
        workspace.timing(index * 3);
        cache_inspect::damage_semantic_state(&workspace.0.join("cache"), damage);
        workspace.write("app/main.zeo", &format!("{initial}\n"));
        let repaired = workspace.timing(index * 3 + 1);
        assert_eq!(count(&repaired, "semantic_units_reused"), 0, "{name}");
        assert!(count(&repaired, "semantic_units_rechecked") > 0, "{name}");

        workspace.write("app/main.zeo", invalid);
        let rejected = workspace.emit(index * 3 + 2);
        let diagnostics = String::from_utf8_lossy(&rejected.stderr);
        assert!(
            !rejected.status.success() && diagnostics.contains(expected),
            "{name}: {diagnostics}"
        );
    }
}

#[test]
fn incremental_diagnostics_keep_content_order_and_source_locations() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write("app/main.zeo", "fn main() -> i32 { return answer(); }");
    workspace.write("app/answer.zeo", "fn answer() -> i32 { return 42; }");
    workspace.timing(0);
    workspace.write("app/answer.zeo", "fn answer() -> i32 { return true; }");
    let first = workspace.emit(1);
    let second = workspace.emit(2);
    assert!(!first.status.success());
    assert!(!second.status.success());
    let normalize = |output: Output| {
        String::from_utf8(output.stderr)
            .unwrap()
            .lines()
            .filter(|line| !line.contains("\"kind\":\"zeo.timings.v1\""))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let first = normalize(first);
    let second = normalize(second);
    assert_eq!(first, second);
    assert!(first.contains("answer.zeo"), "{first}");
    assert!(first.contains("expected i32, found bool"), "{first}");
}

#[test]
fn large_workspace_incremental_edits_avoid_full_reparse_recheck_and_reemit() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write(
        "app/mod_000.zeo",
        "pub fn mod_000_a() -> i32 { return 20; }\npub fn mod_000_b() -> i32 { return 22; }",
    );
    for index in 1..304usize {
        workspace.write(
            &format!("app/mod_{index:03}.zeo"),
            &format!(
                "pub fn mod_{index:03}_fn() -> i32 {{ return {}; }}",
                index % 10
            ),
        );
    }
    workspace.write(
        "app/main.zeo",
        "fn main() -> i32 { return mod_000_a() + mod_000_b(); }",
    );

    let cold = workspace.build(0);
    assert!(cold.status.success(), "{}", diagnostic(&cold));
    let cold_timing = timing(&cold);
    assert_eq!(count(&cold_timing, "parsed_source_files"), 305);
    assert_eq!(count(&cold_timing, "c_units_emitted"), 305);
    assert_eq!(workspace.run(0), Some(42));

    // Multi-line offset-shifting edit above an unchanged sibling function in mod_000.zeo.
    workspace.write(
        "app/mod_000.zeo",
        "\n\n\npub fn mod_000_a() -> i32 {\n    return 21;\n}\npub fn mod_000_b() -> i32 { return 22; }",
    );
    let shifted = workspace.build(1);
    assert!(shifted.status.success(), "{}", diagnostic(&shifted));
    let shifted_timing = timing(&shifted);
    assert_eq!(count(&shifted_timing, "parsed_ast_hits"), 304);
    assert_eq!(count(&shifted_timing, "parsed_source_files"), 1);
    assert_eq!(count(&shifted_timing, "semantic_units_rechecked"), 1);
    assert_eq!(count(&shifted_timing, "semantic_units_reused"), 305);
    assert_eq!(count(&shifted_timing, "c_units_emitted"), 1);
    assert_eq!(count(&shifted_timing, "c_units_reused"), 304);
    assert_eq!(workspace.run(1), Some(43));

    // Adding a file-private helper rechecks only the defining file while every other file reuses.
    workspace.write(
        "app/mod_000.zeo",
        "\nprivate fn extra_helper() -> i32 { return 7; }\n\npub fn mod_000_a() -> i32 {\n    return 21;\n}\npub fn mod_000_b() -> i32 { return 22; }",
    );
    let added = workspace.build(2);
    assert!(added.status.success(), "{}", diagnostic(&added));
    let added_timing = timing(&added);
    assert_eq!(count(&added_timing, "parsed_ast_hits"), 304);
    assert_eq!(count(&added_timing, "parsed_source_files"), 1);
    assert_eq!(count(&added_timing, "semantic_units_rechecked"), 3);
    assert_eq!(count(&added_timing, "semantic_units_reused"), 304);
    assert_eq!(count(&added_timing, "c_units_emitted"), 1);
    assert_eq!(count(&added_timing, "c_units_reused"), 304);
    assert_eq!(workspace.run(2), Some(43));

    std::fs::remove_dir_all(workspace.0.join("cache")).unwrap();
    let cold_verify = workspace.build(3);
    assert!(cold_verify.status.success(), "{}", diagnostic(&cold_verify));
    assert_eq!(workspace.run(3), Some(43));
}

#[test]
fn async_body_edit_rechecks_only_async_dependents_including_storage() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    workspace.write(
        "app/worker.zeo",
        "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); return value + 2; }",
    );
    workspace.write(
        "app/wrapper.zeo",
        "async fn wrapper(value: i32) -> i32 { return await work(value); }",
    );
    workspace.write(
        "app/main.zeo",
        "fn main() -> i32 { var storage = intrinsic.task.storage(work); const running = intrinsic.task.start(&mut storage, work(40)); return intrinsic.task.run(move running); }",
    );
    for index in 0..4usize {
        workspace.write(
            &format!("app/u{index}.zeo"),
            &format!("fn unrelated_{index}() -> i32 {{ return {index}; }}"),
        );
    }
    workspace.write(
        "app/u4.zeo",
        "async fn unrelated_async() -> i32 { await intrinsic.task.suspend(); return 9; }",
    );

    let cold = workspace.build(0);
    assert!(cold.status.success(), "{}", diagnostic(&cold));
    assert_eq!(workspace.run(0), Some(42));

    workspace.write(
        "app/worker.zeo",
        "async fn work(value: i32) -> i32 { const a = 1; await intrinsic.task.suspend(); const b = value + a + 1; return b; }",
    );
    let warm = workspace.build(1);
    assert!(warm.status.success(), "{}", diagnostic(&warm));
    let warm_timing = timing(&warm);
    assert_eq!(count(&warm_timing, "semantic_units_rechecked"), 3);
    assert_eq!(count(&warm_timing, "semantic_units_reused"), 5);
    assert_eq!(workspace.run(1), Some(42));

    std::fs::remove_dir_all(workspace.0.join("cache")).unwrap();
    let cold_after = workspace.build(2);
    assert!(cold_after.status.success(), "{}", diagnostic(&cold_after));
    assert_eq!(workspace.run(2), Some(42));
}

#[test]
fn cache_prunes_oldest_unpinned_entries_under_configured_limits() {
    let workspace = Workspace::new("zeo-semantic-cache");
    manifest(&workspace);
    let cache = workspace.0.join("cache");
    let count_managed_files = |dir: &std::path::Path| -> usize {
        let mut total = 0usize;
        for subdir in [
            "parsed",
            "checked",
            "checked-units",
            "semantic-state",
            "semantic-units",
            "source-manifests",
            "codegen",
            "generated",
            "objects",
            "links",
            "object-closures",
            "link-closures",
            "wasm-components",
            "cpp-import",
            "cpp-objects",
            "cpp-source-objects",
        ] {
            let mut stack = vec![dir.join(subdir)];
            while let Some(current) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&current) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if path.is_file() {
                        total += 1;
                    }
                }
            }
        }
        total
    };

    let mut total_evicted = 0u64;
    for revision in 0..6usize {
        workspace.write(
            "app/main.zeo",
            &format!("fn main() -> i32 {{ return {}; }}", 40 + revision),
        );
        let output = common::zeo_bin()
            .arg("emit-c")
            .arg(workspace.0.join("app/package.toml"))
            .arg("-o")
            .arg(workspace.0.join(format!("out-entry-{revision}")))
            .arg("--cache-dir")
            .arg(&cache)
            .args(["--target", "app", "--timings"])
            .env("ZEO_CACHE_MAX_ENTRIES", "12")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", diagnostic(&output));
        total_evicted += count(&timing(&output), "cache_entries_evicted");
        assert!(
            count_managed_files(&cache) <= 12,
            "cache exceeded entry cap: {}",
            count_managed_files(&cache)
        );
    }
    assert!(
        total_evicted > 0,
        "expected entry-cap eviction across revisions"
    );

    workspace.write("app/main.zeo", "fn main() -> i32 { return 42; }");
    let byte_capped = common::zeo_bin()
        .arg("emit-c")
        .arg(workspace.0.join("app/package.toml"))
        .arg("-o")
        .arg(workspace.0.join("out-byte-cap"))
        .arg("--cache-dir")
        .arg(&cache)
        .args(["--target", "app", "--timings"])
        .env("ZEO_CACHE_MAX_BYTES", "2048")
        .output()
        .unwrap();
    assert!(byte_capped.status.success(), "{}", diagnostic(&byte_capped));
    assert!(
        count(&timing(&byte_capped), "cache_entries_evicted") > 0,
        "expected byte-cap eviction when cache exceeds ZEO_CACHE_MAX_BYTES"
    );

    let follow_up = workspace.build(99);
    assert!(follow_up.status.success(), "{}", diagnostic(&follow_up));
    assert_eq!(workspace.run(99), Some(42));
}

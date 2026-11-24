use crate::common;
use common::Workspace;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[derive(serde::Deserialize, serde::Serialize)]
struct SavedEdge {
    target: String,
    kind: String,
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

fn semantic_state(cache: &Path) -> PathBuf {
    std::fs::read_dir(cache.join("semantic-state"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .next()
        .unwrap()
}

fn decode_state(path: &Path) -> (Vec<u8>, serde_json::Value) {
    let bytes = std::fs::read(path).unwrap();
    let prefix = b"zeo-cache-envelope-v1\n";
    let rest = bytes.strip_prefix(prefix).unwrap();
    let mut fields = rest.splitn(3, |byte| *byte == b'\n');
    let schema = fields.next().unwrap().to_vec();
    fields.next().unwrap();
    let state = serde_json::from_slice(fields.next().unwrap()).unwrap();
    (schema, state)
}

fn hex_digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(digest, "{byte:02x}");
    }
    digest
}

fn write_state(path: &Path, schema: &[u8], state: &serde_json::Value) {
    let state = serde_json::to_vec(state).unwrap();
    let digest = hex_digest(&state);
    let mut encoded = b"zeo-cache-envelope-v1\n".to_vec();
    encoded.extend_from_slice(schema);
    encoded.push(b'\n');
    encoded.extend_from_slice(digest.as_bytes());
    encoded.push(b'\n');
    encoded.extend_from_slice(&state);
    common::write_source(path, encoded).unwrap();
}

fn rewrite_edge_digest(state: &mut serde_json::Value) {
    let edge_inputs = state["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|unit| {
            (
                unit["identity"].as_str().unwrap().to_owned(),
                serde_json::from_value::<Vec<SavedEdge>>(unit["dependencies"].clone()).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    state["edge_digest"] =
        serde_json::Value::String(hex_digest(&serde_json::to_vec(&edge_inputs).unwrap()));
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

    let emitted = workspace.emit(2);
    assert!(emitted.status.success(), "{}", diagnostic(&emitted));
    for entry in std::fs::read_dir(workspace.0.join("out-2")).unwrap() {
        assert!(std::fs::metadata(entry.unwrap().path()).unwrap().len() > 0);
    }

    let codegen = std::fs::read_dir(workspace.0.join("cache/codegen"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    common::write_source(codegen, "corrupt metadata").unwrap();
    let repaired_metadata = workspace.build(6);
    assert!(
        repaired_metadata.status.success(),
        "{}",
        diagnostic(&repaired_metadata)
    );
    assert_eq!(count(&timing(&repaired_metadata), "c_units_emitted"), 1);
    assert_eq!(workspace.run(6), Some(42));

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

    for entry in std::fs::read_dir(workspace.0.join("cache/generated")).unwrap() {
        common::write_source(entry.unwrap().path(), "corrupt C").unwrap();
    }
    let intact_objects = workspace.build(4);
    assert!(
        intact_objects.status.success(),
        "{}",
        diagnostic(&intact_objects)
    );
    assert_eq!(count(&timing(&intact_objects), "generated_c_probes"), 2);
    assert_eq!(count(&timing(&intact_objects), "c_units_reused"), 2);
    assert_eq!(count(&timing(&intact_objects), "compiled_objects"), 2);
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
    assert_eq!(count(&timing(&layout), "c_units_emitted"), 2);
    assert_eq!(workspace.run(2), Some(42));

    let options = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("app/package.toml"))
        .arg("-o")
        .arg(workspace.0.join("out-3.exe"))
        .arg("--cache-dir")
        .arg(workspace.0.join("cache"))
        .args(["--target", "app", "--runtime-checks", "off", "--timings"])
        .output()
        .unwrap();
    assert!(options.status.success(), "{}", diagnostic(&options));
    assert_eq!(count(&timing(&options), "c_units_emitted"), 2);
    assert_eq!(workspace.run(3), Some(42));

    workspace.write(
        "app/worker.zeo",
        "async fn work(value: i32) -> i32 { await intrinsic.task.suspend(); const result = value + 2; return result; } struct Extra { value: i32 } fn unused(value: i64) -> i64 { return value; }",
    );
    let signature = workspace.build(4);
    assert!(signature.status.success(), "{}", diagnostic(&signature));
    assert_eq!(count(&timing(&signature), "c_units_emitted"), 2);
    assert_eq!(workspace.run(4), Some(42));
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
    let checked = std::fs::read_dir(workspace.0.join("cache/checked"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .next()
        .unwrap();
    let bytes = std::fs::read(&checked).unwrap();
    let rest = bytes.strip_prefix(b"zeo-cache-envelope-v1\n").unwrap();
    let mut fields = rest.splitn(3, |byte| *byte == b'\n');
    let schema = std::str::from_utf8(fields.next().unwrap()).unwrap();
    let digest = std::str::from_utf8(fields.next().unwrap()).unwrap();
    let payload = std::str::from_utf8(fields.next().unwrap()).unwrap();
    common::write_source(
        &checked,
        serde_json::to_vec(&serde_json::json!({
            "schema": schema,
            "digest": digest,
            "program": payload,
        }))
        .unwrap(),
    )
    .unwrap();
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

    workspace.write("app/answer.zeo", "fn answer() -> i32 { return 10 + 10; }");
    let closure = workspace.timing(1);
    assert_eq!(count(&closure, "semantic_units_rechecked"), 2);
    assert_eq!(count(&closure, "semantic_units_reused"), 1);

    let path = semantic_state(&workspace.0.join("cache"));
    let (schema, mut state) = decode_state(&path);
    let units = state["units"].as_array_mut().unwrap();
    let dependent = units
        .iter_mut()
        .find(|unit| !unit["dependencies"].as_array().unwrap().is_empty())
        .unwrap();
    dependent["dependencies"].as_array_mut().unwrap().clear();
    // Rewrite the aggregate edge checksum too. Validation must derive edges
    // from the cached checked bodies, rather than trusting either checksum.
    rewrite_edge_digest(&mut state);
    write_state(&path, &schema, &state);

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
    enum Damage {
        UnknownSchema,
        Truncated,
        MissingUnit,
        WrongSymbol,
        WrongSafety,
        UnknownEdge,
        WrongPermissionFact,
    }
    let cases = [
        (
            "signature",
            "fn answer()->i32{return 42;}fn main()->i32{return answer();}",
            "fn answer()->bool{return true;}fn main()->i32{return answer();}",
            "expected i32",
            Damage::UnknownSchema,
        ),
        (
            "layout",
            "struct Value{value:i32}fn main()->i32{const v=Value{value:42};return v.value;}",
            "struct Value{value:bool}fn main()->i32{const v=Value{value:42};return 0;}",
            "expected bool",
            Damage::Truncated,
        ),
        (
            "generic-specialization",
            "fn same<T>(value:T)->T{return move value;}fn main()->i32{return same::<i32>(42);}",
            "fn same<T>(value:T)->T{return true;}fn main()->i32{return same::<i32>(42);}",
            "found bool",
            Damage::MissingUnit,
        ),
        (
            "reflection",
            "struct Source{x:i32}schema Shape=reflect.fields(Source);comptime struct Generated=reflect.record(Shape);fn main()->i32{const v=Generated{x:42};return v.x;}",
            "struct Source{x:i32}schema Shape=reflect.select(reflect.fields(Source),missing);comptime struct Generated=reflect.record(Shape);fn main()->i32{return 0;}",
            "unknown schema field",
            Damage::WrongSymbol,
        ),
        (
            "async-frame",
            "async fn work()->i32{return 42;}fn main()->i32{return 42;}",
            "async fn work()->i32{return true;}fn main()->i32{return 42;}",
            "expected i32",
            Damage::WrongSafety,
        ),
        (
            "lifetime-contract",
            "fn borrow<'a>(value:&'a i32)->&'a i32{return value;}fn main()->i32{const v=42;return *borrow(&v);}",
            "fn borrow<'a>(value:&'a i32)->&'b i32{return value;}fn main()->i32{const v=42;return *borrow(&v);}",
            "undeclared",
            Damage::UnknownEdge,
        ),
        (
            "permission-transfer",
            "struct Handle{value:i32}portable async fn work(handle:Handle)->i32{return handle.value;}fn main()->i32{return 42;}",
            "local struct Handle{value:i32}portable async fn work(handle:Handle)->i32{return handle.value;}fn main()->i32{return 42;}",
            "thread-affine",
            Damage::WrongPermissionFact,
        ),
    ];
    for (index, (name, initial, invalid, expected, damage)) in cases.into_iter().enumerate() {
        let workspace = Workspace::new("zeo-semantic-cache");
        manifest(&workspace);
        workspace.write("app/main.zeo", initial);
        workspace.timing(index * 3);
        let path = semantic_state(&workspace.0.join("cache"));
        let (schema, mut state) = decode_state(&path);
        match damage {
            Damage::UnknownSchema => write_state(&path, b"unknown-semantic-schema", &state),
            Damage::Truncated => {
                let mut bytes = std::fs::read(&path).unwrap();
                bytes.truncate(bytes.len() / 2);
                common::write_source(&path, bytes).unwrap();
            }
            Damage::MissingUnit => {
                state["units"].as_array_mut().unwrap().pop();
                rewrite_edge_digest(&mut state);
                write_state(&path, &schema, &state);
            }
            Damage::WrongSymbol => {
                state["raw_program"]["functions"][0]["symbol"] = "stale-symbol".into();
                write_state(&path, &schema, &state);
            }
            Damage::WrongSafety => {
                state["units"][0]["safety_fingerprint"] = "stale-safety".into();
                write_state(&path, &schema, &state);
            }
            Damage::UnknownEdge => {
                state["units"][1]["dependencies"][0]["target"] = "missing-target".into();
                rewrite_edge_digest(&mut state);
                write_state(&path, &schema, &state);
            }
            Damage::WrongPermissionFact => {
                let portable = state["raw_program"]["functions"][0]["portable"]
                    .as_bool()
                    .unwrap();
                state["raw_program"]["functions"][0]["portable"] = (!portable).into();
                write_state(&path, &schema, &state);
            }
        }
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

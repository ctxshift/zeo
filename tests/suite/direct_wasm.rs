use crate::common::{self, Workspace};
use wasmi::{Engine, Instance, Linker, Module, Store};

const SCALAR: &str = include_str!("../fixtures/direct_wasm_scalar.zeo");

fn build(workspace: &Workspace, source: &str, backend: &str, checks: bool) -> std::process::Output {
    workspace.write_file("input.zeo", source);
    let mut cmd = common::zeo_bin();
    cmd.current_dir(&workspace.0).args([
        "build",
        "input.zeo",
        "-o",
        "output.wasm",
        "--platform",
        "wasm32-freestanding",
        "--kind",
        "shared-library",
        "--runtime-checks",
        if checks { "on" } else { "off" },
    ]);
    if backend == "direct-wasm" {
        cmd.args(["--backend", backend])
            .env("ZEO_WASM_TOOLCHAIN_DIR", workspace.0.join("absent-sdk"))
            .env("CC", workspace.0.join("absent-compiler"))
            .env("PATH", workspace.0.join("empty-tool-path"));
    }
    cmd.output().unwrap()
}

fn instantiate(
    workspace: &Workspace,
    source: &str,
    backend: &str,
    checks: bool,
) -> (Store<()>, Module, Instance) {
    let output = build(workspace, source, backend, checks);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = std::fs::read(workspace.join("output.wasm")).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("env", "host_step", |x: i32| x ^ 42)
        .unwrap();
    let mut store = Store::new(&engine, ());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    (store, module, instance)
}

fn check_exports(module: &Module, backend: &str, function: &str) {
    let mut names: Vec<_> = module.exports().map(|export| export.name()).collect();
    names.sort_unstable();
    let mut expected = vec!["memory", function];
    if backend == "c" {
        expected.push("__stack_pointer");
    }
    expected.sort_unstable();
    assert_eq!(names, expected);
}

fn scalar(workspace: &Workspace, backend: &str) {
    let (mut store, module, instance) = instantiate(workspace, SCALAR, backend, true);
    let imports: Vec<_> = module.imports().map(|i| (i.module(), i.name())).collect();
    assert_eq!(imports, [("env", "host_step")]);
    assert!(instance.get_memory(&store, "memory").is_some());
    check_exports(&module, backend, "step");
    let step = instance.get_typed_func::<i32, i32>(&store, "step").unwrap();
    assert_eq!(step.call(&mut store, 0).unwrap(), 42);
    assert_eq!(step.call(&mut store, -1).unwrap(), -43);
}

#[test]
fn direct_wasm_scalar_needs_no_sdk() {
    let workspace = Workspace::new("zeo-direct-wasm");
    scalar(&workspace, "direct-wasm");
    let tail = build(
        &workspace,
        "export C fn spin(x: i32) -> i32 { tail return spin(x); }",
        "direct-wasm",
        true,
    );
    assert!(!tail.status.success());
    assert!(String::from_utf8_lossy(&tail.stderr).contains("direct-wasm"));
    let bytes = std::fs::read(workspace.0.join("output.wasm")).unwrap();
    let rejected = build(
        &workspace,
        "export C fn too_wide(x: i64) -> i64 { return x; }",
        "direct-wasm",
        true,
    );
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("direct-wasm"));
    assert_eq!(
        std::fs::read(workspace.0.join("output.wasm")).unwrap(),
        bytes
    );
}

#[test]
fn default_wasm_backend_matches_scalar_contract() {
    if common::wasi::installed_tools().is_some() {
        scalar(&Workspace::new("zeo-c-wasm"), "c");
    }
}

fn check_scan(backend: &str, checks: bool) {
    let workspace = Workspace::new("zeo-wasm-scan");
    let (mut store, module, instance) = instantiate(
        &workspace,
        include_str!("../fixtures/direct_wasm_scan.zeo"),
        backend,
        checks,
    );
    assert_eq!(module.imports().count(), 0);
    check_exports(&module, backend, "search");
    let search = instance
        .get_typed_func::<(u32, u32, u32), u32>(&store, "search")
        .unwrap();
    let bytes = b"a\x00\x80aba";
    for start in 0..=bytes.len() {
        for len in 0..=bytes.len() - start {
            for (key, needle) in b"a\x00\x80bz".iter().enumerate() {
                let expected = bytes[start..start + len]
                    .iter()
                    .position(|byte| byte == needle)
                    .map_or(u32::MAX, |i| u32::try_from(i).unwrap());
                let args = (
                    u32::try_from(start).unwrap(),
                    u32::try_from(len).unwrap(),
                    u32::try_from(key).unwrap(),
                );
                assert_eq!(search.call(&mut store, args).unwrap(), expected);
            }
        }
    }
    if checks {
        assert!(search.call(&mut store, (0, 6, 5)).is_err());
    }
    for args in [(6, 1, 0), (u32::MAX, 2, 0), (0, u32::MAX, 0)] {
        assert!(search.call(&mut store, args).is_err());
    }
}

#[test]
fn direct_wasm_borrowed_scan_needs_no_sdk() {
    check_scan("direct-wasm", true);
    check_scan("direct-wasm", false);
}

#[test]
fn default_wasm_backend_matches_scan_contract() {
    if common::wasi::installed_tools().is_some() {
        check_scan("c", true);
        check_scan("c", false);
    }
}

#[test]
fn direct_wasm_rejects_other_targets_and_native_link_inputs() {
    let ws = Workspace::new("zeo-direct-target");
    ws.write_file("lib.zeo", SCALAR);
    ws.write_file("foreign.o", "unused");
    for (platform, options, expected) in [
        ("host", &[][..], "wasm32-freestanding shared-library"),
        (
            "wasm64-freestanding",
            &[][..],
            "wasm32-freestanding shared-library",
        ),
        (
            "wasm32-freestanding",
            &["--link-input", "foreign.o"][..],
            "link inputs",
        ),
    ] {
        let result = common::zeo_bin()
            .current_dir(&ws.0)
            .args([
                "build",
                "lib.zeo",
                "-o",
                "lib.wasm",
                "--kind",
                "shared-library",
                "--platform",
                platform,
                "--backend",
                "direct-wasm",
            ])
            .args(options)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!ws.join("lib.wasm").exists());
    }
}

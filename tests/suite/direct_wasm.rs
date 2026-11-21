use crate::common::{self, Workspace};
use wasmi::{Engine, Instance, Linker, Module, Store};

const SCALAR: &str = "extern C fn host_step(x: i32) -> i32; extern C fn unused(x: i32) -> i32;
export C fn step(x: i32) -> i32 { unsafe { return host_step(x); } }";

fn build(workspace: &Workspace, source: &str, backend: &str) -> std::process::Output {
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
    ]);
    if backend == "direct-wasm" {
        cmd.args(["--backend", backend])
            .env("ZEO_WASM_TOOLCHAIN_DIR", workspace.0.join("absent-sdk"))
            .env("CC", workspace.0.join("absent-compiler"));
    }
    cmd.output().unwrap()
}

fn instantiate(
    workspace: &Workspace,
    source: &str,
    backend: &str,
) -> (Store<()>, Module, Instance) {
    let output = build(workspace, source, backend);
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

fn scalar(workspace: &Workspace, backend: &str) {
    let (mut store, module, instance) = instantiate(workspace, SCALAR, backend);
    let imports: Vec<_> = module.imports().map(|i| (i.module(), i.name())).collect();
    assert_eq!(imports, [("env", "host_step")]);
    assert!(instance.get_memory(&store, "memory").is_some());
    if backend == "direct-wasm" {
        assert_eq!(module.exports().count(), 2);
    }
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
    );
    assert!(!tail.status.success());
    assert!(String::from_utf8_lossy(&tail.stderr).contains("direct-wasm"));
    let bytes = std::fs::read(workspace.0.join("output.wasm")).unwrap();
    let rejected = build(
        &workspace,
        "export C fn too_wide(x: i64) -> i64 { return x; }",
        "direct-wasm",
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

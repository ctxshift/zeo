use crate::common::{self, Workspace};
use wasmi::{Engine, Linker, Module, Store};
use wasmparser::{Parser, Payload, TypeRef, Validator};

const DEPENDENCIES: &str =
    "[dependencies]\nstd = { registry = 'zeo', package = 'zeo-std', version = '0.2.4' }";
const APP: &str =
    "use std; export C fn increment(x: u32) -> u32 { return std.num.wrapping_add(x, 1); }";

fn build_targets(ws: &Workspace, sources: &str, selection: &str) {
    ws.write_file(
        "package.toml",
        &format!(
            "manifest-version = 1\n{sources}\n[package]\nname = 'consumer'\nversion = '1.0.0'\nsource-root = 'src'\n{DEPENDENCIES}
[targets.wasm32]
kind = 'shared-library'
root-module = 'app'
platform = 'wasm32-freestanding'
{selection}
[targets.wasm64]
kind = 'shared-library'
root-module = 'app'
platform = 'wasm64-freestanding'
{selection}
[targets.host]
kind = 'executable'
root-module = 'host'"
        ),
    );
    let lock = ws.zeo(&["lock", "package.toml", "--package-cache", "store"]);
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
}

fn package_store(ws: &Workspace, header: &str) {
    ws.write_file(
        "store/zeo/zeo-std/0.2.4/package.toml",
        "manifest-version = 1\ncommon-sources = ['src/native/shim.c']\n[package]\nname = 'zeo-std'\nnamespace = 'std'\nversion = '0.2.4'\nsource-root = 'src'\n[dependencies]\ncore = { registry = 'zeo', package = 'zeo-core', version = '0.2.3' }",
    );
    ws.write_file("store/zeo/zeo-std/0.2.4/src/native/shim.c", "extern unsigned core_step(unsigned); unsigned std_step(unsigned x) { return core_step(x); }\n");
    ws.write_file(
        "store/zeo/zeo-core/0.2.3/package.toml",
        "manifest-version = 1\ncommon-sources = ['src/native/core.c']\n[package]\nname = 'zeo-core'\nnamespace = 'core'\nversion = '0.2.3'\nsource-root = 'src'\n[dependencies]\nhelper = { registry = 'zeo', package = 'helper', version = '1.0.0' }",
    );
    ws.write_file("store/zeo/zeo-core/0.2.3/src/native/core.c", &format!("{header}\nextern unsigned leaf(unsigned); unsigned core_step(unsigned x) {{ return leaf(x); }}\n"));
    ws.write_file("store/zeo/helper/1.0.0/package.toml", "manifest-version = 1\ncommon-sources = ['src/leaf.c']\n[package]\nname = 'helper'\nversion = '1.0.0'\nsource-root = 'src'");
    ws.write_file(
        "store/zeo/helper/1.0.0/src/leaf.c",
        &format!("{header}\nunsigned leaf(unsigned x) {{ return x+1; }}\n"),
    );
}

fn check_modules(ws: &Workspace) {
    for target in ["wasm32", "wasm64"] {
        let output = ws.zeo(&[
            "build",
            "package.toml",
            "--target",
            target,
            "--locked",
            "--package-cache",
            "store",
            "-o",
            "app.wasm",
        ]);
        assert!(
            output.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        check_increment(ws, target);
    }
}

fn check_increment(ws: &Workspace, target: &str) {
    let engine = Engine::default();
    let bytes = std::fs::read(ws.join("app.wasm")).unwrap();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    assert_eq!(module.imports().count(), 0, "unexpected import in {target}");
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    assert_eq!(
        instance
            .get_memory(&store, "memory")
            .unwrap()
            .ty(&store)
            .is_64(),
        target == "wasm64"
    );
    let increment = instance
        .get_typed_func::<u32, u32>(&store, "increment")
        .unwrap();
    assert_eq!(increment.call(&mut store, 41).unwrap(), 42);
    assert_eq!(increment.call(&mut store, u32::MAX).unwrap(), 0);
}

fn build_zeo_target(ws: &Workspace, target: &str, backend: &str, options: &[&str]) -> String {
    let mut args = vec![
        "build",
        "package.toml",
        "--target",
        target,
        "--locked",
        "--package-cache",
        "store",
        "--backend",
        backend,
        "--explain",
    ];
    args.extend(options);
    let output = ws.zeo(&args);
    let explain = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {explain}");
    explain.into_owned()
}

fn check_unused_native_sources(ws: &Workspace) {
    for target in ["wasm32", "wasm64"] {
        for warm in [false, true] {
            let explain =
                build_zeo_target(ws, target, "direct-wasm", &["--emit-object", "-o", "app.o"]);
            assert!(
                !explain.lines().any(|line| line.starts_with("object ")
                    || line.starts_with("C ")
                    || line.starts_with("link:")),
                "{explain}"
            );
            if warm {
                assert!(explain.contains("check: reused"), "{explain}");
            }
        }
        let bytes = std::fs::read(ws.join("app.o")).unwrap();
        Validator::new().validate_all(&bytes).unwrap();
        let mut linking = false;
        let mut memory = false;
        for payload in Parser::new(0).parse_all(&bytes) {
            match payload.unwrap() {
                Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        let import = import.unwrap();
                        assert!(!matches!(import.ty, TypeRef::Func(_)), "{import:?}");
                        if let TypeRef::Memory(ty) = import.ty {
                            memory = true;
                            assert_eq!(ty.memory64, target == "wasm64");
                        }
                    }
                }
                Payload::CustomSection(section) if section.name() == "linking" => linking = true,
                _ => {}
            }
        }
        assert!(linking && memory, "missing object sections for {target}");
        let explain = build_zeo_target(ws, target, "direct-wasm", &["-o", "app.wasm"]);
        assert!(explain.contains("check: reused"), "{explain}");
        check_increment(ws, target);
        if has_sdk() {
            build_zeo_target(ws, target, "c", &["-o", "app.wasm"]);
            check_increment(ws, target);
        }
    }
}

fn has_sdk() -> bool {
    if common::wasi::selection_receipt().is_some() {
        return true;
    }
    assert!(
        std::env::var_os("ZEO_REQUIRE_WASM_TESTS").is_none(),
        "missing Wasm SDK receipt"
    );
    false
}

#[test]
fn freestanding_intrinsics_skip_hosted_shims_and_keep_root_native_sources() {
    let ws = Workspace::new("zeo-freestanding-packages");
    package_store(
        &ws,
        "#ifdef __wasm__\n#error hosted-only header dependency\n#endif",
    );
    ws.write_file("src/app/main.zeo", APP);
    ws.write_file("src/host/main.zeo", "extern C fn std_step(x: u32) -> u32; fn main() -> i32 { unsafe { if std_step(41) == 42 { return 0; } } return 1; }");
    build_targets(&ws, "", "");
    let host = common::zeo_bin()
        .current_dir(&ws.0)
        .args([
            "build",
            "--target",
            "host",
            "--locked",
            "--package-cache",
            "store",
            "-o",
        ])
        .arg(ws.executable())
        .output()
        .unwrap();
    assert!(
        host.status.success(),
        "{}",
        String::from_utf8_lossy(&host.stderr)
    );
    assert!(ws.run_exe().success());
    if has_sdk() {
        check_modules(&ws);
        ws.write_file("src/app/main.zeo", "use std; extern C fn one() -> u32; export C fn increment(x: u32) -> u32 { unsafe { return std.num.wrapping_add(x, one()); } }");
        ws.write_file("src/native/root.c", "unsigned one(void) { return 1; }");
        build_targets(
            &ws,
            "wasi-sources = ['src/native/root.c']",
            "native-dependencies = []",
        );
        check_modules(&ws);
        let skipped_source = "store/zeo/zeo-core/0.2.3/src/native/core.c";
        let original = std::fs::read(ws.join(skipped_source)).unwrap();
        let collision = ws.zeo(&[
            "build",
            "--target",
            "wasm32",
            "--locked",
            "--package-cache",
            "store",
            "-o",
            skipped_source,
        ]);
        assert!(!collision.status.success());
        assert_eq!(std::fs::read(ws.join(skipped_source)).unwrap(), original);
    }
}

#[test]
fn freestanding_native_calls_retain_the_transitive_c_dependency() {
    if !has_sdk() {
        return;
    }
    let ws = Workspace::new("zeo-freestanding-native-closure");
    package_store(&ws, "");
    ws.write_file("store/zeo/zeo-std/0.2.4/src/ops/ops.zeo", "extern C fn std_step(x: u32) -> u32; pub fn step(x: u32) -> u32 { unsafe { return std_step(x); } }");
    ws.write_file(
        "src/app/main.zeo",
        "use std.ops as ops; export C fn increment(x: u32) -> u32 { return ops.step(x); }",
    );
    build_targets(&ws, "", "native-dependencies = []");
    check_modules(&ws);

    ws.write_file("src/app/main.zeo", "extern C fn root_step(x: u32) -> u32; export C fn increment(x: u32) -> u32 { unsafe { return root_step(x); } }");
    ws.write_file("src/native/root.c", "extern unsigned std_step(unsigned); unsigned root_step(unsigned x) { return std_step(x); }");
    for selection in ["", "native-dependencies = ['std']"] {
        build_targets(&ws, "wasi-sources = ['src/native/root.c']", selection);
        check_modules(&ws);
    }
}

#[test]
fn freestanding_integer_calls_skip_unused_core_foreign_declarations() {
    let ws = Workspace::new("zeo-freestanding-core-declarations");
    package_store(&ws, "#error unused Core native code");
    ws.write_file(
        "store/zeo/zeo-core/0.2.3/src/decimal/main.zeo",
        "use core; extern C fn core_step(x: u32) -> u32; extern C fn parse_float() -> f64;
        pub fn unused_wrapper(x: u32) -> u32 { unsafe { return core_step(x); } }
        pub fn integer_step(x: u32) -> u32 { return core.num.wrapping_add(x, 1); }",
    );
    ws.write_file(
        "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
        "use core.decimal as decimal; pub fn step(x: u32) -> u32 { return decimal.integer_step(x); }",
    );
    ws.write_file(
        "src/app/main.zeo",
        "use std.ops as ops; export C fn increment(x: u32) -> u32 { return ops.step(x); }",
    );
    build_targets(&ws, "", "");
    check_unused_native_sources(&ws);
}

#[test]
fn freestanding_specialization_skips_comptime_dead_std_foreign_call() {
    let ws = Workspace::new("zeo-freestanding-std-specialization");
    package_store(&ws, "#error unused Std native dependency");
    ws.write_file(
        "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
        "use std; extern C fn std_step(x: u32) -> u32;
        pub fn step<comptime HOSTED: bool>(x: u32) -> u32 {
            comptime if HOSTED { unsafe { return std_step(x); } }
            return std.num.wrapping_add(x, 1);
        }",
    );
    ws.write_file(
        "src/app/main.zeo",
        "use std.ops as ops; export C fn increment(x: u32) -> u32 {
            return ops.step::<comptime false>(x);
        }",
    );
    build_targets(&ws, "", "");
    check_unused_native_sources(&ws);
}

#[test]
fn freestanding_c_skips_imports_after_comptime_selected_return() {
    if !has_sdk() {
        return;
    }
    let ws = Workspace::new("zeo-freestanding-early-return");
    package_store(
        &ws,
        "#error native package selected after unconditional return",
    );
    ws.write_file(
        "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
        "use std; extern C fn std_step(x: u32) -> u32;
        pub fn step<comptime FALLBACK: bool>(x: u32) -> u32 {
            comptime if FALLBACK {
                if x == 41 { return 42; } else { { return std.num.wrapping_add(x, 1); } }
            }
            unsafe { return std_step(x); }
        }",
    );
    for fallback in [true, false] {
        ws.write_file(
            "src/app/main.zeo",
            &format!(
                "use std.ops as ops; export C fn increment(x: u32) -> u32 {{
                    return ops.step::<comptime {fallback}>(x);
                }}"
            ),
        );
        if !fallback {
            package_store(&ws, "");
        }
        build_targets(&ws, "", "native-dependencies = []");
        for target in ["wasm32", "wasm64"] {
            build_zeo_target(&ws, target, "c", &["--profile", "debug", "-o", "app.wasm"]);
            check_increment(&ws, target);
        }
    }
}

fn check_freestanding_match_imports(backend: &str) {
    let sdk = has_sdk();
    if backend == "c" && !sdk {
        return;
    }
    let ws = Workspace::new("zeo-freestanding-match-exit");
    package_store(
        &ws,
        "#error native package selected after exhaustive return",
    );
    ws.write_file(
        "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
        "use std; extern C fn std_step(x: u32) -> u32;
        pub fn step<comptime EXITS: bool, comptime DISPATCH: bool, comptime DISCARD: bool>(x: u32) -> u32 {
            comptime if DISCARD {
                _ = match x { 41 => { return 42; } _ => { return std.num.wrapping_add(x, 1); } };
            } else {
                comptime if EXITS {
                    comptime if DISPATCH {
                        dispatch match x { 41 => { return 42; } _ => { return std.num.wrapping_add(x, 1); } }
                    } else {
                        match x { 41 => { return 42; } _ => { return std.num.wrapping_add(x, 1); } }
                    }
                } else {
                    _ = match x { _ if x == 41 => { return 42; } _ => 0 };
                }
            }
            unsafe { return std_step(x); }
        }",
    );
    for (exits, dispatch, discard) in [
        (true, false, false),
        (true, true, false),
        (true, false, true),
        (false, false, false),
    ] {
        if !exits {
            if !sdk {
                break;
            }
            package_store(&ws, "");
            ws.write_file(
                "store/zeo/zeo-std/0.2.4/src/native/shim.c",
                "extern unsigned core_step(unsigned); unsigned std_step(unsigned x) { return x == 41 ? 1000 : core_step(x); }",
            );
        }
        ws.write_file(
            "src/app/main.zeo",
            &format!(
                "use std.ops as ops; export C fn increment(x: u32) -> u32 {{
                    return ops.step::<comptime {exits}, comptime {dispatch}, comptime {discard}>(x);
                }}"
            ),
        );
        build_targets(&ws, "", "native-dependencies = []");
        for target in ["wasm32", "wasm64"] {
            build_zeo_target(&ws, target, backend, &["-o", "app.wasm"]);
            check_increment(&ws, target);
        }
    }
}

#[test]
fn freestanding_c_selects_imports_by_match_fallthrough() {
    check_freestanding_match_imports("c");
}

#[test]
fn freestanding_direct_wasm_selects_imports_by_match_fallthrough() {
    check_freestanding_match_imports("direct-wasm");
}

#[test]
fn freestanding_address_taken_function_keeps_its_native_dependency() {
    if !has_sdk() {
        return;
    }
    let ws = Workspace::new("zeo-freestanding-native-callback");
    package_store(&ws, "");
    ws.write_file(
        "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
        "extern C fn std_step(x: u32) -> u32;
        fn step(x: u32) -> u32 { unsafe { return std_step(x); } }
        pub fn select() -> Callback<u32, u32> { return step; }",
    );
    ws.write_file(
        "src/app/main.zeo",
        "use std.ops as ops; export C fn increment(x: u32) -> u32 {
            const callback = ops.select();
            return callback(x);
        }",
    );
    build_targets(&ws, "", "native-dependencies = []");
    for target in ["wasm32", "wasm64"] {
        for backend in ["direct-wasm", "c"] {
            build_zeo_target(&ws, target, backend, &["-o", "app.wasm"]);
            check_increment(&ws, target);
        }
        let object = ws.zeo(&[
            "build",
            "--target",
            target,
            "--locked",
            "--package-cache",
            "store",
            "--backend",
            "direct-wasm",
            "--emit-object",
            "-o",
            "app.o",
        ]);
        let stderr = String::from_utf8_lossy(&object.stderr);
        assert!(!object.status.success(), "{target}: {stderr}");
        assert!(
            stderr.contains("does not support native sources"),
            "{stderr}"
        );
        assert!(!ws.join("app.o").exists());
    }

    ws.write_file(
        "store/zeo/zeo-std/0.2.4/src/ops/main.zeo",
        "extern C fn std_step(x: u32) -> u32;
        fn step(x: u32) -> u32 { unsafe { return std_step(x); } }
        static STEP: Callback<u32, u32> = step;
        pub fn select() -> Callback<u32, u32> { return STEP; }",
    );
    build_targets(&ws, "", "native-dependencies = []");
    check_modules(&ws);
}

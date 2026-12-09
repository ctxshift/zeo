use crate::common::{self, Workspace};
use wasmi::{Engine, Instance, Linker, Module, Store};
mod atomic;
mod control;
mod memory;
mod numeric;
mod optimize;
mod vector;
mod wasm64;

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
        "fn wide(x: u128) -> u128 { return x; } export C fn unsupported_wide() -> bool { return wide(1) == 1; }",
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
fn direct_wasm_rejects_explicit_tail_return_with_a_local_borrow() {
    let workspace = Workspace::new("zeo-direct-wasm");
    let source = r"
        fn read(value: &i32) -> i32 { return *value; }
        export C fn run(value: i32) -> i32 {
            const local = value + 2;
            tail return read(&local);
        }
    ";
    let ordinary = source.replace("tail return", "return");
    let (mut store, _, instance) = instantiate(&workspace, &ordinary, "direct-wasm", true);
    let run = instance.get_typed_func::<i32, i32>(&store, "run").unwrap();
    assert_eq!(run.call(&mut store, 40).unwrap(), 42);

    for _ in 0..2 {
        let output = build(&workspace, source, "direct-wasm", true);
        assert!(!output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("direct-wasm does not support this statement or cleanup"),
            "{stderr}"
        );
        assert!(stderr.contains("[E9000]"), "{stderr}");
    }
}

#[test]
fn direct_wasm_integer_boundaries_and_tagged_words() {
    let source = r"
        use intrinsic;
        export C fn tag(value: i64) -> usize {
            return intrinsic.num.wrapping_shl(intrinsic.num.truncate(usize, value), 4) | 3;
        }
        export C fn untag(term: usize) -> i64 {
            return intrinsic.num.assert_exact(i64, intrinsic.num.truncate(isize, term) >> 4);
        }
        export C fn narrow(value: i64) -> u8 { return intrinsic.num.assert_exact(u8, value); }
        export C fn product(a: i64, b: i64) -> i64 { return a * b; }
        export C fn narrow_sum(a: u8, b: u8) -> u8 { return a + b; }
        export C fn delta(a: i64, b: i64) -> i64 { return a - b; }
        export C fn shifted(a: i16, n: u32) -> i16 {
            return intrinsic.num.wrapping_shl(a, n);
        }
    ";
    let ws = Workspace::new("direct-tagged-word");
    for checks in [true, false] {
        let (mut store, _, instance) = instantiate(&ws, source, "direct-wasm", checks);
        let tag = instance.get_typed_func::<i64, i32>(&store, "tag").unwrap();
        let untag = instance
            .get_typed_func::<i32, i64>(&store, "untag")
            .unwrap();
        for value in [-134_217_728, -42, 0, 42, 134_217_727] {
            let tagged = tag.call(&mut store, value).unwrap();
            assert_eq!(tagged & 15, 3);
            assert_eq!(untag.call(&mut store, tagged).unwrap(), value);
        }
        let narrow = instance
            .get_typed_func::<i64, i32>(&store, "narrow")
            .unwrap();
        assert_eq!(narrow.call(&mut store, 255).unwrap(), 255);
        assert!(narrow.call(&mut store, -1).is_err());
        assert!(narrow.call(&mut store, 256).is_err());
        let product = instance
            .get_typed_func::<(i64, i64), i64>(&store, "product")
            .unwrap();
        assert_eq!(product.call(&mut store, (i64::MIN, 1)).unwrap(), i64::MIN);
        assert_eq!(product.call(&mut store, (i64::MIN, 0)).unwrap(), 0);
        let narrow_sum = instance
            .get_typed_func::<(i32, i32), i32>(&store, "narrow_sum")
            .unwrap();
        let delta = instance
            .get_typed_func::<(i64, i64), i64>(&store, "delta")
            .unwrap();
        let shifted = instance
            .get_typed_func::<(i32, i32), i32>(&store, "shifted")
            .unwrap();
        assert_eq!(shifted.call(&mut store, (0x4000, 1)).unwrap(), -32768);
        assert!(shifted.call(&mut store, (1, 16)).is_err());
        assert_eq!(delta.call(&mut store, (0, i64::MAX)).unwrap(), -i64::MAX);
        if checks {
            assert!(delta.call(&mut store, (0, i64::MIN)).is_err());
            assert!(product.call(&mut store, (i64::MIN, -1)).is_err());
            assert!(narrow_sum.call(&mut store, (255, 1)).is_err());
        } else {
            assert_eq!(delta.call(&mut store, (0, i64::MIN)).unwrap(), i64::MIN);
            assert_eq!(product.call(&mut store, (i64::MIN, -1)).unwrap(), i64::MIN);
            assert_eq!(narrow_sum.call(&mut store, (255, 1)).unwrap(), 0);
        }
    }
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
        ("host", &[][..], "freestanding shared-library"),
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

fn mixed_result(ws: &Workspace) -> i32 {
    let engine = Engine::default();
    let bytes = std::fs::read(ws.join("build/app.wasm")).unwrap();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    assert_eq!(module.imports().count(), 0);
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    instance
        .get_typed_func::<(), i32>(&store, "result")
        .unwrap()
        .call(&mut store, ())
        .unwrap()
}

#[test]
fn direct_wasm_relinks_cached_c_and_cpp_without_clang() {
    let Some(mut receipt) = common::wasi::selection_receipt() else {
        assert!(
            std::env::var_os("ZEO_REQUIRE_WASM_TESTS").is_none(),
            "missing Wasm SDK receipt"
        );
        return;
    };
    let ws = Workspace::new("zeo mixed wasm");
    let compiler = std::path::PathBuf::from(receipt["sdk"]["path"].as_str().unwrap());
    let private_bin = ws.join("sdk/bin");
    std::fs::create_dir_all(&private_bin).unwrap();
    // The Linux SDK executables load shared libraries from ../lib.
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        compiler.parent().unwrap().parent().unwrap().join("lib"),
        ws.join("sdk/lib"),
    )
    .unwrap();
    let linker_name = format!("wasm-ld{}", std::env::consts::EXE_SUFFIX);
    let private_compiler = private_bin.join(compiler.file_name().unwrap());
    // Copying the tools keeps this test independent of filesystem hard-link support.
    std::fs::copy(&compiler, &private_compiler).unwrap();
    std::fs::copy(
        compiler.with_file_name(&linker_name),
        private_bin.join(linker_name),
    )
    .unwrap();
    receipt["sdk"]["path"] = serde_json::json!(private_compiler);
    ws.write_file("sdk/selection.json", &receipt.to_string());
    ws.write_file("package.toml", "manifest-version = 1\nwasi-sources = ['src/shim.c', 'src/value.cpp']\n[package]\nname = 'mixed'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'shared-library'\nplatform = 'wasm32-freestanding'\nroot-module = 'app'\n");
    ws.write_file(
        "src/shim.c",
        "extern int value(int);\nint shim(int n) { return value(n); }\n",
    );
    ws.write_file("src/value.cpp", "#include \"outer.h\"\ntemplate<int N> int plus(int n) { return n + N; }\nextern \"C\" int value(int n) { return plus<OFFSET>(n); }\n");
    ws.write_file("src/outer.h", "#include \"inner $offset.h\"\n");
    ws.write_file("src/inner $offset.h", "#define OFFSET 7\n");
    let zeo = |arg| {
        ws.write_file("src/app/main.zeo", &format!("extern C fn shim(x: i32) -> i32;\nfn run(arg: i32) -> i32 {{ unsafe {{ return shim(arg); }} }}\nexport C fn result() -> i32 {{ return run({arg}); }}\n"));
    };
    let build = || {
        common::zeo_bin()
            .current_dir(&ws.0)
            .env("ZEO_WASM_TOOLCHAIN_DIR", ws.join("sdk"))
            .args([
                "build",
                "--backend",
                "direct-wasm",
                "--explain",
                "-o",
                "build/app.wasm",
            ])
            .output()
            .unwrap()
    };
    let assert_built = |result: std::process::Output| {
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    zeo(1);
    assert_built(build());
    assert_eq!(mixed_result(&ws), 8);
    std::fs::remove_file(&private_compiler).unwrap();
    zeo(2);
    assert_built(build());
    assert_eq!(mixed_result(&ws), 9);
    ws.write_file("src/inner $offset.h", "#define OFFSET 10\n");
    assert!(
        !build().status.success(),
        "changed transitive header requires Clang"
    );
    assert_eq!(mixed_result(&ws), 9);
    std::fs::copy(compiler, &private_compiler).unwrap();
    let rebuilt = build();
    let explanation = String::from_utf8_lossy(&rebuilt.stderr);
    assert!(explanation.contains("shim.c: reused"), "{explanation}");
    assert!(explanation.contains("value.cpp: compiled"), "{explanation}");
    assert_built(rebuilt);
    assert_eq!(mixed_result(&ws), 12);

    ws.write_file(
        "src/app/main.zeo",
        r#"extern C fn shim(x: i32) -> i32;
export C fn result() -> i32 {
    unsafe {
        if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(b"")) { return 0; }
        return shim(2);
    }
}"#,
    );
    assert_built(build());
    assert_eq!(mixed_result(&ws), 12);

    ws.write_file(
        "src/app/main.zeo",
        "extern C fn shim() -> i32;\nexport C fn result() -> i32 { unsafe { return shim(); } }",
    );
    let incompatible = build();
    assert!(!incompatible.status.success());
    let diagnostic = String::from_utf8_lossy(&incompatible.stderr);
    assert!(diagnostic.contains("signature mismatch"), "{diagnostic}");
    assert_eq!(mixed_result(&ws), 12);

    ws.write_file(
        "src/app/main.zeo",
        r#"use intrinsic;
extern C fn shim(x: i32) -> i32;
struct Cell { value: i32, }
static mut SEED: i32 = 4;
export C fn result() -> i32 {
    const cell = Cell { value: 5 };
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var buffer = intrinsic.mem.allocate_heap_or_panic(&heap, 8, 27);
    defer intrinsic.mem.release(move buffer);
    const first = b"ab";
    const second = b"\x80\x00z";
    const contents = intrinsic.mem.slice(&buffer);
    if contents[7] == 27 && first[1] == b'b' {
        if second[2] == b'z' {
            unsafe { SEED += 1; return shim(SEED + cell.value); }
        }
    }
    return 0;
}"#,
    );
    assert_built(build());
    assert_eq!(mixed_result(&ws), 20);

    ws.write_file("src/app/main.zeo", "extern C fn shim(x: i32) -> i32; extern C fn clock() -> i32; export C fn result() -> i32 { unsafe { return shim(clock()); } }");
    assert_built(build());
    let bytes = std::fs::read(ws.join("build/app.wasm")).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    let imports: Vec<_> = module.imports().map(|i| (i.module(), i.name())).collect();
    assert_eq!(imports, [("env", "clock")]);
    let mut store = Store::new(&engine, ());
    let mut linker = Linker::new(&engine);
    linker.func_wrap("env", "clock", || 32_i32).unwrap();
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let result = instance
        .get_typed_func::<(), i32>(&store, "result")
        .unwrap();
    assert_eq!(result.call(&mut store, ()).unwrap(), 42);

    ws.write_file(
        "src/shim.c",
        "extern int missing_c_symbol(int); int shim(int n) { return missing_c_symbol(n); }",
    );
    let missing = build();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing_c_symbol"));
    assert_eq!(std::fs::read(ws.join("build/app.wasm")).unwrap(), bytes);
}

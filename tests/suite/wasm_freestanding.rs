use crate::common;

use common::wasi::installed_tools;
use std::process::Command;

#[test]
fn freestanding_wasm_emit_c_maps_exports_imports_and_pointer_width() {
    let directory = common::next_temp_dir("zeo-wasm-freestanding-emit");
    let source = directory.join("core.zeo");
    std::fs::write(
        &source,
        "extern C fn host_log(code: i32) -> i32;\nexport C fn add_and_log(a: i32, b: i32) -> i32 {\n    const sum = a + b;\n    unsafe {\n        return host_log(sum);\n    }\n}\n",
    )
    .unwrap();

    let out32 = directory.join("core32.c");
    let emit32 = common::zeo_bin()
        .args(["emit-c", source.to_str().unwrap(), "-o"])
        .arg(&out32)
        .args([
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
        ])
        .output()
        .unwrap();
    assert!(
        emit32.status.success(),
        "{}",
        String::from_utf8_lossy(&emit32.stderr)
    );
    let c32 = std::fs::read_to_string(&out32).unwrap();
    assert!(
        c32.contains("__attribute__((visibility(\"default\")))"),
        "{c32}"
    );
    assert!(c32.contains("ZEO_EXPORT int32_t add_and_log("), "{c32}");
    assert!(c32.contains("int32_t host_log("), "{c32}");
    assert!(c32.contains("#define memcpy __builtin_memcpy"), "{c32}");

    let out64 = directory.join("core64.c");
    let emit64 = common::zeo_bin()
        .args(["emit-c", source.to_str().unwrap(), "-o"])
        .arg(&out64)
        .args([
            "--platform",
            "wasm64-freestanding",
            "--kind",
            "shared-library",
        ])
        .output()
        .unwrap();
    assert!(
        emit64.status.success(),
        "{}",
        String::from_utf8_lossy(&emit64.stderr)
    );
    let c64 = std::fs::read_to_string(&out64).unwrap();
    assert!(c64.contains("ZEO_EXPORT int32_t add_and_log("), "{c64}");

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn freestanding_wasm_cli_rejects_invalid_pointer_bits_and_static_library() {
    let directory = common::next_temp_dir("zeo-wasm-freestanding-cli-errors");
    let source = directory.join("mod.zeo");
    std::fs::write(&source, "export C fn ping() -> i32 { return 7; }\n").unwrap();

    let bad_kind = common::zeo_bin()
        .args(["emit-c", source.to_str().unwrap(), "-o"])
        .arg(directory.join("out.c"))
        .args([
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "static-library",
        ])
        .output()
        .unwrap();
    assert!(!bad_kind.status.success());
    assert!(
        String::from_utf8_lossy(&bad_kind.stderr)
            .contains("must use kind = 'executable' or 'shared-library'"),
        "{}",
        String::from_utf8_lossy(&bad_kind.stderr)
    );

    let bad_bits32 = common::zeo_bin()
        .args(["emit-c", source.to_str().unwrap(), "-o"])
        .arg(directory.join("out.c"))
        .args([
            "--platform",
            "wasm32-freestanding",
            "--kind",
            "shared-library",
            "--target-pointer-bits",
            "64",
        ])
        .output()
        .unwrap();
    assert!(!bad_bits32.status.success());
    assert!(
        String::from_utf8_lossy(&bad_bits32.stderr)
            .contains("wasm32-freestanding requires 32-bit pointers"),
        "{}",
        String::from_utf8_lossy(&bad_bits32.stderr)
    );

    let bad_bits64 = common::zeo_bin()
        .args(["emit-c", source.to_str().unwrap(), "-o"])
        .arg(directory.join("out.c"))
        .args([
            "--platform",
            "wasm64-freestanding",
            "--kind",
            "shared-library",
            "--target-pointer-bits",
            "32",
        ])
        .output()
        .unwrap();
    assert!(!bad_bits64.status.success());
    assert!(
        String::from_utf8_lossy(&bad_bits64.stderr)
            .contains("wasm64-freestanding requires 64-bit pointers"),
        "{}",
        String::from_utf8_lossy(&bad_bits64.stderr)
    );

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn freestanding_wasm_builds_core_module_with_exports_and_imports() {
    let Some(tools) = installed_tools() else {
        return;
    };
    let directory = common::next_temp_dir("zeo-wasm-freestanding-build");
    let source = directory.join("module.zeo");
    std::fs::write(
        &source,
        "extern C fn host_add(x: i32) -> i32;\nexport C fn compute(a: i32, b: i32) -> i32 {\n    unsafe {\n        return host_add(a + b);\n    }\n}\n",
    )
    .unwrap();

    for (platform, name) in [
        ("wasm32-freestanding", "core32.wasm"),
        ("wasm64-freestanding", "core64.wasm"),
    ] {
        let output = directory.join(name);
        let built = common::zeo_bin()
            .args([
                "build",
                source.to_str().unwrap(),
                "--platform",
                platform,
                "--kind",
                "shared-library",
                "-o",
            ])
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{platform} build failed: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let bytes = std::fs::read(&output).unwrap();
        assert!(
            bytes.starts_with(b"\0asm\x01\0\0\0"),
            "{platform} did not produce a core wasm module"
        );
        let printed = Command::new(&tools.validator)
            .args(["print", output.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            printed.status.success(),
            "{}",
            String::from_utf8_lossy(&printed.stderr)
        );
        let wat = String::from_utf8_lossy(&printed.stdout);
        assert!(wat.contains("(import \"env\" \"host_add\""), "{wat}");
        assert!(wat.contains("(export \"compute\""), "{wat}");
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn freestanding_wasm_elides_atomics_without_fences() {
    let directory = common::next_temp_dir("zeo-wasm-freestanding-atomics");
    let source = directory.join("atomics.zeo");
    std::fs::write(
        &source,
        r"
        use intrinsic;
        struct Counters {
            a32: AtomicI32,
            ausize: AtomicUsize,
            a64: AtomicI64,
            au64: AtomicU64,
        }
        export C fn step(delta: i32) -> i32 {
            const c = Counters {
                a32: intrinsic.atomic.i32(10),
                ausize: intrinsic.atomic.usize(20),
                a64: intrinsic.atomic.i64(30),
                au64: intrinsic.atomic.u64(40),
            };
            const prev = intrinsic.atomic.wrapping_fetch_add(&c.a32, delta, Ordering.SeqCst);
            intrinsic.atomic.store(&c.ausize, 25, Ordering.Release);
            _ = intrinsic.atomic.compare_exchange(&c.a64, 30, 35, Ordering.AcqRel, Ordering.Acquire);
            _ = intrinsic.atomic.compare_exchange_weak(&c.au64, 40, 45, Ordering.SeqCst, Ordering.Relaxed);
            return prev + intrinsic.atomic.load(&c.a32, Ordering.Acquire);
        }
        ",
    )
    .unwrap();

    for (platform, c_name, wasm_name) in [
        ("wasm32-freestanding", "atomics32.c", "atomics32.wasm"),
        ("wasm64-freestanding", "atomics64.c", "atomics64.wasm"),
    ] {
        let out_c = directory.join(c_name);
        let emit = common::zeo_bin()
            .args(["emit-c", source.to_str().unwrap(), "-o"])
            .arg(&out_c)
            .args(["--platform", platform, "--kind", "shared-library"])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{platform} emit-c failed: {}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let c = std::fs::read_to_string(&out_c).unwrap();
        assert!(c.contains("#define ZEO_SINGLE_THREADED 1"), "{c}");
        assert!(
            !c.contains("__atomic") && !c.contains("_Interlocked"),
            "{c}"
        );

        if installed_tools().is_some() {
            let out_wasm = directory.join(wasm_name);
            let built = common::zeo_bin()
                .args([
                    "build",
                    source.to_str().unwrap(),
                    "--platform",
                    platform,
                    "--kind",
                    "shared-library",
                    "-o",
                ])
                .arg(&out_wasm)
                .output()
                .unwrap();
            assert!(
                built.status.success(),
                "{platform} build failed: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            let bytes = std::fs::read(&out_wasm).unwrap();
            assert!(bytes.starts_with(b"\0asm\x01\0\0\0"));
        }
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn freestanding_wasm_heap_allocator_and_vector_storage() {
    let directory = common::next_temp_dir("zeo-wasm-freestanding-heap");
    let source = directory.join("heap.zeo");
    std::fs::write(
        &source,
        r"
        use intrinsic;
        fn test_buffer_heap() -> Result<i32, AllocError> {
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            var first = try intrinsic.mem.allocate_heap(&heap, 4, 7);
            var second = intrinsic.mem.allocate_heap_or_panic(&heap, 80000, 9);
            match intrinsic.mem.resize(&mut first, 128, 4) {
                Result.Ok => {}
                Result.Err(_) => {
                    intrinsic.mem.release(move first);
                    intrinsic.mem.release(move second);
                    return Result.Ok(2);
                }
            }
            const left = intrinsic.mem.slice(&first);
            const right = intrinsic.mem.slice(&second);
            if intrinsic.mem.len(left) != 128 || left[0] != 7 || left[127] != 4 || intrinsic.mem.len(right) != 80000 || right[79999] != 9 {
                intrinsic.mem.release(move first);
                intrinsic.mem.release(move second);
                return Result.Ok(3);
            }
            intrinsic.mem.release(move first);
            intrinsic.mem.release(move second);
            var third = intrinsic.mem.allocate_heap_or_panic(&heap, 32, 5);
            const third_slice = intrinsic.mem.slice(&third);
            const ok = intrinsic.mem.len(third_slice) == 32 && third_slice[0] == 5 && third_slice[31] == 5;
            intrinsic.mem.release(move third);
            if !ok { return Result.Ok(4); }
            return Result.Ok(0);
        }

        fn test_vector_storage() -> Result<i32, AllocError> {
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            var values = try intrinsic.storage.heap(i32, &heap, 1);
            defer intrinsic.storage.end(move values);
            match intrinsic.storage.push(&mut values, 20) {
                Result.Ok => {}
                Result.Err(value) => { return Result.Ok(value); }
            }
            try intrinsic.storage.grow(&mut values, 3);
            match intrinsic.storage.push(&mut values, 22) {
                Result.Ok => {}
                Result.Err(value) => { return Result.Ok(value); }
            }
            if intrinsic.storage.len(&values) != 2 || intrinsic.storage.capacity(&values) != 3 {
                return Result.Ok(1);
            }
            const first = intrinsic.storage.get(&values, 0);
            if *first != 20 { return Result.Ok(2); }
            var sum = 0;
            match intrinsic.storage.pop(&mut values) {
                Option.Some(v) => { sum = sum + v; }
                Option.None => { return Result.Ok(3); }
            }
            match intrinsic.storage.pop(&mut values) {
                Option.Some(v) => { sum = sum + v; }
                Option.None => { return Result.Ok(4); }
            }
            return Result.Ok(sum);
        }

        export C fn run_heap_checks() -> i32 {
            match test_buffer_heap() {
                Result.Ok(buf_status) => {
                    if buf_status != 0 { return buf_status; }
                }
                Result.Err(_) => { return 98; }
            }
            match test_vector_storage() {
                Result.Ok(v) => { return v; }
                Result.Err(_) => { return 99; }
            }
        }
        ",
    )
    .unwrap();

    let tools = installed_tools();
    for (platform, c_name, wasm_name) in [
        ("wasm32-freestanding", "heap32.c", "heap32.wasm"),
        ("wasm64-freestanding", "heap64.c", "heap64.wasm"),
    ] {
        let out_c = directory.join(c_name);
        let emit = common::zeo_bin()
            .args(["emit-c", source.to_str().unwrap(), "-o"])
            .arg(&out_c)
            .args(["--platform", platform, "--kind", "shared-library"])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{platform} emit-c failed: {}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let c = std::fs::read_to_string(&out_c).unwrap();
        assert!(c.contains("__builtin_wasm_memory_grow"), "{c}");
        assert!(c.contains("zeo_heap_alloc"), "{c}");

        if let Some(tools) = &tools {
            let out_wasm = directory.join(wasm_name);
            let built = common::zeo_bin()
                .args([
                    "build",
                    source.to_str().unwrap(),
                    "--platform",
                    platform,
                    "--kind",
                    "shared-library",
                    "-o",
                ])
                .arg(&out_wasm)
                .output()
                .unwrap();
            assert!(
                built.status.success(),
                "{platform} build failed: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            let bytes = std::fs::read(&out_wasm).unwrap();
            assert!(bytes.starts_with(b"\0asm\x01\0\0\0"));

            if platform == "wasm32-freestanding" {
                let run = Command::new(&tools.runtime)
                    .args(["run", "--invoke", "run_heap_checks"])
                    .arg(&out_wasm)
                    .output()
                    .unwrap();
                assert!(
                    run.status.success(),
                    "wasmtime failed: {}",
                    String::from_utf8_lossy(&run.stderr)
                );
                let stdout = String::from_utf8_lossy(&run.stdout);
                assert_eq!(stdout.trim(), "42", "unexpected output: {stdout}");
            }
        }
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn comptime_if_shares_one_source_between_host_and_freestanding_wasm() {
    let directory = common::next_temp_dir("zeo-comptime-platform-shared");
    let source = directory.join("shared.zeo");
    let existing = directory.join("probe.txt");
    std::fs::write(&existing, "ok").unwrap();
    let existing_str = existing.to_str().unwrap().replace('\\', "/");

    let shared_src = format!(
        r#"use intrinsic;

fn host_probe(path: Text) -> i32 {{
    comptime if intrinsic.comptime.is_host() {{
        if intrinsic.fs.exists(path) {{
            match intrinsic.net.bind("127.0.0.1", 0) {{
                Result.Ok(listener) => {{
                    const port = intrinsic.net.listener_port(&listener);
                    intrinsic.net.close_listener(move listener);
                    if port != 0 {{
                        return 42;
                    }}
                }}
                Result.Err(_) => {{}}
            }}
        }}
        return 1;
    }} else {{
        return 42;
    }}
}}

fn generic_target<T: Copy>(x: T) -> i32 {{
    comptime if intrinsic.comptime.is_wasm() {{
        _ = x;
        return 42;
    }} else {{
        _ = x;
        if intrinsic.fs.exists("{existing_str}") {{
            return 42;
        }}
        return 2;
    }}
}}

export C fn shared_entry() -> i32 {{
    const g = generic_target::<i32>(1);
    const p = comptime if intrinsic.comptime.is_wasm() {{
        42
    }} else if intrinsic.comptime.is_host() {{
        host_probe("{existing_str}")
    }} else {{
        0
    }};
    if g == 42 && p == 42 {{
        return 42;
    }}
    return 1;
}}

fn main() -> i32 {{
    return shared_entry();
}}
"#
    );
    std::fs::write(&source, shared_src).unwrap();

    // 1. Host build and execute
    let host_exe = directory.join(if cfg!(windows) {
        "shared_host.exe"
    } else {
        "shared_host"
    });
    let host_build = common::zeo_bin()
        .args(["build", source.to_str().unwrap(), "-o"])
        .arg(&host_exe)
        .output()
        .unwrap();
    assert!(
        host_build.status.success(),
        "host build failed: {}",
        String::from_utf8_lossy(&host_build.stderr)
    );
    assert_eq!(Command::new(&host_exe).status().unwrap().code(), Some(42));

    // 2. Freestanding wasm32 & wasm64 emit-c (and wasm32 execution when wasmtime is installed)
    let tools = installed_tools();
    for (platform, c_name, wasm_name) in [
        ("wasm32-freestanding", "shared32.c", "shared32.wasm"),
        ("wasm64-freestanding", "shared64.c", "shared64.wasm"),
    ] {
        let out_c = directory.join(c_name);
        let emit = common::zeo_bin()
            .args(["emit-c", source.to_str().unwrap(), "-o"])
            .arg(&out_c)
            .args(["--platform", platform, "--kind", "shared-library"])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{platform} emit-c failed: {}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let c = std::fs::read_to_string(&out_c).unwrap();
        assert!(c.contains("ZEO_EXPORT int32_t shared_entry("), "{c}");
        assert!(
            !c.contains("zeo_net_bind"),
            "host net code leaked to {platform}: {c}"
        );
        assert!(
            !c.contains("zeo_fs_exists"),
            "host fs code leaked to {platform}: {c}"
        );

        if let Some(tools) = &tools {
            let out_wasm = directory.join(wasm_name);
            let built = common::zeo_bin()
                .args([
                    "build",
                    source.to_str().unwrap(),
                    "--platform",
                    platform,
                    "--kind",
                    "shared-library",
                    "-o",
                ])
                .arg(&out_wasm)
                .output()
                .unwrap();
            assert!(
                built.status.success(),
                "{platform} build failed: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            let bytes = std::fs::read(&out_wasm).unwrap();
            assert!(bytes.starts_with(b"\0asm\x01\0\0\0"));

            if platform == "wasm32-freestanding" {
                let run = Command::new(&tools.runtime)
                    .args(["run", "--invoke", "shared_entry"])
                    .arg(&out_wasm)
                    .output()
                    .unwrap();
                assert!(
                    run.status.success(),
                    "wasmtime failed: {}",
                    String::from_utf8_lossy(&run.stderr)
                );
                let stdout = String::from_utf8_lossy(&run.stdout);
                assert_eq!(stdout.trim(), "42", "unexpected output: {stdout}");
            }
        }
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn freestanding_wasm_supports_typed_sync_locks_and_arc() {
    let directory = common::next_temp_dir("zeo-wasm-freestanding-sync");
    let source = directory.join("sync_wasm.zeo");
    std::fs::write(
        &source,
        r"
        use intrinsic;
        struct Shared {
            mu: Mutex<i32>,
            rw: RwLock<i32>,
        }
        fn drop_shared(a: Arc<Shared>) -> void {
            match intrinsic.sync.arc_release(move a) {
                Option.Some(owned) => {
                    intrinsic.sync.destroy(move owned.mu);
                    intrinsic.sync.destroy(move owned.rw);
                }
                Option.None => {}
            }
        }
        export C fn run_sync_checks() -> i32 {
            const arc_val: Arc<Shared> = intrinsic.sync.arc(Shared {
                mu: intrinsic.sync.mutex(10),
                rw: intrinsic.sync.rwlock(12),
            });
            const clone_val = intrinsic.sync.arc_clone(&arc_val);
            if intrinsic.sync.arc_count(&arc_val) != 2 {
                drop_shared(move clone_val);
                drop_shared(move arc_val);
                return 1;
            }
            {
                const s = intrinsic.sync.arc_get(&arc_val);
                var g = intrinsic.sync.lock(&(*s).mu);
                var contended = false;
                match intrinsic.sync.try_lock(&(*s).mu) {
                    Option.Some(extra) => {
                        intrinsic.sync.unlock(move extra);
                        contended = true;
                    }
                    Option.None => {}
                }
                if contended {
                    intrinsic.sync.unlock(move g);
                    drop_shared(move clone_val);
                    drop_shared(move arc_val);
                    return 2;
                }
                *intrinsic.sync.guard_get_mut(&mut g) = 30;
                intrinsic.sync.unlock(move g);
            }
            {
                const s = intrinsic.sync.arc_get(&arc_val);
                const rg = intrinsic.sync.read_lock(&(*s).rw);
                const bad_rw = *intrinsic.sync.guard_get(&rg) != 12;
                intrinsic.sync.unlock(move rg);
                if bad_rw {
                    drop_shared(move clone_val);
                    drop_shared(move arc_val);
                    return 3;
                }
            }
            match intrinsic.sync.arc_release(move clone_val) {
                Option.Some(early) => {
                    intrinsic.sync.destroy(move early.mu);
                    intrinsic.sync.destroy(move early.rw);
                    drop_shared(move arc_val);
                    return 4;
                }
                Option.None => {}
            }
            match intrinsic.sync.arc_release(move arc_val) {
                Option.Some(owned) => {
                    const mval = intrinsic.sync.into_inner(move owned.mu);
                    const rval = intrinsic.sync.into_inner(move owned.rw);
                    return mval + rval;
                }
                Option.None => { return 5; }
            }
        }
        ",
    )
    .unwrap();

    let tools = installed_tools();
    for (platform, c_name, wasm_name) in [
        ("wasm32-freestanding", "sync32.c", "sync32.wasm"),
        ("wasm64-freestanding", "sync64.c", "sync64.wasm"),
    ] {
        let out_c = directory.join(c_name);
        let emit = common::zeo_bin()
            .args(["emit-c", source.to_str().unwrap(), "-o"])
            .arg(&out_c)
            .args(["--platform", platform, "--kind", "shared-library"])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{platform} emit-c failed: {}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let c = std::fs::read_to_string(&out_c).unwrap();
        assert!(c.contains("#define ZEO_SINGLE_THREADED 1"), "{c}");
        assert!(c.contains("zeo_heap_alloc"), "{c}");
        assert!(
            !c.contains("__atomic") && !c.contains("_Interlocked"),
            "{c}"
        );

        if let Some(tools) = &tools {
            let out_wasm = directory.join(wasm_name);
            let built = common::zeo_bin()
                .args([
                    "build",
                    source.to_str().unwrap(),
                    "--platform",
                    platform,
                    "--kind",
                    "shared-library",
                    "-o",
                ])
                .arg(&out_wasm)
                .output()
                .unwrap();
            assert!(
                built.status.success(),
                "{platform} build failed: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            let bytes = std::fs::read(&out_wasm).unwrap();
            assert!(bytes.starts_with(b"\0asm\x01\0\0\0"));

            if platform == "wasm32-freestanding" {
                let run = Command::new(&tools.runtime)
                    .args(["run", "--invoke", "run_sync_checks"])
                    .arg(&out_wasm)
                    .output()
                    .unwrap();
                assert!(
                    run.status.success(),
                    "wasmtime failed: {}",
                    String::from_utf8_lossy(&run.stderr)
                );
                let stdout = String::from_utf8_lossy(&run.stdout);
                assert_eq!(stdout.trim(), "42", "unexpected output: {stdout}");
            }
        }
    }

    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn freestanding_wasm32_and_wasm64_execute_raw_ptr_and_heap_in_node() {
    if installed_tools().is_none() {
        return;
    }
    let Ok(node_ver) = Command::new("node").arg("--version").output() else {
        return;
    };
    if !node_ver.status.success() {
        return;
    }

    let directory = common::next_temp_dir("zeo-wasm64-node-exec");
    let source = directory.join("exec.zeo");
    std::fs::write(
        &source,
        concat!(
            include_str!("../fixtures/byte_search.zeo"),
            include_str!("../fixtures/text_search.zeo"),
            r"
        use intrinsic;

        export C fn ptr_bits() -> i32 {
            return intrinsic.comptime.pointer_bits();
        }

        export C fn sum_raw(ptr: RawPtr<i64>, count: usize) -> i64 {
            var total: i64 = 0;
            var i: usize = 0;
            unsafe {
                while i < count {
                    total = total + ptr[i];
                    i = i + 1;
                }
            }
            return total;
        }

        export C fn heap_sum(n: usize) -> i64 {
            var heap = intrinsic.mem.heap();
            defer intrinsic.mem.end(move heap);
            var buf = intrinsic.mem.allocate_heap_or_panic(&heap, n, 3);
            defer intrinsic.mem.release(move buf);
            const s = intrinsic.mem.slice(&buf);
            var total: i64 = 0;
            var i: usize = 0;
            while i < intrinsic.mem.len(s) {
                total = total + intrinsic.num.assert_exact(i64, s[i]);
                i = i + 1;
            }
            return total;
        }
        "
        ),
    )
    .unwrap();

    let wasm32_out = directory.join("exec32.wasm");
    let wasm64_out = directory.join("exec64.wasm");
    for (platform, out) in [
        ("wasm32-freestanding", &wasm32_out),
        ("wasm64-freestanding", &wasm64_out),
    ] {
        let built = common::zeo_bin()
            .args([
                "build",
                source.to_str().unwrap(),
                "--platform",
                platform,
                "--kind",
                "shared-library",
                "--profile",
                "shipping",
                "-o",
            ])
            .arg(out)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "zeo build for {platform} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
        assert!(out.is_file(), "missing {}", out.display());
    }

    let runner = directory.join("run_wasm.mjs");
    std::fs::write(
        &runner,
        r"import fs from 'node:fs';
import assert from 'node:assert/strict';

async function runCase(wasmPath, is64) {
  const bytes = fs.readFileSync(wasmPath);
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const { memory, ptr_bits, sum_raw, heap_sum } = instance.exports;
  assert.equal(ptr_bits(), is64 ? 64 : 32);

  assert.equal(instance.exports.probe_bytes(97), 42);
  assert.equal(instance.exports.probe_text(169), 42);
  const pageOffset = memory.buffer.byteLength;
  memory.grow(is64 ? 1n : 1);
  const view = new DataView(memory.buffer);
  const values = [10n, 20n, 30n, -18n];
  for (let i = 0; i < values.length; i++) {
    view.setBigInt64(pageOffset + i * 8, values[i], true);
  }

  const ptrArg = is64 ? BigInt(pageOffset) : pageOffset;
  const countArg = is64 ? 4n : 4;
  assert.equal(sum_raw(ptrArg, countArg), 42n);

  const lenArg = is64 ? 14n : 14;
  assert.equal(heap_sum(lenArg), 42n);
}

const [wasm32Path, wasm64Path] = process.argv.slice(2);
await runCase(wasm32Path, false);
await runCase(wasm64Path, true);
",
    )
    .unwrap();

    let run = Command::new("node")
        .arg(&runner)
        .arg(&wasm32_out)
        .arg(&wasm64_out)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "node wasm execution failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&directory);
}

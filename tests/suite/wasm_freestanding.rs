use crate::common;

use common::Workspace;
use common::wasi::installed_tools;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use wasmi::{Engine, F32, F64, Instance, Linker, Module, Store};

fn freestanding_tools_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        // Use the build's receipt validation and exercise the SDK and validator.
        let workspace = Workspace::new("zeo-wasm-toolchain-probe");
        let source = workspace.source("export C fn probe() -> i32 { return 0; }");
        let output = common::zeo_bin()
            .arg("build")
            .arg(source)
            .args([
                "--platform",
                "wasm64-freestanding",
                "--kind",
                "shared-library",
                "--cache-dir",
            ])
            .arg(workspace.join("cache"))
            .arg("-o")
            .arg(workspace.join("probe.wasm"))
            .output()
            .unwrap();
        if output.status.success() {
            return true;
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        // Other build failures may be compiler regressions and should fail the test.
        let unavailable = stderr.contains("WASI toolchain is missing")
            || stderr.contains("invalid WASI toolchain receipt:")
            || stderr.contains("WASI toolchain receipt has a different schema or host platform")
            || stderr.contains("SDK differs from the recorded installation")
            || stderr.contains("wasm-tools differs from the recorded installation")
            || stderr.contains("set ZEO_WASM_TOOLCHAIN_DIR")
            || stderr.contains("WASI setup supports")
            || stderr.contains("WASI runtime or validator version differs")
            || stderr.starts_with("error: cannot run ")
            || stderr.contains(" --version failed");
        assert!(
            unavailable && std::env::var_os("ZEO_REQUIRE_WASM_TESTS").is_none(),
            "freestanding toolchain probe failed: {stderr}"
        );
        eprintln!("skipping freestanding Wasm test: {}", stderr.trim());
        false
    })
}

fn instantiate_freestanding(
    source: &Path,
    platform: &str,
    profile: &str,
    float_mode: &str,
    runtime_checks: &str,
) -> (Store<()>, Instance) {
    let out = source.with_file_name(format!(
        "{platform}-{profile}-{float_mode}-{runtime_checks}.wasm"
    ));
    let built = common::zeo_bin()
        .arg("build")
        .arg(source)
        .args([
            "--platform",
            platform,
            "--kind",
            "shared-library",
            "--profile",
            profile,
            "--float-mode",
            float_mode,
            "--runtime-checks",
            runtime_checks,
            "-o",
        ])
        .arg(&out)
        .output()
        .unwrap();
    let build = format!("{platform} {profile}, {float_mode} floats, checks {runtime_checks}");
    assert!(
        built.status.success(),
        "{build}: {}",
        String::from_utf8_lossy(&built.stderr)
    );

    let engine = Engine::default();
    let module = Module::new(&engine, std::fs::read(out).unwrap()).unwrap();
    let imports: Vec<_> = module.imports().map(|i| (i.module(), i.name())).collect();
    assert!(
        imports.is_empty(),
        "{build}: unexpected imports {imports:?}"
    );
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    assert_eq!(
        memory.ty(&store).is_64(),
        platform == "wasm64-freestanding",
        "{build}"
    );
    (store, instance)
}

// A fixed seed per format and build gives each module the same raw-bit corpus.
fn fma_random_bits(state: &mut u64) -> [u8; 8] {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    state.to_le_bytes()
}

macro_rules! check_fma {
    ($native:ident, $wasm:ident, $quiet_bit:expr, $store:ident, $instance:ident, $export:literal, $build:expr) => {{
        let function = $instance
            .get_typed_func::<($wasm, $wasm, $wasm), $wasm>(&$store, $export)
            .unwrap();
        let mut check = |a: $native, b: $native, c: $native| {
            let expected = a.mul_add(b, c);
            let input = (a.to_bits(), b.to_bits(), c.to_bits());
            let result = function
                .call(
                    &mut $store,
                    (
                        $wasm::from_bits(input.0),
                        $wasm::from_bits(input.1),
                        $wasm::from_bits(input.2),
                    ),
                )
                .unwrap()
                .to_bits();
            if expected.is_nan() {
                assert!(
                    $native::from_bits(result).is_nan() && result & $quiet_bit != 0,
                    "{:?} {} {input:x?}: expected quiet NaN, got {result:x}",
                    $build,
                    $export
                );
            } else {
                assert_eq!(
                    result,
                    expected.to_bits(),
                    "{:?} {} {input:x?}",
                    $build,
                    $export
                );
            }
        };

        let tiny = $native::from_bits(1);
        let normal = $native::MIN_POSITIVE;
        let largest_subnormal = $native::from_bits(normal.to_bits() - 1);
        let max = $native::MAX;
        let half_ulp = $native::EPSILON / 2.0;
        let overflow_half_ulp = (max - max.next_down()) / 2.0;
        let special = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            tiny,
            -tiny,
            normal,
            largest_subnormal,
            max,
            -max,
            $native::INFINITY,
            $native::NEG_INFINITY,
            $native::NAN,
            $native::from_bits($native::INFINITY.to_bits() | 1),
        ];
        for a in special {
            for b in special {
                for c in special {
                    check(a, b, c);
                }
            }
        }
        for (a, b, c) in [
            (1.0 + $native::EPSILON, 1.0 - $native::EPSILON, -1.0),
            (1.5, 2.0, -3.0),
            (1.0, half_ulp, 1.0),
            (1.0, 3.0 * half_ulp, 1.0),
            (1.0 + $native::EPSILON, half_ulp, 1.0),
            (1.0 - half_ulp, half_ulp, 1.0),
            (1.5, 1.0 + $native::EPSILON, tiny),
            (1.5, 1.0 + $native::EPSILON, -tiny),
            (tiny, 0.5, 0.0),
            (-tiny, 0.5, 0.0),
            (tiny, 1.5, 0.0),
            (tiny, 0.5, largest_subnormal),
            (tiny, 0.5 - half_ulp, largest_subnormal),
            (normal, 0.5, 0.0),
            (1.0, max, overflow_half_ulp.next_down()),
            (1.0, max, overflow_half_ulp),
            (max, 2.0, -max),
            (max, 2.0, $native::NEG_INFINITY),
            (-max, 2.0, $native::INFINITY),
        ] {
            check(a, b, c);
        }
        let mut state = 0x9e37_79b9_7f4a_7c15;
        let mut random = || {
            let bytes = fma_random_bits(&mut state);
            $native::from_le_bytes(bytes[..size_of::<$native>()].try_into().unwrap())
        };
        for _ in 0..10_000 {
            check(random(), random(), random());
        }
    }};
}

#[test]
fn freestanding_wasm_fma_matches_native_single_rounding() {
    if !freestanding_tools_available() {
        return;
    }
    let workspace = Workspace::new("zeo-wasm-fma");
    let source = workspace.source(
        r"
        use intrinsic;

        export C fn fused32(x: f32, y: f32, z: f32) -> f32 {
            return intrinsic.num.fma(x, y, z);
        }

        export C fn fused64(x: f64, y: f64, z: f64) -> f64 {
            return intrinsic.num.fma(x, y, z);
        }
        ",
    );
    for platform in ["wasm32-freestanding", "wasm64-freestanding"] {
        for (profile, float_mode) in [("debug", "strict"), ("shipping", "fast")] {
            for runtime_checks in ["on", "off"] {
                let (mut store, instance) = instantiate_freestanding(
                    &source,
                    platform,
                    profile,
                    float_mode,
                    runtime_checks,
                );
                let build = (platform, profile, float_mode, runtime_checks);
                check_fma!(f32, F32, 1 << 22, store, instance, "fused32", build);
                check_fma!(f64, F64, 1 << 51, store, instance, "fused64", build);
            }
        }
    }
}

#[test]
fn freestanding_wasm64_executes_cpu_engine_primitives() {
    if !freestanding_tools_available() {
        return;
    }
    let workspace = Workspace::new("zeo-wasm64-cpu");
    let source = workspace.source(
        r"
        use intrinsic;

        repr(C) struct Cpu {
            word: u64,
            registers: [u64; 2],
        }

        fn step(cpu: RawPtr<Cpu>, index: usize, value: u64, count: u32) -> u64 {
            dispatch match count {
                0 => {
                    unsafe { return (*cpu).registers[index]; }
                }
                1 => {
                    unsafe {
                        (*cpu).word = intrinsic.num.wrapping_add((*cpu).word, value);
                        const previous = (*cpu).registers[index];
                        const doubled = intrinsic.num.wrapping_mul(previous, 2);
                        (*cpu).registers[index] = intrinsic.num.wrapping_sub(doubled, (*cpu).word);
                    }
                    tail return step(cpu, index, value, 0);
                }
                _ => { return 0; }
            }
        }

        export C fn execute(cpu: RawPtr<Cpu>, index: usize, value: u64) -> u64 {
            tail return step(cpu, index, value, 1);
        }

        export C fn bitops(one: u64, zero: u64, amount: u32) -> bool {
            const high = intrinsic.num.rotate_right(one, amount);
            return intrinsic.num.leading_zeros(zero) == 64
                && intrinsic.num.leading_zeros(one) == 63
                && intrinsic.num.trailing_zeros(high) == 63
                && intrinsic.num.count_ones(high | one) == 2
                && intrinsic.num.byte_swap(one) == 72057594037927936
                && intrinsic.num.rotate_left(high, amount) == one
                && intrinsic.num.wrapping_shl(one, 63) == high
                && intrinsic.num.wrapping_shr(high, 63) == one;
        }

        export C fn unsigned_product(index: u64, amount: u32) -> u64 {
            const limb = intrinsic.num.assert_exact(u128, index);
            const magnitude = (limb << 64) | limb;
            const product = intrinsic.num.wrapping_mul(magnitude, magnitude);
            return intrinsic.num.truncate(u64, product >> amount);
        }

        export C fn signed_product(index: i64, amount: u32) -> i64 {
            const limb = intrinsic.num.assert_exact(i128, index);
            const magnitude = (limb << 64) | limb;
            const product = intrinsic.num.wrapping_mul(magnitude, -3);
            return intrinsic.num.truncate(i64, product >> amount);
        }
        ",
    );
    for runtime_checks in ["on", "off"] {
        let (mut store, instance) = instantiate_freestanding(
            &source,
            "wasm64-freestanding",
            "debug",
            "strict",
            runtime_checks,
        );
        let memory = instance.get_memory(&store, "memory").unwrap();
        let address = memory.data_size(&store);
        memory.grow(&mut store, 1).unwrap();
        let input = [u64::MAX, 7, 21].map(u64::to_le_bytes).concat();
        memory.write(&mut store, address, &input).unwrap();
        let execute = instance
            .get_typed_func::<(u64, u64, u64), u64>(&store, "execute")
            .unwrap();
        assert_eq!(
            execute.call(&mut store, (address as u64, 1, 1)).unwrap(),
            42,
            "checks {runtime_checks}"
        );
        let mut output = [0; 24];
        memory.read(&store, address, &mut output).unwrap();
        assert_eq!(
            output.as_slice(),
            [0_u64, 7, 42].map(u64::to_le_bytes).concat(),
            "checks {runtime_checks}"
        );

        let bitops = instance
            .get_typed_func::<(u64, u64, u32), i32>(&store, "bitops")
            .unwrap();
        assert_eq!(bitops.call(&mut store, (1, 0, 1)).unwrap(), 1);
        let unsigned_product = instance
            .get_typed_func::<(u64, u32), u64>(&store, "unsigned_product")
            .unwrap();
        assert_eq!(unsigned_product.call(&mut store, (3, 64)).unwrap(), 18);
        let signed_product = instance
            .get_typed_func::<(i64, u32), i64>(&store, "signed_product")
            .unwrap();
        assert_eq!(signed_product.call(&mut store, (3, 64)).unwrap(), -10);
    }
}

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

use super::{Workspace, common};
use std::fmt::Write as _;
use wasmi::{Engine, F32, F64, Instance, Linker, Module, Store};
use wasmparser::{BinaryReader, Operator, Parser, Payload, TypeRef, Validator};

const MEMORY_AND_CALLBACKS: &str = r#"
use intrinsic;
struct Seeds { enabled: bool, factor: f32, words: [u16; 2], }
static SEEDS: Seeds = Seeds { enabled: true, factor: 2.0, words: [3, 5] };
static CHOICE: Option<u64> = Option.Some(7);
static mut ZERO: [u32; 40960] = [0; 40960];

fn flip(value: bool) -> bool { return !value; }

export C fn select() -> Callback<bool, bool> { return flip; }

export C fn apply(callback: Callback<bool, bool>, value: bool) -> bool {
    return callback(value);
}

export C fn evaluate(n: usize) -> u64 {
    const bytes = b"abc";
    const suffix = intrinsic.mem.subslice(bytes, n, 3 - n);
    const text = match intrinsic.text.validate(suffix) {
        Result.Ok(value) => value,
        Result.Err(_) => { return 0; }
    };
    unsafe {
        const previous = ZERO[40959];
        ZERO[40959] = previous + 1;
        if select()(SEEDS.enabled) || SEEDS.factor != 2.0 { return 0; }
        const choice = match CHOICE { Option.Some(value) => value, Option.None => 0, };
        return choice + intrinsic.num.assert_exact(u64, previous)
            + intrinsic.num.assert_exact(u64, SEEDS.words[1])
            + intrinsic.num.assert_exact(u64, intrinsic.text.len(text));
    }
}

export C fn fuse(a: f64, b: f64, c: f64) -> f64 {
    return intrinsic.num.fma(a, b, c);
}

export C fn sentinel() -> usize {
    unsafe { return intrinsic.mem.raw_addr(intrinsic.mem.raw_from_addr(1311768467463790320)); }
}
"#;

pub(super) fn compile(
    ws: &Workspace,
    backend: &str,
    checks: bool,
    options: &[&str],
) -> std::process::Output {
    compile_platform(ws, "wasm64-freestanding", backend, checks, options)
}

pub(super) fn compile_platform(
    ws: &Workspace,
    platform: &str,
    backend: &str,
    checks: bool,
    options: &[&str],
) -> std::process::Output {
    let mut command = common::zeo_bin();
    command.current_dir(&ws.0).args([
        "build",
        "input.zeo",
        "--platform",
        platform,
        "--kind",
        "shared-library",
        "--backend",
        backend,
        "--runtime-checks",
        if checks { "on" } else { "off" },
    ]);
    if backend == "direct-wasm" {
        command
            .env("ZEO_WASM_TOOLCHAIN_DIR", ws.join("absent-sdk"))
            .env("PATH", ws.join("empty-tool-path"));
    }
    command.args(options).output().unwrap()
}

pub(super) fn success(output: std::process::Output) {
    let std::process::Output { status, stderr, .. } = output;
    assert!(status.success(), "{}", String::from_utf8_lossy(&stderr));
}

pub(super) fn instantiate(bytes: &[u8]) -> (Store<()>, Instance) {
    let engine = Engine::default();
    let module = Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    (store, instance)
}

fn check_memory_and_callbacks(bytes: &[u8], canonical_bool: bool) {
    let (mut store, instance) = instantiate(bytes);
    let callback = instance
        .get_typed_func::<(), i64>(&store, "select")
        .unwrap();
    let slot = callback.call(&mut store, ()).unwrap();
    assert!(slot > 0);
    let apply = instance
        .get_typed_func::<(i64, i32), i32>(&store, "apply")
        .unwrap();
    assert_eq!(apply.call(&mut store, (slot, 0)).unwrap(), 1);
    assert_eq!(apply.call(&mut store, (slot, 1)).unwrap(), 0);
    if canonical_bool {
        assert_eq!(apply.call(&mut store, (slot, 6)).unwrap(), 0);
    }
    let evaluate = instance
        .get_typed_func::<i64, u64>(&store, "evaluate")
        .unwrap();
    assert_eq!(evaluate.call(&mut store, 1).unwrap(), 14);
    assert_eq!(evaluate.call(&mut store, 3).unwrap(), 13);
    let sentinel = instance
        .get_typed_func::<(), u64>(&store, "sentinel")
        .unwrap();
    assert_eq!(
        sentinel.call(&mut store, ()).unwrap(),
        0x1234_5678_9abc_def0
    );
    let fuse = instance
        .get_typed_func::<(F64, F64, F64), F64>(&store, "fuse")
        .unwrap();
    let a = 1.0 + 2.0_f64.powi(-52);
    let b = 1.0 - 2.0_f64.powi(-52);
    assert_eq!(
        f64::from(
            fuse.call(&mut store, (a.into(), b.into(), (-1.0).into()))
                .unwrap()
        )
        .to_bits(),
        a.mul_add(b, -1.0).to_bits()
    );
    assert!(apply.call(&mut store, (0, 0)).is_err());
}

#[test]
fn memory64_statics_slices_and_callbacks_execute() {
    let workspace = Workspace::new("zeo-direct-wasm64-memory");
    workspace.write_file("input.zeo", MEMORY_AND_CALLBACKS);
    let sdk = common::wasi::installed_tools();
    for checks in [true, false] {
        for backend in ["direct-wasm", "c"] {
            if backend == "c" && sdk.is_none() {
                continue;
            }
            success(compile(&workspace, backend, checks, &["-o", "module.wasm"]));
            let bytes = std::fs::read(workspace.join("module.wasm")).unwrap();
            if backend == "direct-wasm" {
                // The large zero-initialized array occupies memory, with no data payload.
                assert!(bytes.len() < 16_384);
            }
            check_memory_and_callbacks(&bytes, backend == "direct-wasm");
        }
    }
}

#[test]
fn object_has_memory64_sections_and_relocations_without_sdk() {
    let workspace = Workspace::new("zeo-direct-wasm64-object");
    workspace.write_file("input.zeo", MEMORY_AND_CALLBACKS);
    success(compile(&workspace, "direct-wasm", true, &["--emit-object"]));
    let object = workspace.join("build/input.o");
    let bytes = std::fs::read(&object).unwrap();
    Validator::new().validate_all(&bytes).unwrap();
    let mut tags = Vec::new();
    for payload in Parser::new(0).parse_all(&bytes) {
        match payload.unwrap() {
            Payload::ImportSection(section) => {
                let imports = section
                    .into_imports()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                assert!(imports.iter().any(|i| i.name == "__linear_memory"
                    && matches!(i.ty, TypeRef::Memory(m) if m.memory64 && !m.shared)));
                assert!(imports.iter().any(|i| i.name == "__indirect_function_table"
                    && matches!(i.ty, TypeRef::Table(t) if !t.table64 && t.initial == 1)));
            }
            Payload::ElementSection(_) => tags.push("element"),
            Payload::DataCountSection { .. } => tags.push("data count"),
            Payload::CodeSectionStart { .. } => tags.push("code"),
            Payload::DataSection(section) => {
                tags.push("data");
                assert!(
                    section
                        .into_iter()
                        .any(|segment| segment.unwrap().data.len() == 40960 * 4)
                );
            }
            Payload::CustomSection(section) => match section.name() {
                "linking" => {
                    tags.push("linking");
                    assert!(
                        section
                            .data()
                            .windows(12)
                            .any(|window| window == b".bss.zeo_bss")
                    );
                }
                "reloc.CODE" => {
                    tags.push("reloc.CODE");
                    let wasmparser::KnownCustom::Reloc(relocations) = section.as_known() else {
                        panic!("invalid relocation section");
                    };
                    assert_eq!(relocations.section_index(), 5);
                    let kinds = relocations
                        .entries()
                        .into_iter()
                        .map(|entry| entry.unwrap().ty as u8)
                        .collect::<Vec<_>>();
                    for expected in [0, 6, 7, 15, 18] {
                        assert!(kinds.contains(&expected), "missing relocation {expected}");
                    }
                }
                "target_features" => {
                    tags.push("target_features");
                    assert!(
                        section
                            .data()
                            .windows(8)
                            .any(|window| window == b"memory64")
                    );
                }
                _ => {}
            },
            _ => {}
        }
    }
    assert_eq!(
        tags,
        [
            "element",
            "data count",
            "code",
            "data",
            "linking",
            "reloc.CODE",
            "target_features"
        ]
    );
}

#[test]
fn mixed_memory64_callbacks_use_the_sdk_table_abi() {
    if common::wasi::installed_tools().is_none() {
        return;
    }
    let workspace = Workspace::new("zeo-direct-wasm64-mixed");
    workspace.write_file("package.toml", "manifest-version = 1\nwasi-sources = ['src/shim.c']\n[package]\nname = 'mixed'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'shared-library'\nplatform = 'wasm64-freestanding'\nroot-module = 'app'\n");
    workspace.write_file("src/app/main.zeo", &format!("{MEMORY_AND_CALLBACKS}\nextern C fn c_apply(cb: Callback<bool, bool>, flag: bool) -> bool;\nexport C fn via_c(flag: bool) -> bool {{ unsafe {{ return c_apply(select(), flag); }} }}\n"));
    workspace.write_file(
        "src/shim.c",
        "_Bool c_apply(_Bool (*cb)(_Bool), _Bool flag) { return cb(flag); }",
    );
    success(
        common::zeo_bin()
            .current_dir(&workspace.0)
            .args(["build", "--backend", "direct-wasm"])
            .output()
            .unwrap(),
    );
    let bytes = std::fs::read(workspace.join("build/app.wasm")).unwrap();
    check_memory_and_callbacks(&bytes, true);
    let (mut store, instance) = instantiate(&bytes);
    let via_c = instance
        .get_typed_func::<i32, i32>(&store, "via_c")
        .unwrap();
    assert_eq!(via_c.call(&mut store, 0).unwrap(), 1);
    assert_eq!(via_c.call(&mut store, 1).unwrap(), 0);
}

#[test]
fn emit_object_rejects_unsupported_build_inputs() {
    let workspace = Workspace::new("zeo-direct-object-options");
    workspace.write_file("input.zeo", "export C fn run() -> i32 { return 42; }");
    let cases: &[(&[&str], &str)] = &[
        (
            &["build", "input.zeo", "-o", "out.o", "--emit-object"],
            "requires zeo build --backend direct-wasm",
        ),
        (
            &["emit-c", "input.zeo", "-o", "out.o", "--emit-object"],
            "requires zeo build --backend direct-wasm",
        ),
    ];
    for (args, expected) in cases {
        let output = common::zeo_bin()
            .current_dir(&workspace.0)
            .args(*args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
        assert!(!workspace.join("out.o").exists());
    }
    workspace.write_file("package.toml", "manifest-version = 1\nwasi-sources = ['src/shim.c']\n[package]\nname = 'mixed'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'shared-library'\nplatform = 'wasm64-freestanding'\nroot-module = 'app'\n");
    workspace.write_file(
        "src/app/main.zeo",
        "export C fn run() -> i32 { return 42; }",
    );
    workspace.write_file("src/shim.c", "int shim(void) { return 42; }");
    let output = common::zeo_bin()
        .current_dir(&workspace.0)
        .args(["build", "--backend", "direct-wasm", "--emit-object"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("wasi-sources"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!workspace.join("build/app.o").exists());
}

#[test]
fn exact_fma_and_checked_conversions_in_both_profiles() {
    let workspace = Workspace::new("zeo-direct-wasm-floats");
    workspace.write_file("input.zeo", r"
use intrinsic;
export C fn fma32(a: f32, b: f32, c: f32) -> f32 { return intrinsic.num.fma(a, b, c); }
export C fn fma64(a: f64, b: f64, c: f64) -> f64 { return intrinsic.num.fma(a, b, c); }
export C fn to_u64(value: f64) -> u64 {
    return intrinsic.num.value_or(intrinsic.num.round(u64, value, intrinsic.num.toward_zero), 42);
}
export C fn to_f64(value: u64) -> f64 {
    return intrinsic.num.value_or(intrinsic.num.round(f64, value, intrinsic.num.toward_negative), 0.0);
}
export C fn to_f32(value: f64) -> f32 {
    return intrinsic.num.value_or(intrinsic.num.round(f32, value, intrinsic.num.toward_positive), 0.0);
}
export C fn exact(value: f64) -> bool {
    return intrinsic.num.is_ok(intrinsic.num.exact(i32, value));
}
export C fn classify(value: f64) -> i32 {
    if intrinsic.num.is_nan(value) { return 1; }
    if intrinsic.num.is_inf(value) { return 2; }
    if intrinsic.num.signbit(value) { return 3; }
    return 4;
}
export C fn bitops(value: u16, count: u32) -> u16 {
    return intrinsic.num.byte_swap(intrinsic.num.rotate_right(value, count));
}
export C fn divide(value: i64, rhs: i64) -> i64 { return intrinsic.num.wrapping_div(value, rhs); }
");
    for checks in [true, false] {
        success(compile(
            &workspace,
            "direct-wasm",
            checks,
            &["-o", "module.wasm"],
        ));
        let (mut store, instance) =
            instantiate(&std::fs::read(workspace.join("module.wasm")).unwrap());
        let fma32 = instance
            .get_typed_func::<(F32, F32, F32), F32>(&store, "fma32")
            .unwrap();
        let fma64 = instance
            .get_typed_func::<(F64, F64, F64), F64>(&store, "fma64")
            .unwrap();
        let mut state = 0x1afe_52bc_8186_52a3_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for i in 0..400 {
            let (a, b, c) = if i == 0 {
                (1.0 + 2.0_f64.powi(-52), 1.0 - 2.0_f64.powi(-52), -1.0)
            } else {
                (
                    f64::from_bits(next()),
                    f64::from_bits(next()),
                    f64::from_bits(next()),
                )
            };
            let actual = f64::from(
                fma64
                    .call(&mut store, (a.into(), b.into(), c.into()))
                    .unwrap(),
            );
            let expected = a.mul_add(b, c);
            if expected.is_nan() {
                assert!(actual.is_nan());
            } else {
                assert_eq!(actual.to_bits(), expected.to_bits());
            }

            let (a, b, c) = if i == 0 {
                (1.0 + 2.0_f32.powi(-23), 1.0 - 2.0_f32.powi(-23), -1.0)
            } else {
                (
                    f32::from_bits(u32::try_from(next() >> 32).unwrap()),
                    f32::from_bits(u32::try_from(next() >> 32).unwrap()),
                    f32::from_bits(u32::try_from(next() >> 32).unwrap()),
                )
            };
            let actual = f32::from(
                fma32
                    .call(&mut store, (a.into(), b.into(), c.into()))
                    .unwrap(),
            );
            let expected = a.mul_add(b, c);
            if expected.is_nan() {
                assert!(actual.is_nan());
            } else {
                assert_eq!(actual.to_bits(), expected.to_bits());
            }
        }
        let to_u64 = instance
            .get_typed_func::<F64, u64>(&store, "to_u64")
            .unwrap();
        for (value, expected) in [
            (f64::NAN, 42),
            (f64::INFINITY, 42),
            (-0.5, 0),
            (2.0_f64.powi(64), 42),
            (19.8, 19),
        ] {
            assert_eq!(to_u64.call(&mut store, value.into()).unwrap(), expected);
        }
        let to_f64 = instance
            .get_typed_func::<u64, F64>(&store, "to_f64")
            .unwrap();
        assert_eq!(
            to_f64.call(&mut store, u64::MAX).unwrap().to_bits(),
            (2.0_f64.powi(64)).to_bits() - 1
        );
        let to_f32 = instance
            .get_typed_func::<F64, F32>(&store, "to_f32")
            .unwrap();
        assert_eq!(
            to_f32
                .call(&mut store, (1.0 + 2.0_f64.powi(-24)).into())
                .unwrap()
                .to_bits(),
            1.0_f32.to_bits() + 1
        );
        assert_eq!(
            to_f32
                .call(&mut store, (-2.0_f64.powi(-150)).into())
                .unwrap()
                .to_bits(),
            (-0.0_f32).to_bits()
        );
        let exact = instance
            .get_typed_func::<F64, i32>(&store, "exact")
            .unwrap();
        assert_eq!(exact.call(&mut store, 42.0.into()).unwrap(), 1);
        assert_eq!(exact.call(&mut store, 42.5.into()).unwrap(), 0);
        let classify = instance
            .get_typed_func::<F64, i32>(&store, "classify")
            .unwrap();
        for (value, expected) in [(f64::NAN, 1), (f64::NEG_INFINITY, 2), (-0.0, 3), (0.0, 4)] {
            assert_eq!(classify.call(&mut store, value.into()).unwrap(), expected);
        }
        let bitops = instance
            .get_typed_func::<(i32, i32), i32>(&store, "bitops")
            .unwrap();
        assert_eq!(
            bitops.call(&mut store, (0x1234, 20)).unwrap(),
            i32::from(0x1234_u16.rotate_right(20).swap_bytes())
        );
        let divide = instance
            .get_typed_func::<(i64, i64), i64>(&store, "divide")
            .unwrap();
        assert_eq!(divide.call(&mut store, (i64::MIN, -1)).unwrap(), i64::MIN);
        assert!(divide.call(&mut store, (i64::MIN, 0)).is_err());
    }
}

#[test]
fn large_layout_and_raw_pointer_offsets_use_target_width() {
    let workspace = Workspace::new("zeo-direct-large-layout");
    workspace.write_file(
        "input.zeo",
        r"
use intrinsic;
struct Big { words: [u64; 536870912], tail: u64 }
export C fn size() -> usize { return intrinsic.mem.size_of(Big); }
export C fn alignment() -> usize { return intrinsic.mem.align_of(Big); }
export C fn field_address(raw: RawPtr<Big>) -> usize {
    unsafe { return intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&raw[1].tail)); }
}
",
    );
    let output = ["-o", "layout.wasm"];
    success(compile(&workspace, "direct-wasm", true, &output));
    let bytes = std::fs::read(workspace.join("layout.wasm")).unwrap();
    let (mut store, instance) = instantiate(&bytes);
    let size = instance.get_typed_func::<(), u64>(&store, "size").unwrap();
    let alignment = instance
        .get_typed_func::<(), u64>(&store, "alignment")
        .unwrap();
    let field_address = instance
        .get_typed_func::<u64, u64>(&store, "field_address")
        .unwrap();
    assert_eq!(size.call(&mut store, ()).unwrap(), (1 << 32) + 8);
    assert_eq!(alignment.call(&mut store, ()).unwrap(), 8);
    assert_eq!(field_address.call(&mut store, 16).unwrap(), (2 << 32) + 24);
    let rejected = compile_platform(
        &workspace,
        "wasm32-freestanding",
        "direct-wasm",
        true,
        &output,
    );
    assert!(!rejected.status.success());
    let diagnostic = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        diagnostic.contains("layout exceeds wasm32 address space"),
        "{diagnostic}"
    );
    assert_eq!(std::fs::read(workspace.join("layout.wasm")).unwrap(), bytes);

    workspace.write_file(
        "input.zeo",
        r"
use intrinsic;
struct LargeByteArray { bytes: [u8; 4294967296] }
export C fn size() -> usize { return intrinsic.mem.size_of(LargeByteArray); }
",
    );
    success(compile(&workspace, "direct-wasm", true, &output));
    let (mut store, instance) = instantiate(&std::fs::read(workspace.join("layout.wasm")).unwrap());
    let size = instance.get_typed_func::<(), u64>(&store, "size").unwrap();
    assert_eq!(size.call(&mut store, ()).unwrap(), 1 << 32);
}

#[test]
fn objects_use_naturally_aligned_atomics_and_shared_memory_features() {
    let workspace = Workspace::new("zeo-direct-object-atomics");
    let mut source = String::from(
        "use intrinsic;\nstatic A_BOOL: AtomicBool = intrinsic.atomic.bool(true);\nstatic SPIN: SpinLock<u32> = intrinsic.sync.spinlock(40);\n",
    );
    let atomic_types = [
        ("i32", "AtomicI32"),
        ("u32", "AtomicU32"),
        ("usize", "AtomicUsize"),
        ("i64", "AtomicI64"),
        ("u64", "AtomicU64"),
    ];
    for (name, ty) in atomic_types {
        writeln!(
            source,
            "static a_{name}: {ty} = intrinsic.atomic.{name}(0);"
        )
        .unwrap();
    }
    source.push_str(
        "export C fn exercise() -> i32 {
    if !intrinsic.atomic.load(&A_BOOL) { return 12; }
    intrinsic.atomic.store(&A_BOOL, false);
    match intrinsic.atomic.compare_exchange(&A_BOOL, false, true, Ordering.SeqCst, Ordering.Acquire) {
        Result.Ok(prev) => { if prev { return 13; } }
        Result.Err(_) => return 14,
    }
    var sg = intrinsic.sync.lock(&SPIN);
    const sp = intrinsic.sync.guard_get_mut(&mut sg);
    *sp = *sp + 2;
    intrinsic.sync.unlock(move sg);
    match intrinsic.sync.try_lock(&SPIN) {
        Option.Some(sg2) => {
            const val = *intrinsic.sync.guard_get(&sg2);
            intrinsic.sync.unlock(move sg2);
            if val != 42 { return 15; }
        }
        Option.None => return 16,
    }\n",
    );
    for (name, _) in atomic_types {
        writeln!(source, "
    const v_{name} = intrinsic.atomic.load(&a_{name});
    intrinsic.atomic.store(&a_{name}, v_{name});
    const old_{name} = intrinsic.atomic.wrapping_fetch_add(&a_{name}, 1);
    match intrinsic.atomic.compare_exchange(&a_{name}, old_{name} + 1, 2, Ordering.SeqCst, Ordering.Acquire) {{
        Result.Ok(_) => {{}}
        Result.Err(_) => return 1,
    }}").unwrap();
    }
    source.push_str(
        "
    const cell = intrinsic.cell.i32(40);
    intrinsic.cell.set(&cell, intrinsic.cell.get(&cell) + 2);
    return intrinsic.cell.get(&cell);
}",
    );
    workspace.write_file("input.zeo", &source);

    for (platform, wide) in [
        ("wasm32-freestanding", false),
        ("wasm64-freestanding", true),
    ] {
        success(compile_platform(
            &workspace,
            platform,
            "direct-wasm",
            true,
            &["--emit-object", "-o", "atomic.o"],
        ));
        let bytes = std::fs::read(workspace.join("atomic.o")).unwrap();
        Validator::new().validate_all(&bytes).unwrap();
        let mut features = Vec::new();
        for payload in Parser::new(0).parse_all(&bytes) {
            if let Payload::CustomSection(section) = payload.unwrap()
                && section.name() == "target_features"
            {
                let mut reader = BinaryReader::new(section.data(), section.data_offset());
                for _ in 0..reader.read_var_u32().unwrap() {
                    assert_eq!(reader.read_u8().unwrap(), b'+');
                    features.push(reader.read_string().unwrap());
                }
                assert!(reader.eof());
            }
        }
        let mut expected_features = vec!["atomics", "bulk-memory", "mutable-globals", "sign-ext"];
        if wide {
            expected_features.push("memory64");
        }
        assert_eq!(features, expected_features);

        let mut expected = vec![
            ("load8", false, 0),
            ("store8", false, 0),
            ("compare_exchange8", false, 0),
            ("compare_exchange", false, 2),
            ("load", false, 2),
            ("store", false, 2),
            ("compare_exchange", false, 2),
            ("store", false, 2),
        ];
        for wide in [false, false, wide, true, true] {
            let alignment = if wide { 3 } else { 2 };
            for op in ["load", "store", "add", "compare_exchange"] {
                expected.push((op, wide, alignment));
            }
        }
        assert_eq!(atomic_instructions(&bytes), expected);

        success(compile_platform(
            &workspace,
            platform,
            "direct-wasm",
            true,
            &["-o", "atomic.wasm"],
        ));
        let standalone = std::fs::read(workspace.join("atomic.wasm")).unwrap();
        assert!(atomic_instructions(&standalone).is_empty());
        let (mut store, instance) = instantiate(&standalone);
        let exercise = instance
            .get_typed_func::<(), i32>(&store, "exercise")
            .unwrap();
        assert_eq!(exercise.call(&mut store, ()).unwrap(), 42);
    }
}

fn atomic_instructions(bytes: &[u8]) -> Vec<(&'static str, bool, u8)> {
    let mut atomic = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for instruction in body.get_operators_reader().unwrap() {
                let (op, wide, arg) = match instruction.unwrap() {
                    Operator::I32AtomicLoad8U { memarg } => ("load8", false, memarg),
                    Operator::I32AtomicStore8 { memarg } => ("store8", false, memarg),
                    Operator::I32AtomicRmw8CmpxchgU { memarg } => {
                        ("compare_exchange8", false, memarg)
                    }
                    Operator::I32AtomicLoad { memarg } => ("load", false, memarg),
                    Operator::I64AtomicLoad { memarg } => ("load", true, memarg),
                    Operator::I32AtomicStore { memarg } => ("store", false, memarg),
                    Operator::I64AtomicStore { memarg } => ("store", true, memarg),
                    Operator::I32AtomicRmwAdd { memarg } => ("add", false, memarg),
                    Operator::I64AtomicRmwAdd { memarg } => ("add", true, memarg),
                    Operator::I32AtomicRmwCmpxchg { memarg } => ("compare_exchange", false, memarg),
                    Operator::I64AtomicRmwCmpxchg { memarg } => ("compare_exchange", true, memarg),
                    _ => continue,
                };
                atomic.push((op, wide, arg.align));
            }
        }
    }
    atomic
}

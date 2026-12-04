use super::{Workspace, common, wasm64};
use wasmparser::{Operator, Parser, Payload, Validator};

const PLATFORMS: [&str; 2] = ["wasm32-freestanding", "wasm64-freestanding"];

fn module(ws: &Workspace, platform: &str, profile: &str, checks: bool) -> Vec<u8> {
    wasm64::success(wasm64::compile_platform(
        ws,
        platform,
        "direct-wasm",
        checks,
        &["--profile", profile, "-o", "output.wasm"],
    ));
    let bytes = std::fs::read(ws.join("output.wasm")).unwrap();
    Validator::new().validate_all(&bytes).unwrap();
    bytes
}

fn operators(bytes: &[u8]) -> Vec<Operator<'_>> {
    Parser::new(0)
        .parse_all(bytes)
        .flat_map(|p| match p.unwrap() {
            Payload::CodeSectionEntry(body) => body
                .get_operators_reader()
                .unwrap()
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .unwrap(),
            _ => vec![],
        })
        .collect()
}

fn exported_operators<'a>(bytes: &'a [u8], name: &str) -> Vec<Operator<'a>> {
    let mut export = None;
    let mut imports = 0;
    let mut code = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::ImportSection(section) => {
                imports = section
                    .into_imports()
                    .filter(|import| {
                        matches!(import.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_))
                    })
                    .count();
            }
            Payload::ExportSection(section) => {
                export = section
                    .into_iter()
                    .map(Result::unwrap)
                    .find(|export| export.name == name);
            }
            Payload::CodeSectionEntry(body) => code.push(body),
            _ => {}
        }
    }
    code[export.unwrap().index as usize - imports]
        .get_operators_reader()
        .unwrap()
        .into_iter()
        .map(Result::unwrap)
        .collect()
}

fn configured_linker() -> Option<std::path::PathBuf> {
    let receipt = common::wasi::selection_receipt()?;
    let clang = std::path::Path::new(receipt["sdk"]["path"].as_str()?);
    let linker = clang.with_file_name(format!("wasm-ld{}", std::env::consts::EXE_SUFFIX));
    linker.is_file().then_some(linker)
}

#[test]
fn direct_wasm_eliminates_proven_ranges_and_aligns_typed_indices() {
    let ws = Workspace::new("direct-wasm-typed-ranges");
    ws.write_file(
        "input.zeo",
        r#"
use intrinsic;
repr(C) struct Row { pad: u8, val: u64 }
repr(C, packed) struct Packed { pad: u8, val: u64 }
static mut ROWS: [Row; 4] = [Row { pad: 0, val: 11 }; 4];
static PACKED: [Packed; 4] = [Packed { pad: 0, val: 17 }; 4];
static mut EFFECTS: u64 = 0;

export C fn read(i: u64) -> u64 { unsafe { return ROWS[i & 3].val; } }
export C fn wide_mask(i: u64) -> u64 { unsafe { return ROWS[i & 7].val; } }
export C fn write(i: u64, value: u64) -> void { unsafe { ROWS[i & 3].val = value; } }
export C fn packed(i: u64) -> u64 { return PACKED[i & 3].val; }
export C fn raw(i: u64) -> u64 {
    unsafe {
        const p = intrinsic.mem.raw_ptr_from_raw(Row, intrinsic.mem.raw_ref(&ROWS[0]));
        return p[intrinsic.num.assert_exact(usize, i)].val;
    }
}
export C fn byte_at(i: usize) -> u8 {
    const bytes = b"xy";
    return bytes[i];
}
export C fn sum(a: u64, b: u64) -> u64 { return (a & 255) + (b & 255); }
export C fn product(x: u64) -> u64 { return (x & 255) * 3; }
export C fn overflow(a: u64) -> u64 { return a + 1; }
export C fn loop_overflow(start: u64) -> u64 {
    var cursor = start;
    for i in 0..2 { cursor += 1; }
    return cursor;
}
export C fn division(divisor: u64) -> bool { return ((20 / divisor) & 7) >= 8; }
fn record() -> u64 {
    unsafe { EFFECTS = intrinsic.num.wrapping_add(EFFECTS, 1); }
    return 1;
}
export C fn effect_comparison() -> bool { return (record() & 7) >= 8; }
export C fn effects() -> u64 { unsafe { return EFFECTS; } }
"#,
    );
    let linker = configured_linker();
    for platform in PLATFORMS {
        for checks in [true, false] {
            verify_range_module(
                &module(&ws, platform, "iteration", checks),
                platform,
                checks,
            );
            wasm64::success(wasm64::compile_platform(
                &ws,
                platform,
                "direct-wasm",
                checks,
                &["--profile", "iteration", "--emit-object", "-o", "ranges.o"],
            ));
            let object = ws.join("ranges.o");
            let bytes = std::fs::read(&object).unwrap();
            Validator::new().validate_all(&bytes).unwrap();
            assert!(Parser::new(0).parse_all(&bytes).any(
                |p| matches!(p.unwrap(), Payload::CustomSection(s) if s.name() == "reloc.CODE")
            ));
            if let Some(linker) = &linker {
                wasm64::success(
                    std::process::Command::new(linker)
                        .current_dir(&ws.0)
                        .args([
                            if platform == PLATFORMS[0] {
                                "-mwasm32"
                            } else {
                                "-mwasm64"
                            },
                            "--no-entry",
                            "--export-all",
                            "-o",
                            "ranges-linked.wasm",
                        ])
                        .arg(object)
                        .output()
                        .unwrap(),
                );
                let bytes = std::fs::read(ws.join("ranges-linked.wasm")).unwrap();
                verify_range_module(&bytes, platform, checks);
            }
        }
    }
}

fn verify_range_module(bytes: &[u8], platform: &str, checks: bool) {
    for name in ["read", "write", "sum", "product"] {
        assert!(
            exported_operators(bytes, name).iter().all(|op| !matches!(
                op,
                Operator::Unreachable | Operator::I64GeU | Operator::I64GtU | Operator::I64DivU
            )),
            "{name}"
        );
    }
    for (name, offset, align) in [("read", 8, 3), ("packed", 1, 0), ("raw", 0, 0)] {
        assert!(exported_operators(bytes, name).iter().any(|op|
            matches!(op, Operator::I64Load { memarg } if memarg.offset == offset && memarg.align == align)
        ), "{name}");
    }
    assert!(exported_operators(bytes, "write").iter().any(
        |op| matches!(op, Operator::I64Store { memarg } if memarg.offset == 8 && memarg.align == 3)
    ));
    for name in ["division", "effect_comparison"] {
        assert!(
            exported_operators(bytes, name)
                .iter()
                .all(|op| !matches!(op, Operator::I64GeU))
        );
    }
    let (mut store, instance) = wasm64::instantiate(bytes);
    let read = instance.get_typed_func::<u64, u64>(&store, "read").unwrap();
    let write = instance
        .get_typed_func::<(u64, u64), ()>(&store, "write")
        .unwrap();
    assert_eq!(read.call(&mut store, 1).unwrap(), 11);
    write.call(&mut store, (5, 23)).unwrap();
    assert_eq!(read.call(&mut store, 1).unwrap(), 23);
    assert_eq!(read.call(&mut store, u64::MAX).unwrap(), 11);
    assert_eq!(
        instance
            .get_typed_func::<u64, u64>(&store, "raw")
            .unwrap()
            .call(&mut store, 1)
            .unwrap(),
        23
    );
    assert_eq!(
        instance
            .get_typed_func::<u64, u64>(&store, "packed")
            .unwrap()
            .call(&mut store, 2)
            .unwrap(),
        17
    );
    let byte = if platform == PLATFORMS[0] {
        instance
            .get_typed_func::<u32, u32>(&store, "byte_at")
            .unwrap()
            .call(&mut store, 1)
            .unwrap()
    } else {
        instance
            .get_typed_func::<u64, u32>(&store, "byte_at")
            .unwrap()
            .call(&mut store, 1)
            .unwrap()
    };
    assert_eq!(byte, u32::from(b'y'));
    let sum = instance
        .get_typed_func::<(u64, u64), u64>(&store, "sum")
        .unwrap();
    assert_eq!(sum.call(&mut store, (u64::MAX, u64::MAX)).unwrap(), 510);
    let product = instance
        .get_typed_func::<u64, u64>(&store, "product")
        .unwrap();
    assert_eq!(product.call(&mut store, u64::MAX).unwrap(), 765);
    let div = instance
        .get_typed_func::<u64, u32>(&store, "division")
        .unwrap();
    assert_eq!(div.call(&mut store, 2).unwrap(), 0);
    assert_eq!(
        div.call(&mut store, 0).unwrap_err().as_trap_code(),
        Some(wasmi::TrapCode::IntegerDivisionByZero)
    );
    let effect = instance
        .get_typed_func::<(), u32>(&store, "effect_comparison")
        .unwrap();
    let effects = instance
        .get_typed_func::<(), u64>(&store, "effects")
        .unwrap();
    assert_eq!(effect.call(&mut store, ()).unwrap(), 0);
    assert_eq!(effects.call(&mut store, ()).unwrap(), 1);
    for (name, wrapped) in [("overflow", 0), ("loop_overflow", 1)] {
        let add = instance.get_typed_func::<u64, u64>(&store, name).unwrap();
        let result = add.call(&mut store, u64::MAX);
        if checks {
            assert_eq!(
                result.unwrap_err().as_trap_code(),
                Some(wasmi::TrapCode::UnreachableCodeReached)
            );
        } else {
            assert_eq!(result.unwrap(), wrapped);
        }
    }
    if checks {
        let bad = instance
            .get_typed_func::<u64, u64>(&store, "wide_mask")
            .unwrap();
        assert_eq!(
            bad.call(&mut store, 4).unwrap_err().as_trap_code(),
            Some(wasmi::TrapCode::UnreachableCodeReached)
        );
    }
}

#[test]
fn direct_wasm_evaluates_constant_multiplier_expressions() {
    let ws = Workspace::new("direct-wasm-constant-product-expressions");
    ws.write_file(
        "input.zeo",
        r"
use intrinsic;
export C fn copied(x: u64) -> u64 {
    const a: u64 = 17;
    const b = a;
    return x * b;
}
export C fn expression(x: u64) -> u64 { return x * (10 + 7); }
export C fn compound(x: u64) -> u64 { var y = x; y *= (10 + 7); return y; }
export C fn checked(x: u64) -> u64 {
    return intrinsic.num.value_or(intrinsic.num.checked_mul(x, 10 + 7), 83);
}
inline fn inner(x: u64, n: u64) -> u64 { const copy = n; return x * copy; }
inline fn outer(x: u64, n: u64) -> u64 { return inner(x, n); }
export C fn nested(x: u64) -> u64 {
    const n: u64 = ((((8 * 5 - 2) / 2) % 18) << 4 | 3) ^ 2;
    return outer(x, n);
}
export C fn signed_product(x: i64) -> i64 {
    const n: i64 = ((~0 >> 1) & 1) + 2;
    return x * -n;
}
",
    );
    let limit = u64::MAX / 17;
    for platform in PLATFORMS {
        for checks in [true, false] {
            let bytes = module(&ws, platform, "debug", checks);
            assert!(
                operators(&bytes)
                    .iter()
                    .all(|op| !matches!(op, Operator::I64DivU | Operator::I64DivS))
            );
            let (mut store, instance) = wasm64::instantiate(&bytes);
            for name in ["copied", "expression", "compound", "nested", "checked"] {
                let mul = instance.get_typed_func::<u64, u64>(&store, name).unwrap();
                assert_eq!(mul.call(&mut store, limit).unwrap(), limit * 17, "{name}");
                let above = mul.call(&mut store, limit + 1);
                if name == "checked" {
                    assert_eq!(above.unwrap(), 83);
                } else if checks {
                    assert_eq!(
                        above.unwrap_err().as_trap_code(),
                        Some(wasmi::TrapCode::UnreachableCodeReached)
                    );
                } else {
                    assert_eq!(above.unwrap(), (limit + 1).wrapping_mul(17));
                }
            }
            let mul = instance
                .get_typed_func::<i64, i64>(&store, "signed_product")
                .unwrap();
            let hi = i64::MIN / -3;
            assert_eq!(mul.call(&mut store, hi).unwrap(), hi * -3);
            let above = mul.call(&mut store, hi + 1);
            if checks {
                assert_eq!(
                    above.unwrap_err().as_trap_code(),
                    Some(wasmi::TrapCode::UnreachableCodeReached)
                );
            } else {
                assert_eq!(above.unwrap(), (hi + 1).wrapping_mul(-3));
            }
        }
    }
}

#[test]
fn direct_wasm_preserves_trapping_multiplier_expressions() {
    let ws = Workspace::new("direct-wasm-trapping-product-expressions");
    ws.write_file(
        "input.zeo",
        r"
use intrinsic;
export C fn division(x: i64) -> i64 { return x * (1 / 0); }
export C fn overflow(x: i64) -> i64 { return x * (9223372036854775807 + 1); }
export C fn shift_count(x: i64) -> i64 { return x * (1 << 64); }
export C fn shift_value(x: i64) -> i64 { return x * (4611686018427387904 << 1); }
export C fn signed_division(x: i64) -> i64 {
    return x * (-9223372036854775808 / -1);
}
export C fn checked(x: i64) -> i64 {
    return intrinsic.num.value_or(intrinsic.num.checked_mul(x, 1 / 0), 83);
}
",
    );
    for platform in PLATFORMS {
        let bytes = module(&ws, platform, "debug", true);
        let (mut store, instance) = wasm64::instantiate(&bytes);
        for (name, trap) in [
            ("division", wasmi::TrapCode::IntegerDivisionByZero),
            ("checked", wasmi::TrapCode::IntegerDivisionByZero),
            ("overflow", wasmi::TrapCode::UnreachableCodeReached),
            ("shift_count", wasmi::TrapCode::UnreachableCodeReached),
            ("shift_value", wasmi::TrapCode::UnreachableCodeReached),
            ("signed_division", wasmi::TrapCode::IntegerOverflow),
        ] {
            let mul = instance.get_typed_func::<i64, i64>(&store, name).unwrap();
            assert_eq!(
                mul.call(&mut store, 0).unwrap_err().as_trap_code(),
                Some(trap),
                "{name}"
            );
        }
    }
}

#[test]
fn direct_wasm_checks_constant_products_without_division() {
    use std::fmt::Write as _;
    let ws = Workspace::new("direct-wasm-constant-products");
    let signed = [3i64, -3, -1, i64::MIN, 0, 1];
    let unsigned = [3u64, u64::MAX, 0, 1];
    let mut source = String::from("use intrinsic;\n");
    for (ty, constants) in [
        ("i64", signed.map(|c| c.to_string()).to_vec()),
        ("u64", unsigned.map(|c| c.to_string()).to_vec()),
    ] {
        for (index, c) in constants.iter().enumerate() {
            writeln!(
                source,
                "export C fn {ty}_mul_{index}(value: {ty}) -> {ty} {{ return value * {c}; }}"
            )
            .unwrap();
            writeln!(source, "export C fn {ty}_checked_{index}(value: {ty}) -> {ty} {{ return intrinsic.num.value_or(intrinsic.num.checked_mul(value, {c}), 83); }}").unwrap();
        }
    }
    source.push_str("export C fn compound(x: u64) -> u64 { var n = x; const factor: u64 = 3; n *= factor; return n; }\n");
    source.push_str("export C fn bounded(x: u64) -> u64 { return (x & 255) * 3; }\n");
    ws.write_file("input.zeo", &source);
    for platform in PLATFORMS {
        for checks in [true, false] {
            let bytes = module(&ws, platform, "debug", checks);
            assert!(
                operators(&bytes)
                    .iter()
                    .all(|op| !matches!(op, Operator::I64DivS | Operator::I64DivU))
            );
            assert!(
                exported_operators(&bytes, "bounded")
                    .iter()
                    .all(|op| !matches!(op, Operator::I64GtU | Operator::Unreachable))
            );
            let (mut store, instance) = wasm64::instantiate(&bytes);
            for (index, c) in signed.into_iter().enumerate() {
                let mul = instance
                    .get_typed_func::<i64, i64>(&store, &format!("i64_mul_{index}"))
                    .unwrap();
                let checked = instance
                    .get_typed_func::<i64, i64>(&store, &format!("i64_checked_{index}"))
                    .unwrap();
                let lo = i64::MIN.checked_div(c).unwrap_or(0);
                let hi = i64::MAX.checked_div(c).unwrap_or(0);
                for x in [
                    i64::MIN,
                    i64::MAX,
                    lo,
                    lo.saturating_sub(1),
                    lo.saturating_add(1),
                    hi,
                    hi.saturating_sub(1),
                    hi.saturating_add(1),
                    -1,
                    0,
                    1,
                    2,
                ] {
                    let product = x.checked_mul(c);
                    assert_eq!(
                        checked.call(&mut store, x).unwrap(),
                        product.unwrap_or(83),
                        "{x} * {c}"
                    );
                    let result = mul.call(&mut store, x);
                    if checks && product.is_none() {
                        assert_eq!(
                            result.unwrap_err().as_trap_code(),
                            Some(wasmi::TrapCode::UnreachableCodeReached)
                        );
                    } else {
                        assert_eq!(result.unwrap(), x.wrapping_mul(c), "{x} * {c}");
                    }
                }
            }
            for (index, c) in unsigned.into_iter().enumerate() {
                let mul = instance
                    .get_typed_func::<u64, u64>(&store, &format!("u64_mul_{index}"))
                    .unwrap();
                let checked = instance
                    .get_typed_func::<u64, u64>(&store, &format!("u64_checked_{index}"))
                    .unwrap();
                let limit = u64::MAX.checked_div(c).unwrap_or(u64::MAX);
                for x in [0, 1, limit, limit.saturating_add(1), u64::MAX] {
                    let product = x.checked_mul(c);
                    assert_eq!(
                        checked.call(&mut store, x).unwrap(),
                        product.unwrap_or(83),
                        "{x} * {c}"
                    );
                    let result = mul.call(&mut store, x);
                    if checks && product.is_none() {
                        assert_eq!(
                            result.unwrap_err().as_trap_code(),
                            Some(wasmi::TrapCode::UnreachableCodeReached)
                        );
                    } else {
                        assert_eq!(result.unwrap(), x.wrapping_mul(c), "{x} * {c}");
                    }
                }
            }
            let compound = instance
                .get_typed_func::<u64, u64>(&store, "compound")
                .unwrap();
            assert_eq!(compound.call(&mut store, u64::MAX / 3).unwrap(), u64::MAX);
            let result = compound.call(&mut store, u64::MAX / 3 + 1);
            if checks {
                assert_eq!(
                    result.unwrap_err().as_trap_code(),
                    Some(wasmi::TrapCode::UnreachableCodeReached)
                );
            } else {
                assert_eq!(result.unwrap(), 2);
            }
        }
    }
}

#[test]
fn direct_wasm_folds_checked_reference_member_offsets() {
    let ws = Workspace::new("direct-wasm-reference-offsets");
    let source = r"
struct Row { pad: u8, words: [u64; 3] }
struct Nested { tag: u32, rows: [Row; 2] }
repr(C, packed) struct Packed { pad: u8, word: u32 }
static mut RECORD: Nested = Nested { tag: 0, rows: [Row { pad: 0, words: [0; 3] }; 2] };
static mut PACKET: Packed = Packed { pad: 0, word: 0 };
static mut ARRAY: [u64; 4] = [0; 4];
fn get_nested(value: &Nested) -> u64 { return (*value).rows[1].words[2]; }
fn set_nested(value: &mut Nested, word: u64) -> void { (*value).rows[1].words[2] = word; }
fn get_packed(value: &Packed) -> u32 { return (*value).word; }
fn set_packed(value: &mut Packed, word: u32) -> void { (*value).word = word; }
inline fn pick(values: &[u64; 4], i: usize) -> u64 { return (*values)[i]; }
fn set_array(values: &mut [u64; 4], word: u64) -> void { (*values)[2] = word; }
export C fn read() -> u64 { unsafe { return get_nested(&RECORD); } }
export C fn write(word: u64) -> void { unsafe { set_nested(&mut RECORD, word); } }
export C fn packed_read() -> u32 { unsafe { return get_packed(&PACKET); } }
export C fn packed_write(word: u32) -> void { unsafe { set_packed(&mut PACKET, word); } }
export C fn array_read() -> u64 { unsafe { return pick(&ARRAY, 2); } }
export C fn array_write(word: u64) -> void { unsafe { set_array(&mut ARRAY, word); } }
";
    for platform in PLATFORMS {
        ws.write_file("input.zeo", source);
        let bytes = module(&ws, platform, "debug", true);
        let ops = operators(&bytes);
        for offset in [16, 64] {
            assert!(ops.iter().any(|op| matches!(op, Operator::I64Load { memarg } if memarg.offset == offset && memarg.align == 3)));
            assert!(ops.iter().any(|op| matches!(op, Operator::I64Store { memarg } if memarg.offset == offset && memarg.align == 3)));
        }
        assert!(ops.iter().any(|op| matches!(op, Operator::I32Load { memarg } if memarg.offset == 1 && memarg.align == 0)));
        assert!(ops.iter().any(|op| matches!(op, Operator::I32Store { memarg } if memarg.offset == 1 && memarg.align == 0)));
        assert!(ops.iter().all(|op| !matches!(
            op,
            Operator::Unreachable | Operator::I32Add | Operator::I64Add
        )));

        let invalid = format!(
            "{source}\nexport C fn out_of_bounds() -> u64 {{ unsafe {{ return pick(&ARRAY, 4); }} }}\n"
        );
        ws.write_file("input.zeo", &invalid);
        let bytes = module(&ws, platform, "debug", true);
        let (mut store, instance) = wasm64::instantiate(&bytes);
        for (writer, reader, expected) in
            [("write", "read", 42), ("array_write", "array_read", 123)]
        {
            let write = instance.get_typed_func::<u64, ()>(&store, writer).unwrap();
            let read = instance.get_typed_func::<(), u64>(&store, reader).unwrap();
            write.call(&mut store, expected).unwrap();
            assert_eq!(read.call(&mut store, ()).unwrap(), expected);
        }
        let write = instance
            .get_typed_func::<u32, ()>(&store, "packed_write")
            .unwrap();
        let read = instance
            .get_typed_func::<(), u32>(&store, "packed_read")
            .unwrap();
        write.call(&mut store, 345).unwrap();
        assert_eq!(read.call(&mut store, ()).unwrap(), 345);
        let bad = instance
            .get_typed_func::<(), u64>(&store, "out_of_bounds")
            .unwrap();
        assert!(bad.call(&mut store, ()).is_err());
    }
}

#[test]
fn direct_wasm_forwards_unmodified_inline_arguments() {
    let ws = Workspace::new("direct-wasm-forward-inline-args");
    ws.write_file(
        "input.zeo",
        r"
inline fn mask(value: i32) -> i32 { return value ^ 11; }
export C fn run(x: i32) -> i32 { return mask(x); }
",
    );
    let bytes = module(&ws, PLATFORMS[0], "debug", true);
    assert!(operators(&bytes).iter().all(|op| !matches!(
        op,
        Operator::LocalSet { .. } | Operator::LocalTee { .. } | Operator::Call { .. }
    )));

    ws.write_file(
        "input.zeo",
        r"
inline fn encode(left: i32, right: i32) -> i32 { return 10 * left + right; }
inline fn increment(n: &mut i32) -> i32 { *n += 1; return *n; }
export C fn run() -> i32 {
    var n: i32 = 5;
    var sum: i32 = encode(n, increment(&mut n));
    const zero: i32 = 0;
    for i in zero..3 { sum += encode(i, increment(&mut n)); }
    return sum;
}
",
    );
    let bytes = module(&ws, PLATFORMS[0], "debug", true);
    let (mut store, instance) = wasm64::instantiate(&bytes);
    let run = instance.get_typed_func::<(), i32>(&store, "run").unwrap();
    assert_eq!(run.call(&mut store, ()).unwrap(), 110);
}

#[test]
fn direct_wasm_inline_constant_for_bounds_preserve_integer_ranges() {
    let ws = Workspace::new("direct-wasm-inline-for-bounds");
    ws.write_file(
        "input.zeo",
        r"
inline fn signed64(end: i64) -> i64 {
    const start: i64 = -2;
    var total: i64 = 0;
    for i in start..=end { total += i; }
    return total;
}
export C fn run() -> i64 {
    const signed32_start: i32 = -3;
    const unsigned32_start: u32 = 4294967294;
    const unsigned64_start: u64 = 18446744073709551614;
    var n: i64 = signed64(1);
    for i in signed32_start..-1 { n += 10; }
    for i in unsigned32_start..=4294967295 { n += 100; }
    for i in unsigned64_start..=18446744073709551615 { n += 1000; }
    for i in 0..0 { n += 10000; }
    return n;
}
",
    );
    for platform in PLATFORMS {
        let bytes = module(&ws, platform, "debug", true);
        let ops = operators(&bytes);
        assert!(
            ops.windows(2)
                .any(|w| matches!(w, [Operator::I64Const { value: 1 }, Operator::I64GtS]))
        );
        assert!(
            ops.windows(2)
                .any(|w| matches!(w, [Operator::I64Const { value: -1 }, Operator::I64GtU]))
        );
        assert!(
            ops.windows(2)
                .any(|w| matches!(w, [Operator::I32Const { value: -1 }, Operator::I32GtU]))
        );
        let (mut store, instance) = wasm64::instantiate(&bytes);
        let run = instance.get_typed_func::<(), i64>(&store, "run").unwrap();
        assert_eq!(run.call(&mut store, ()).unwrap(), 2218);
    }
}

#[test]
fn direct_wasm_inline_scalar_loop_has_no_calls_or_stack() {
    let ws = Workspace::new("direct-wasm-inline-scalar-loop");
    ws.write_file(
        "input.zeo",
        r"
use intrinsic;
fn twice(value: i32) -> i32 { return intrinsic.num.wrapping_mul(value, 2); }
inline fn step(dst: &mut i32, ordinal: i32, bias: i32) -> void {
    if ordinal == 0 { *dst += bias; return; }
    *dst = intrinsic.num.wrapping_add(twice(*dst), ordinal);
}
export C fn execute(limit: i32) -> i32 {
    var dst: i32 = 3;
    if false { const discarded = [1, 2, 3, 4]; }
    for ordinal in 0..limit { step(&mut dst, ordinal, 7); }
    return dst;
}
",
    );
    for platform in PLATFORMS {
        for profile in ["debug", "iteration", "shipping"] {
            for checks in [true, false] {
                let bytes = module(&ws, platform, profile, checks);
                let ops = operators(&bytes);
                assert!(
                    ops.iter().all(|op| !matches!(
                        op,
                        Operator::Call { .. }
                            | Operator::GlobalGet { .. }
                            | Operator::GlobalSet { .. }
                    )),
                    "{platform} {profile} {checks}: {ops:?}"
                );
                assert!(ops.iter().any(|op| matches!(op, Operator::I32Shl)));
                assert!(
                    bytes.len() < 240,
                    "{platform} {profile} {checks}: {} bytes",
                    bytes.len()
                );
                let (mut store, instance) = wasm64::instantiate(&bytes);
                let execute = instance
                    .get_typed_func::<i32, i32>(&store, "execute")
                    .unwrap();
                assert_eq!(execute.call(&mut store, 0).unwrap(), 3);
                assert_eq!(execute.call(&mut store, 4).unwrap(), 91);
            }
        }
    }
}

#[test]
fn direct_wasm_inline_preserves_cleanup_argument_order_and_aliases() {
    let ws = Workspace::new("direct-wasm-inline-cleanup");
    ws.write_file("input.zeo", r"
inline fn digit(log: &mut i32, n: i32) -> i32 { *log = *log * 10 + n; return n; }
inline fn choose(ok: bool, a: i32, b: i32) -> Result<i32, i32> {
    if !ok { return Result.Err(b); }
    return Result.Ok(a);
}
inline fn process(log: &mut i32, ok: bool, a: i32, b: i32) -> Result<i32, i32> {
    defer { *log += 1; }
    errdefer { *log += 20; }
    const value = try choose(ok, a, b);
    return Result.Ok(value);
}
fn pair(a: &i32, b: &i32) -> i32 { return *a + *b; }
inline fn write_raw(value: &mut i32, alias: RawPtr<i32>) -> i32 {
    unsafe { intrinsic.mem.raw_ptr_write(alias, 17); }
    return *value;
}
export C fn raw_alias() -> i32 {
    var value: i32 = 5;
    unsafe {
        const alias = intrinsic.mem.raw_ptr_from_raw(i32, intrinsic.mem.raw_ref_mut(&mut value));
        return write_raw(&mut value, alias);
    }
}
export C fn execute(ok: bool) -> i32 {
    var log: i32 = 0;
    var trace: i32 = 0;
    const result = process(&mut log, ok, digit(&mut trace, 2), digit(&mut trace, 3));
    const both = pair(&trace, &trace);
    return match result { Result.Ok(v) => both * 10 + log + v, Result.Err(e) => both * 10 + log + e, };
}
");
    for platform in PLATFORMS {
        let bytes = module(&ws, platform, "debug", true);
        assert!(
            operators(&bytes)
                .iter()
                .all(|op| !matches!(op, Operator::Call { .. }))
        );
        let (mut store, instance) = wasm64::instantiate(&bytes);
        let execute = instance
            .get_typed_func::<i32, i32>(&store, "execute")
            .unwrap();
        assert_eq!(execute.call(&mut store, 1).unwrap(), 463);
        assert_eq!(execute.call(&mut store, 0).unwrap(), 484);
        let raw_alias = instance
            .get_typed_func::<(), i32>(&store, "raw_alias")
            .unwrap();
        assert_eq!(raw_alias.call(&mut store, ()).unwrap(), 17);
    }
}

#[test]
fn direct_wasm_keeps_recursive_functions_and_live_traps() {
    let ws = Workspace::new("direct-wasm-inline-recursion");
    ws.write_file(
        "input.zeo",
        r"
inline fn even(n: i32) -> bool { if n == 0 { return true; } return odd(n - 1); }
inline fn odd(n: i32) -> bool { if n == 0 { return false; } return even(n - 1); }
export C fn loop_test(n: i32) -> i32 {
    while true {
        if !even(n) { break; }
        return n;
    }
    return 0;
}

export C fn shifts(n: i32) -> i32 { return (~n >> 3) << 2; }
export C fn may_trap(n: u32, count: u32) -> u32 { return n << count; }
export C fn wraps(n: u32, count: u32) -> u32 {
    return intrinsic.num.wrapping_shr(n, count);
}
export C fn branches(n: i32) -> i32 {
    return if true { n + 1 } else { n / 0 };
}
",
    );
    for platform in PLATFORMS {
        for checks in [true, false] {
            let bytes = module(&ws, platform, "shipping", checks);
            let ops = operators(&bytes);
            assert!(ops.iter().any(|op| matches!(op, Operator::Call { .. })));
            assert!(ops.iter().any(|op| matches!(op, Operator::I32ShrS)));
            assert!(ops.iter().all(|op| !matches!(
                op,
                Operator::I64Shl | Operator::I64ShrS | Operator::I64ShrU | Operator::I64DivS
            )));
            let (mut store, instance) = wasm64::instantiate(&bytes);
            let loop_test = instance
                .get_typed_func::<i32, i32>(&store, "loop_test")
                .unwrap();
            assert_eq!(loop_test.call(&mut store, 10).unwrap(), 10);
            assert_eq!(loop_test.call(&mut store, 11).unwrap(), 0);
            let shifts = instance
                .get_typed_func::<i32, i32>(&store, "shifts")
                .unwrap();
            assert_eq!(shifts.call(&mut store, 23).unwrap(), -12);
            let branches = instance
                .get_typed_func::<i32, i32>(&store, "branches")
                .unwrap();
            assert_eq!(branches.call(&mut store, 41).unwrap(), 42);
            let may_trap = instance
                .get_typed_func::<(u32, u32), u32>(&store, "may_trap")
                .unwrap();
            assert_eq!(may_trap.call(&mut store, (7, 3)).unwrap(), 56);
            let over = may_trap.call(&mut store, (1, 32));
            if checks {
                assert!(over.is_err());
            } else {
                assert_eq!(over.unwrap(), 0);
            }
            let wraps = instance
                .get_typed_func::<(u32, u32), u32>(&store, "wraps")
                .unwrap();
            assert!(wraps.call(&mut store, (1, 32)).is_err());
        }
    }
}

#[test]
fn direct_wasm_inline_stack_is_reserved_only_on_the_taken_path() {
    let ws = Workspace::new("direct-wasm-inline-stack-scope");
    ws.write_file(
        "input.zeo",
        r"
inline fn needs_stack(index: usize) -> u8 {
    const bytes: [u8; 9000000] = [1; 9000000];
    return bytes[index];
}
export C fn execute(take: bool) -> u8 {
    if take { return needs_stack(0); }
    return 42;
}
",
    );
    for platform in PLATFORMS {
        let bytes = module(&ws, platform, "shipping", true);
        assert!(
            operators(&bytes)
                .iter()
                .all(|op| !matches!(op, Operator::Call { .. }))
        );
        let (mut store, instance) = wasm64::instantiate(&bytes);
        let execute = instance
            .get_typed_func::<i32, i32>(&store, "execute")
            .unwrap();
        assert_eq!(execute.call(&mut store, 0).unwrap(), 42);
        assert!(execute.call(&mut store, 1).is_err());
        assert_eq!(execute.call(&mut store, 0).unwrap(), 42);
    }
}

#[test]
fn direct_wasm_dense_matches_and_relocated_aligned_accesses() {
    let ws = Workspace::new("direct-wasm-dense-relocations");
    ws.write_file(
        "input.zeo",
        r"
struct State { tag: u8, words: [u32; 4] }
repr(C, packed) struct Packed { prefix: u8, value: u32 }
static mut STATE: State = State { tag: 1, words: [11, 17, 23, 29] };
static PACKED: Packed = Packed { prefix: 2, value: 123456 };
enum Op { Add, Sub, Swap, Value { number: u32 } }
fn opcode(key: u32) -> Op {
    return match key { 1 => Op.Add, 2 => Op.Sub, 3 => Op.Swap, _ => Op.Value { number: key }, };
}
export C fn execute(key: u32) -> u32 {
    unsafe {
        const stamp = STATE.tag;
        STATE.words[0] += 1;
        return match opcode(key) {
            Op.Add => STATE.words[0], Op.Sub => STATE.words[1], Op.Swap => STATE.words[2],
            Op.Value { number } => STATE.words[number & 3],
        };
    }
}
export C fn read_tag() -> u8 { unsafe { return STATE.tag; } }
export C fn packed_value() -> u32 { return PACKED.value; }
",
    );
    let linker = configured_linker();
    for platform in PLATFORMS {
        let standalone = module(&ws, platform, "iteration", true);
        let ops = operators(&standalone);
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(op, Operator::BrTable { .. }))
                .count(),
            2
        );
        assert!(ops.iter().any(|op| matches!(op, Operator::I32Load { memarg } if memarg.align == 2 && memarg.offset != 0)));
        assert!(ops.iter().any(|op| matches!(op, Operator::I32Load { memarg } if memarg.align == 0 && memarg.offset == 1)));
        assert!(
            ops.iter()
                .any(|op| matches!(op, Operator::I32Shl | Operator::I64Shl))
        );
        verify_dense_module(&standalone);

        wasm64::success(wasm64::compile_platform(
            &ws,
            platform,
            "direct-wasm",
            true,
            &["--emit-object"],
        ));
        let object = ws.join("build/input.o");
        let bytes = std::fs::read(&object).unwrap();
        Validator::new().validate_all(&bytes).unwrap();
        assert!(
            Parser::new(0).parse_all(&bytes).any(
                |p| matches!(p.unwrap(), Payload::CustomSection(s) if s.name() == "reloc.CODE")
            )
        );
        if let Some(ld) = &linker {
            wasm64::success(
                std::process::Command::new(ld)
                    .current_dir(&ws.0)
                    .args([
                        if platform == PLATFORMS[0] {
                            "-mwasm32"
                        } else {
                            "-mwasm64"
                        },
                        "--no-entry",
                        "--export=execute",
                        "--export=read_tag",
                        "--export=packed_value",
                        "-o",
                        "linked.wasm",
                    ])
                    .arg(object)
                    .output()
                    .unwrap(),
            );
            verify_dense_module(&std::fs::read(ws.join("linked.wasm")).unwrap());
        }
    }
}

fn verify_dense_module(bytes: &[u8]) {
    let (mut store, instance) = wasm64::instantiate(bytes);
    let execute = instance
        .get_typed_func::<u32, u32>(&store, "execute")
        .unwrap();
    for (key, expected) in [(1, 12), (2, 17), (3, 23), (7, 29), (1, 16)] {
        assert_eq!(execute.call(&mut store, key).unwrap(), expected);
    }
    let tag = instance
        .get_typed_func::<(), u32>(&store, "read_tag")
        .unwrap();
    assert_eq!(tag.call(&mut store, ()).unwrap(), 1);
    let packed = instance
        .get_typed_func::<(), u32>(&store, "packed_value")
        .unwrap();
    assert_eq!(packed.call(&mut store, ()).unwrap(), 123_456);
}

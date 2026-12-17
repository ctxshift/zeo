use super::MemoryExt;
use crate::common::{self, Workspace};
use std::process::Command;

const RAW_SLICE_SOURCE: &str = r"
use intrinsic;
fn view<'a, T>(owner: &'a T, data: RawPointer, len: usize) -> Slice<'a> {
    unsafe { return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(owner), data, len); }
}
fn main() -> i32 {
    const owner: u8 = 42;
    unsafe {
        const empty = view::<u8>(&owner, intrinsic.mem.raw_null(), 0);
        if intrinsic.mem.len(empty) != 0
            || intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(empty)) { return 1; }
        const bytes = view::<u8>(&owner, intrinsic.mem.raw_ref(&owner), 1);
        return intrinsic.num.assert_exact(i32, bytes[0]);
    }
}
";

#[test]
fn raw_slice_constructor_normalizes_empty_data_and_checks_nonempty_data() {
    let work = Workspace::new("zeo-raw-slice");
    let valid = work.source(RAW_SLICE_SOURCE);
    let built = work.build_program(&valid);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert_eq!(work.run_exe().code(), Some(42));

    let invalid = work.source(&RAW_SLICE_SOURCE.replace(
        "view::<u8>(&owner, intrinsic.mem.raw_ref(&owner), 1)",
        "view::<u8>(&owner, intrinsic.mem.raw_null(), 1)",
    ));
    let built = work.build_program(&invalid);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let result = Command::new(work.executable()).output().unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("null data for non-empty slice"),
        "{result:?}"
    );
}

#[test]
fn raw_slice_constructor_requires_unsafe_and_preserves_the_lease_origin() {
    let work = Workspace::new("zeo-raw-slice-borrows");
    for (body, expected) in [
        (
            "return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(input), intrinsic.mem.raw_null(), 0);",
            "unsafe block",
        ),
        (
            "const local: u8 = 42; unsafe { return intrinsic.mem.slice_from_raw(intrinsic.mem.lease(&local), intrinsic.mem.raw_ref(&local), 1); }",
            "returned borrow is not justified",
        ),
    ] {
        let source = work.source(&format!(
            "use intrinsic; pub fn view<'a>(input: &'a u8) -> Slice<'a> {{ {body} }} fn main() -> i32 {{ return 0; }}"
        ));
        let checked = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let error = String::from_utf8_lossy(&checked.stderr);
        assert!(
            !checked.status.success() && error.contains(expected),
            "{error}"
        );
    }
}

#[test]
fn bare_and_u8_slice_types_are_interchangeable_and_malformed_args_fail() {
    let workspace = Workspace::new("zeo-memory-slice-u8");
    let valid = workspace.source(
        r"
use intrinsic;
fn accept_const(a: Slice, b: Slice<u8>) -> i32 {
    if intrinsic.mem.len(a) != intrinsic.mem.len(b) { return 1; }
    if !intrinsic.mem.slices_equal(a, b) { return 2; }
    return 0;
}
fn accept_mut(a: SliceMut, b: SliceMut<u8>) -> void {
    a[0] = b[0];
}
fn main() -> i32 {
    var alloc = intrinsic.mem.heap();
    defer intrinsic.mem.end(move alloc);
    var b1 = intrinsic.mem.allocate_heap_or_panic(&alloc, 2, 7);
    defer intrinsic.mem.release(move b1);
    var b2 = intrinsic.mem.allocate_heap_or_panic(&alloc, 2, 9);
    defer intrinsic.mem.release(move b2);
    const s1: Slice<u8> = intrinsic.mem.slice(&b1);
    const s2: Slice = intrinsic.mem.slice(&b1);
    if accept_const(s1, s2) != 0 { return 1; }
    var m1: SliceMut<u8> = intrinsic.mem.slice_mut(&mut b1);
    var m2: SliceMut = intrinsic.mem.slice_mut(&mut b2);
    accept_mut(move m1, move m2);
    return if intrinsic.mem.slice(&b1)[0] == 9 { 42 } else { 2 };
}
",
    );
    let built = workspace.build_program(&valid);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    for bad_ty in [
        "Slice<'a, 'b>",
        "Slice<u32, u64>",
        "SliceMut<'a, 'b>",
        "SliceMut<u32, u64>",
    ] {
        let source = workspace.source(&format!(
            "fn bad<'a, 'b>(value: {bad_ty}) -> void {{ _ = value; }}\nfn main() -> i32 {{ return 0; }}\n"
        ));
        let output = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success()
                && stderr.contains("optional lifetime and optional element type"),
            "{bad_ty}: {stderr}"
        );
    }
}

#[test]
fn copies_checked_slices_into_mutable_subslices() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r"
use intrinsic;
fn main() -> i32 {
    var allocator = intrinsic.mem.heap();
    var input = intrinsic.mem.allocate_heap_or_panic(&allocator, 3, 0);
    var output = intrinsic.mem.allocate_heap_or_panic(&allocator, 6, 0);
    { const bytes = intrinsic.mem.slice_mut(&mut input); bytes[0] = 40; bytes[1] = 1; bytes[2] = 1; }
    intrinsic.mem.copy(intrinsic.mem.subslice_mut(intrinsic.mem.slice_mut(&mut output), 2, 3), intrinsic.mem.slice(&input));
    const view = intrinsic.mem.slice(&output);
    const result = intrinsic.num.assert_exact(i32, view[2])
        + intrinsic.num.assert_exact(i32, view[3])
        + intrinsic.num.assert_exact(i32, view[4]);
    intrinsic.mem.release(move output);
    intrinsic.mem.release(move input);
    intrinsic.mem.end(move allocator);
    return result;
}
",
    );
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = common::zeo_bin()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn reborrows_exclusive_slices_for_sequential_helpers() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r"
fn put(output: &mut SliceMut, index: usize, value: u8) -> void {
    (*output)[index] = value;
}
fn main() -> i32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0);
    const output = intrinsic.mem.slice_mut(&mut buffer);
    put(&mut output, 0, 40);
    put(&mut output, 1, 2);
    const result = intrinsic.num.assert_exact(i32, output[0]) + intrinsic.num.assert_exact(i32, output[1]);
    intrinsic.mem.release(move buffer);
    intrinsic.mem.end(move allocator);
    return result;
}
",
    );
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = common::zeo_bin()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn borrowed_mutable_slice_exposes_raw_storage() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r"use intrinsic;
fn main() -> i32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0);
    var result = 1;
    {
        const bytes = intrinsic.mem.slice_mut(&mut buffer);
        unsafe { intrinsic.mem.raw_write(intrinsic.mem.raw_slice_mut(&bytes), 0, 42); }
        if bytes[0] == 42 { result = 42; }
    }
    intrinsic.mem.release(move buffer);
    intrinsic.mem.end(move allocator);
    return result;
}
",
    );
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = common::zeo_bin()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn rejects_overlapping_and_shared_slice_reborrows() {
    let setup = "var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); const output = intrinsic.mem.slice_mut(&mut buffer);";
    for (body, expected) in [
        (
            "const first = &mut output; const second = &mut output; (*first)[0] = 1; (*second)[1] = 2;",
            "access conflicts with a live borrow",
        ),
        (
            "const shared = &output; (*shared)[0] = 42;",
            "cannot mutate through a shared reference",
        ),
        (
            "const first = &mut output; output[0] = 1; (*first)[1] = 2;",
            "access conflicts with a live borrow",
        ),
    ] {
        let source = format!(
            "fn main() -> i32 {{ {setup} {body} intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 0; }}"
        );
        let output = Workspace::new("zeo-memory").emit(&source);
        assert!(!output.status.success(), "accepted {body}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{body}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn rejects_invalid_memory_lifetimes_and_raw_access() {
    for (body, expected) in [
        (
            "const bytes = intrinsic.mem.slice(&buffer); intrinsic.mem.release(move buffer); const x = bytes[0];",
            "live borrow",
        ),
        (
            "intrinsic.mem.end(move allocator); intrinsic.mem.release(move buffer);",
            "live borrow",
        ),
        (
            "const duplicate = buffer; intrinsic.mem.release(move duplicate); intrinsic.mem.release(move buffer);",
            "explicit move",
        ),
        (
            "const bytes = intrinsic.mem.slice(&buffer); bytes[0] = 2; intrinsic.mem.release(move buffer);",
            "shared reference",
        ),
        (
            "const raw = intrinsic.mem.raw(&mut buffer); const x = intrinsic.mem.raw_read(raw, 0); intrinsic.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const raw = intrinsic.mem.raw(&mut buffer); intrinsic.mem.raw_write(raw, 0, 42); intrinsic.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const bytes = intrinsic.mem.slice(&buffer); const raw = intrinsic.mem.raw_slice(bytes); intrinsic.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const bytes = intrinsic.mem.slice_mut(&mut buffer); const raw = intrinsic.mem.raw_slice_mut(&bytes); intrinsic.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const bytes = intrinsic.mem.slice_mut(&mut buffer); const other = bytes; intrinsic.mem.release(move buffer);",
            "explicit move",
        ),
        (
            "const raw = intrinsic.mem.raw(&mut buffer); storage[0] = 2; intrinsic.mem.release(move buffer);",
            "live borrow",
        ),
        (
            "const other = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 0); intrinsic.mem.release(move other); intrinsic.mem.release(move buffer);",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new("zeo-memory");
        let source = format!(
            "fn main() -> i32 {{ var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); {body} intrinsic.mem.end(move allocator); return 0; }}"
        );
        let output = workspace.emit(&source);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "{body}: expected {expected}, got {error}"
        );
    }
    for (source, expected) in [
        (
            "struct Inner { buffer: Buffer } struct Outer { inner: Inner } fn escape<'a>(input: &'a mut i32) -> Buffer<'a> { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); const outer = Outer { inner: Inner { buffer: intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0) } }; const b = move outer.inner.buffer; intrinsic.mem.end(move allocator); return move b; }",
            "live borrow",
        ),
        (
            "fn replace(p: &mut Slice, source: Slice) -> void { *p = source; }",
            "borrowed assignment requires a plain value",
        ),
        (
            "fn replace<'a>(one: Slice<'a>) -> Slice<'a> { var bytes: [u8; 4] = [0; 4]; var buffer = intrinsic.mem.fixed(&mut bytes); var allocated = intrinsic.mem.allocate_or_panic(&mut buffer, 2, 0); const local = intrinsic.mem.slice(&allocated); var value = one; value = local; intrinsic.mem.release(move allocated); intrinsic.mem.end(move buffer); return value; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a mut i32) -> Buffer<'a> { var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes); return intrinsic.mem.allocate_or_panic(&mut allocator, 4, 0); }",
            "input lifetime relationships",
        ),
        (
            "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes); const raw = intrinsic.mem.allocate_uninit_or_panic(&mut allocator, 4); const buffer = intrinsic.mem.assume_init(move raw); intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); }",
            "unsafe block",
        ),
        (
            "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut bytes); var raw = intrinsic.mem.allocate_uninit_or_panic(&mut allocator, 4); const bytes = intrinsic.mem.slice(&raw); intrinsic.mem.release(move raw); intrinsic.mem.end(move allocator); }",
            "expected &Buffer",
        ),
    ] {
        let workspace = Workspace::new("zeo-memory");
        let output = workspace.emit(&format!("{source} fn main() -> i32 {{ return 0; }}"));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}, got {error}"
        );
    }
}

#[test]
fn checks_runtime_slice_bounds_and_explicit_allocation_panics() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r"
fn scenario(index: usize, fail: bool) -> i32 {
    var storage: [u8; 4] = [0; 4];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    if fail {
        const impossible = intrinsic.mem.allocate_or_panic(&mut allocator, 9, 0);
        intrinsic.mem.release(move impossible);
        return 1;
    }
    const buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 2, 21);
    defer intrinsic.mem.release(move buffer);
    const bytes = intrinsic.mem.slice(&buffer);
    return intrinsic.num.assert_exact(i32, bytes[index]) + 21;
}


fn main() -> i32 { return 0; }
",
    );
    let generated = workspace.0.join("generated.c");
    let driver = workspace.0.join("driver.c");
    let executable = workspace
        .0
        .join(format!("driver{}", std::env::consts::EXE_SUFFIX));
    for checks in ["on", "off"] {
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(&generated)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let code = std::fs::read_to_string(&generated).unwrap();
        assert_eq!(code.contains("slice index out of bounds"), checks == "on");
        let prototype = code
            .lines()
            .find(|line| {
                line.starts_with("int32_t zeo_")
                    && line.ends_with("(uintptr_t zeo_v0, bool zeo_v1);")
            })
            .unwrap();
        let symbol = prototype
            .trim_start_matches("int32_t ")
            .trim_end_matches("(uintptr_t zeo_v0, bool zeo_v1);");
        common::write_source(&driver, format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 3) return 1; return {symbol}((uintptr_t)strtoul(argv[1], 0, 10), argv[2][0] == '1'); }}\n")).unwrap();
        for optimized in [false, true] {
            workspace.compile_driver(&driver, &executable, optimized);
            for (index, fail, expected) in [("0", "0", 42), ("0", "1", 101), ("2", "0", 101)] {
                if checks == "off" && index == "2" {
                    continue;
                }
                let run = Command::new(&executable)
                    .args([index, fail])
                    .output()
                    .unwrap();
                assert_eq!(
                    run.status.code(),
                    Some(expected),
                    "checks={checks}, optimized={optimized}, index={index}, fail={fail}: {}",
                    String::from_utf8_lossy(&run.stderr)
                );
                if expected == 101 {
                    let stderr = String::from_utf8(run.stderr).unwrap();
                    let (message, site) = if fail == "1" {
                        ("Zeo panic: allocation failed", "input.zeo:7")
                    } else {
                        ("Zeo panic: slice index out of bounds", "input.zeo:14")
                    };
                    let mut lines = stderr.lines();
                    assert_eq!(lines.next(), Some(message));
                    assert!(
                        lines.next().is_some_and(|line| line.ends_with(site)),
                        "{stderr}"
                    );
                }
            }
        }
    }
}

#[test]
fn forms_bounded_borrowed_subslices_with_checks_on_and_off() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r"
fn main() -> i32 {
    const input: [u8; 3] = [65, 195, 169];
    match intrinsic.text.validate(&input) {
        Result.Ok(value) => {
            const tail = intrinsic.mem.subslice(intrinsic.text.bytes(value), 1, 2);
            match intrinsic.text.validate(tail) {
                Result.Ok(valid) => {
                    const bytes = intrinsic.text.bytes(valid);
                    if intrinsic.text.len(valid) != 2 || bytes[0] != 195 { return 1; }
                }
                Result.Err(error) => { return 2; }
            }
            const continuation = intrinsic.mem.subslice(intrinsic.text.bytes(value), 2, 1);
            match intrinsic.text.validate(continuation) {
                Result.Ok(invalid) => { return 3; }
                Result.Err(error) => {
                    match error { TextError.InvalidUtf8 => {} _ => { return 4; } }
                }
            }
            return 42;
        }
        Result.Err(error) => { return 5; }
    }
}
",
    );
    for checks in ["on", "off"] {
        let executable = workspace.0.join(format!("valid-{checks}.exe"));
        let build = common::zeo_bin()
            .args(["build", source.to_str().unwrap(), "-o"])
            .arg(&executable)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }

    let invalid = workspace.source(
        r"
fn main() -> i32 {
    const input: [u8; 2] = [65, 66];
    match intrinsic.text.validate(&input) {
        Result.Ok(value) => {
            const outside = intrinsic.mem.subslice(intrinsic.text.bytes(value), 2, 1);
            return intrinsic.num.assert_exact(i32, intrinsic.mem.len(outside));
        }
        Result.Err(error) => { return 1; }
    }
}
",
    );
    for checks in ["on", "off"] {
        let executable = workspace.0.join(format!("invalid-{checks}.exe"));
        let build = common::zeo_bin()
            .args(["build", invalid.to_str().unwrap(), "-o"])
            .arg(&executable)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&executable).output().unwrap();
        assert_eq!(run.status.code(), Some(101));
        assert!(String::from_utf8_lossy(&run.stderr).contains("subslice out of bounds"));
    }
}

#[test]
fn rejects_releasing_subslice_storage_while_borrowed() {
    let output = Workspace::new("zeo-memory").emit(
        r"
fn main() -> i32 {
    var storage: [u8; 2] = [0; 2];
    var allocator = intrinsic.mem.fixed(&mut storage);
    const buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 2, 65);
    const part = intrinsic.mem.subslice(intrinsic.mem.slice(&buffer), 0, 1);
    intrinsic.mem.release(move buffer);
    const result = intrinsic.num.assert_exact(i32, part[0]);
    intrinsic.mem.end(move allocator);
    return result;
}
",
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("borrow"));
}

#[test]
fn slices_equal_compares_byte_slices() {
    let workspace = Workspace::new("zeo-memory-slices-equal");
    let source = workspace.source(
        r#"
fn main() -> i32 {
    const a = b"hello";
    const b = b"hello";
    const c = b"world";
    const d = b"hell";
    const empty1 = b"";
    const empty2 = intrinsic.mem.subslice(a, 5, 0);

    if !intrinsic.mem.slices_equal(a, b) { return 1; }
    if intrinsic.mem.slices_equal(a, c) { return 2; }
    if intrinsic.mem.slices_equal(a, d) { return 3; }
    if !intrinsic.mem.slices_equal(empty1, empty2) { return 4; }
    if intrinsic.mem.slices_equal(empty1, d) { return 5; }
    if !intrinsic.mem.slices_equal(intrinsic.mem.subslice(a, 1, 3), intrinsic.mem.subslice(b, 1, 3)) { return 6; }
    return 42;
}
"#,
    );
    let executable = workspace.0.join("slices_equal.exe");
    let build = common::zeo_bin()
        .args(["build", source.to_str().unwrap(), "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
}

#[test]
fn portable_slice_search_and_fill() {
    Workspace::new("zeo-search").run_program(concat!(
        "use intrinsic;\n",
        include_str!("../../fixtures/byte_search.zeo"),
        "fn main() -> i32 { return probe_bytes(97); }"
    ));
}

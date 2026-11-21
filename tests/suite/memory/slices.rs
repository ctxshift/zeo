use super::MemoryExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn slice_value_type_argument_suggests_a_byte_view() {
    let workspace = Workspace::new("zeo-memory");
    for name in ["Slice", "SliceMut"] {
        let source = workspace.source(&format!(
            "fn take(value: {name}<u8>) -> void {{ _ = value; }}\nfn main() -> i32 {{ return 0; }}\n"
        ));
        let output = common::zeo_bin()
            .arg("check")
            .arg(source)
            .arg("--diagnostic-format=json")
            .output()
            .unwrap();
        assert!(!output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        let diagnostic = &report["diagnostics"][0];
        assert!(
            diagnostic["message"]
                .as_str()
                .unwrap()
                .contains("borrowed byte view"),
            "{report}"
        );
        assert_eq!(diagnostic["suggestions"][0]["replacement"], name);
        assert_eq!(diagnostic["primary"]["line"], 1);
    }
}

#[test]
fn copies_checked_slices_into_mutable_subslices() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r"
use std;
fn main() -> i32 {
    var allocator = std.mem.heap();
    var input = std.mem.allocate_heap_or_panic(&allocator, 3, 0);
    var output = std.mem.allocate_heap_or_panic(&allocator, 6, 0);
    { const bytes = std.mem.slice_mut(&mut input); bytes[0] = 40; bytes[1] = 1; bytes[2] = 1; }
    std.mem.copy(std.mem.subslice_mut(std.mem.slice_mut(&mut output), 2, 3), std.mem.slice(&input));
    const view = std.mem.slice(&output);
    const result = std.num.assert_exact(i32, view[2])
        + std.num.assert_exact(i32, view[3])
        + std.num.assert_exact(i32, view[4]);
    std.mem.release(move output);
    std.mem.release(move input);
    std.mem.end(move allocator);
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
    var allocator = std.mem.fixed(&mut storage);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 4, 0);
    const output = std.mem.slice_mut(&mut buffer);
    put(&mut output, 0, 40);
    put(&mut output, 1, 2);
    const result = std.num.assert_exact(i32, output[0]) + std.num.assert_exact(i32, output[1]);
    std.mem.release(move buffer);
    std.mem.end(move allocator);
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
        r"use std;
fn main() -> i32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = std.mem.fixed(&mut storage);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 4, 0);
    var result = 1;
    {
        const bytes = std.mem.slice_mut(&mut buffer);
        unsafe { std.mem.raw_write(std.mem.raw_slice_mut(&bytes), 0, 42); }
        if bytes[0] == 42 { result = 42; }
    }
    std.mem.release(move buffer);
    std.mem.end(move allocator);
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
    let setup = "var storage: [u8; 8] = [0; 8]; var allocator = std.mem.fixed(&mut storage); var buffer = std.mem.allocate_or_panic(&mut allocator, 4, 0); const output = std.mem.slice_mut(&mut buffer);";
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
            "fn main() -> i32 {{ {setup} {body} std.mem.release(move buffer); std.mem.end(move allocator); return 0; }}"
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
            "const bytes = std.mem.slice(&buffer); std.mem.release(move buffer); const x = bytes[0];",
            "live borrow",
        ),
        (
            "std.mem.end(move allocator); std.mem.release(move buffer);",
            "live borrow",
        ),
        (
            "const duplicate = buffer; std.mem.release(move duplicate); std.mem.release(move buffer);",
            "explicit move",
        ),
        (
            "const bytes = std.mem.slice(&buffer); bytes[0] = 2; std.mem.release(move buffer);",
            "shared reference",
        ),
        (
            "const raw = std.mem.raw(&mut buffer); const x = std.mem.raw_read(raw, 0); std.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const raw = std.mem.raw(&mut buffer); std.mem.raw_write(raw, 0, 42); std.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const bytes = std.mem.slice(&buffer); const raw = std.mem.raw_slice(bytes); std.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const bytes = std.mem.slice_mut(&mut buffer); const raw = std.mem.raw_slice_mut(&bytes); std.mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const bytes = std.mem.slice_mut(&mut buffer); const other = bytes; std.mem.release(move buffer);",
            "explicit move",
        ),
        (
            "const raw = std.mem.raw(&mut buffer); storage[0] = 2; std.mem.release(move buffer);",
            "live borrow",
        ),
        (
            "const other = std.mem.allocate_or_panic(&mut allocator, 1, 0); std.mem.release(move other); std.mem.release(move buffer);",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new("zeo-memory");
        let source = format!(
            "fn main() -> i32 {{ var storage: [u8; 8] = [0; 8]; var allocator = std.mem.fixed(&mut storage); var buffer = std.mem.allocate_or_panic(&mut allocator, 4, 0); {body} std.mem.end(move allocator); return 0; }}"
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
            "struct Inner { buffer: Buffer } struct Outer { inner: Inner } fn escape<'a>(input: &'a mut i32) -> Buffer<'a> { var storage: [u8; 8] = [0; 8]; var allocator = std.mem.fixed(&mut storage); const outer = Outer { inner: Inner { buffer: std.mem.allocate_or_panic(&mut allocator, 4, 0) } }; const b = move outer.inner.buffer; std.mem.end(move allocator); return move b; }",
            "live borrow",
        ),
        (
            "fn replace(p: &mut Slice, source: Slice) -> void { *p = source; }",
            "borrowed assignment requires a plain value",
        ),
        (
            "fn replace<'a>(one: Slice<'a>) -> Slice<'a> { var bytes: [u8; 4] = [0; 4]; var buffer = std.mem.fixed(&mut bytes); var allocated = std.mem.allocate_or_panic(&mut buffer, 2, 0); const local = std.mem.slice(&allocated); var value = one; value = local; std.mem.release(move allocated); std.mem.end(move buffer); return value; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a mut i32) -> Buffer<'a> { var bytes: [u8; 8] = [0; 8]; var allocator = std.mem.fixed(&mut bytes); return std.mem.allocate_or_panic(&mut allocator, 4, 0); }",
            "input lifetime relationships",
        ),
        (
            "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = std.mem.fixed(&mut bytes); const raw = std.mem.allocate_uninit_or_panic(&mut allocator, 4); const buffer = std.mem.assume_init(move raw); std.mem.release(move buffer); std.mem.end(move allocator); }",
            "unsafe block",
        ),
        (
            "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = std.mem.fixed(&mut bytes); var raw = std.mem.allocate_uninit_or_panic(&mut allocator, 4); const bytes = std.mem.slice(&raw); std.mem.release(move raw); std.mem.end(move allocator); }",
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
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    if fail {
        const impossible = std.mem.allocate_or_panic(&mut allocator, 9, 0);
        std.mem.release(move impossible);
        return 1;
    }
    const buffer = std.mem.allocate_or_panic(&mut allocator, 2, 21);
    defer std.mem.release(move buffer);
    const bytes = std.mem.slice(&buffer);
    return std.num.assert_exact(i32, bytes[index]) + 21;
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
        common::write_source(&driver, format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 3) return 1; return {symbol}((uintptr_t)strtoul(argv[1], 0, 10), argv[2][0] == '1'); }}")).unwrap();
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
    match std.text.validate(&input) {
        Result.Ok(value) => {
            const tail = std.mem.subslice(std.text.bytes(value), 1, 2);
            match std.text.validate(tail) {
                Result.Ok(valid) => {
                    const bytes = std.text.bytes(valid);
                    if std.text.len(valid) != 2 || bytes[0] != 195 { return 1; }
                }
                Result.Err(error) => { return 2; }
            }
            const continuation = std.mem.subslice(std.text.bytes(value), 2, 1);
            match std.text.validate(continuation) {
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
    match std.text.validate(&input) {
        Result.Ok(value) => {
            const outside = std.mem.subslice(std.text.bytes(value), 2, 1);
            return std.num.assert_exact(i32, std.mem.len(outside));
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
    var allocator = std.mem.fixed(&mut storage);
    const buffer = std.mem.allocate_or_panic(&mut allocator, 2, 65);
    const part = std.mem.subslice(std.mem.slice(&buffer), 0, 1);
    std.mem.release(move buffer);
    const result = std.num.assert_exact(i32, part[0]);
    std.mem.end(move allocator);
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
    const empty2 = std.mem.subslice(a, 5, 0);

    if !std.mem.slices_equal(a, b) { return 1; }
    if std.mem.slices_equal(a, c) { return 2; }
    if std.mem.slices_equal(a, d) { return 3; }
    if !std.mem.slices_equal(empty1, empty2) { return 4; }
    if std.mem.slices_equal(empty1, d) { return 5; }
    if !std.mem.slices_equal(std.mem.subslice(a, 1, 3), std.mem.subslice(b, 1, 3)) { return 6; }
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
        "use std;\n",
        include_str!("../../fixtures/byte_search.zeo"),
        "fn main() -> i32 { return probe_bytes(97); }"
    ));
}

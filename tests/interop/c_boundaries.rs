use crate::common::{self, Workspace};
use crate::{InteropExt, success};
use std::fmt::Write as _;
use std::process::Command;

#[test]
fn imports_selected_c_header_declarations() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    common::write_source(
        work.0.join("package.toml"),
        "manifest-version = 1\nnative-sources = ['src/native/math.c']\n[package]\nname = 'c-app'\nversion = '0.1.0'\nsource-root = 'src'\n[c]\ninclude-dirs = ['src/native']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    ).unwrap();
    common::write_source(work.0.join("src/native/math.h"), "#include <stdint.h>\n#include <stddef.h>\n#define C_OFFSET 2\nenum { C_BONUS = 1 };\nuint32_t answer(size_t length, uint32_t seed);\nint inspect(const void *data);\n").unwrap();
    common::write_source(work.0.join("src/native/math.c"), "#include \"math.h\"\nuint32_t answer(size_t length, uint32_t seed) { return (uint32_t)length + seed + C_OFFSET + C_BONUS; }\nint inspect(const void *data) { return data != 0; }\n").unwrap();
    let zeo = work.0.join("src/app/main.zeo");
    common::write_source(&zeo, "c import math from \"math.h\" { answer as add; C_BONUS; macro C_OFFSET; inspect; }\nfn main() -> i32 { if math.C_BONUS != 1 || math.C_OFFSET != 2 { return 1; } unsafe { if math.add(39, 0) != 42 { return 2; } } return 0; }\n").unwrap();
    let check = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
        assert!(!check.status.success());
        return;
    }
    success(&check);
    let executable = work
        .0
        .join(format!("c-package{}", std::env::consts::EXE_SUFFIX));
    let build = common::zeo_bin()
        .arg("build")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    success(&build);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));

    let manifest = work.0.join("package.toml");
    let original_manifest = std::fs::read_to_string(&manifest).unwrap();
    common::write_source(
        &manifest,
        original_manifest.replace("native-sources = ['src/native/math.c']\n", ""),
    )
    .unwrap();
    let missing_native = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!missing_native.status.success());
    let report = String::from_utf8_lossy(&missing_native.stderr);
    assert!(report.contains("unresolved C symbol 'answer'"), "{report}");
    assert!(report.contains("main.zeo:1:"), "{report}");
    common::write_source(&manifest, original_manifest).unwrap();

    common::write_source(
        &zeo,
        "c import math from \"math.h\" { answer; }\nfn main() -> i32 { _ = math.answer(1, 0); return 0; }\n",
    )
    .unwrap();
    let safe_call = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!safe_call.status.success());
    assert!(String::from_utf8_lossy(&safe_call.stderr).contains("unsafe"));

    common::write_source(
        &zeo,
        "c import math from \"math.h\" { answr; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let missing = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("selection 'answr'"));
    common::write_source(
        work.0.join("src/native/math.h"),
        "struct Pair { int first; int second; };\nstruct Pair unsupported(void);\n",
    )
    .unwrap();
    common::write_source(
        &zeo,
        "c import math from \"math.h\" { unsupported; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let unsupported = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("unsupported C type"));
}

#[test]
fn builds_and_reuses_a_generic_wrapper_around_platform_c() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("input.zeo");
    common::write_source(
        &source,
        r"
extern C fn abs(value: i32) -> i32;
fn identity<T>(value: T) -> T { return move value; }
fn absolute(value: i32) -> i32 {
    if value == -2147483648 { return 0; }
    // C abs accepts every i32 except its minimum on the validated hosts.
    unsafe { return abs(value); }
}
fn main() -> i32 { return identity::<i32>(absolute(-42)); }
",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for _ in 0..2 {
        success(
            &common::zeo_bin()
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap(),
        );
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }
}

#[test]
fn calls_c_with_checked_wrapper_records_packed_values_and_callback() {
    let work = Workspace::new("zeo-interop");
    success(&work.emit(
        r"
repr(C) struct Pair { pub first: u8, pub second: i32 }
repr(C, packed) struct Packet { pub tag: u8, pub value: i32 }
repr(C, align(16)) struct Aligned { pub value: i32 }
extern C fn foreign_pair(pair: Pair) -> Pair;
extern C fn foreign_packet(packet: Packet) -> Packet;
extern C fn foreign_callback(callback: Callback<i32, i32>, value: i32) -> i32;
extern C fn foreign_pointer_callback(callback: Callback<RawPointer, RawPointer>, value: RawPointer) -> i32;
extern C fn foreign_write(bytes: RawPointer, count: usize) -> void;
export C fn callback_increment(value: i32) -> i32 { return value + 1; }
export C fn callback_echo(value: RawPointer) -> RawPointer { return value; }
export C fn layout_pair(value: Pair) -> Pair { return value; }
export C fn layout_packet(value: Packet) -> Packet { return value; }
export C fn layout_aligned(value: Aligned) -> Aligned { return value; }
fn fill(buffer: &mut Buffer) -> void {
    const view = intrinsic.mem.slice(&*buffer);
    if intrinsic.mem.len(view) == 0 { return; }
    // Contract: C writes exactly one live byte synchronously, without retention.
    unsafe { foreign_write(intrinsic.mem.raw(&mut *buffer), 1); }
}
fn main() -> i32 {
    var storage: [u8; 16] = [0; 16];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 0);
    defer intrinsic.mem.release(move buffer);
    fill(&mut buffer);
    const bytes = intrinsic.mem.slice(&buffer);
    if bytes[0] != 42 { return 1; }
    unsafe {
        if foreign_pointer_callback(intrinsic.ffi.callback(callback_echo), intrinsic.mem.raw(&mut buffer)) != 42 { return 3; }
        const pair = foreign_pair(Pair { first: 2, second: 40 });
        var packets = [Packet { tag: 1, value: 39 }; 2];
        packets[1].value = 40;
        const packet = foreign_packet(packets[1]);
        if pair.second != 42 || packet.value != 41 { return 2; }
        return foreign_callback(intrinsic.ffi.callback(callback_increment), packet.value);
    }
}
",
    ));
    let output = work.0.join("output.c");
    let mut generated = std::fs::read_to_string(&output).unwrap();
    generated.push_str("\n#include <stddef.h>\n");
    for (function, size, alignment, offset) in [
        ("layout_pair", 8, 4, Some(4)),
        ("layout_packet", 5, 1, Some(1)),
        ("layout_aligned", 16, 16, None),
    ] {
        let signature = generated
            .lines()
            .find(|line| line.contains(&format!(" {function}(")))
            .unwrap();
        let ty = signature
            .split_whitespace()
            .find(|word| word.starts_with("zeo_type_"))
            .unwrap()
            .to_owned();
        let _ = writeln!(
            generated,
            "\n_Static_assert(sizeof({ty}) == {size}, \"size\");\n_Static_assert(_Alignof({ty}) == {alignment}, \"alignment\");"
        );
        if let Some(offset) = offset {
            let field = if function == "layout_pair" {
                "second"
            } else {
                "value"
            };
            let _ = writeln!(
                generated,
                "_Static_assert(offsetof({ty}, {field}) == {offset}, \"offset\");"
            );
        }
    }
    common::write_source(&output, generated).unwrap();
    let foreign = work.0.join("foreign.c");
    common::write_source(
        &foreign,
        r#"
#include <stdint.h>
#include <stddef.h>
typedef struct { uint8_t first; int32_t second; } Pair;
#pragma pack(push, 1)
typedef struct { uint8_t tag; int32_t value; } Packet;
#pragma pack(pop)
Pair foreign_pair(Pair p) { p.second += p.first; return p; }
Packet foreign_packet(Packet p) { p.value += p.tag; return p; }
int32_t foreign_callback(int32_t (*callback)(int32_t), int32_t value) { return callback(value); }
int32_t foreign_pointer_callback(void *(*callback)(void *), void *value) { return callback(value) == value ? 42 : 0; }
void foreign_write(uint8_t *bytes, uintptr_t count) { if (count == 1) bytes[0] = 42; }
_Static_assert(sizeof(Pair) == 8 && offsetof(Pair, second) == 4, "C pair ABI");
_Static_assert(sizeof(Packet) == 5 && offsetof(Packet, value) == 1, "C packet ABI");
"#,
    )
    .unwrap();
    for optimized in [false, true] {
        let executable = work.native(&[&output, &foreign], optimized);
        assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    }
}

#[test]
fn rejects_invalid_c_boundaries_and_packed_references() {
    for (source, message) in [
        (
            "export C fn cb(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = 1; const f = intrinsic.ffi.callback(cb); return 0; }",
            "unshadowed export C",
        ),
        (
            "extern C fn abs(value: i32) -> i32; fn main() -> i32 { return abs(-1); }",
            "reviewed C safety contract",
        ),
        (
            "extern C fn bad(value: i7) -> i32; fn main() -> i32 { return 0; }",
            "ABI scalars",
        ),
        (
            "struct Native { x: i32 } extern C fn bad(value: Native) -> i32; fn main() -> i32 { return 0; }",
            "repr(C)",
        ),
        (
            "extern C fn bad(value: &i32) -> i32; fn main() -> i32 { return 0; }",
            "ABI scalars",
        ),
        (
            "extern C fn bad<T>(value: T) -> i32; fn main() -> i32 { return 0; }",
            "generic parameters",
        ),
        (
            "extern C fn bad() -> i32 { return 1; } fn main() -> i32 { return 0; }",
            "without a body",
        ),
        (
            "repr(C, align(3)) struct Bad { x: i32 } fn main() -> i32 { return 0; }",
            "power of two",
        ),
        (
            "repr(C) struct Bad { x: i7 } fn main() -> i32 { return 0; }",
            "C-compatible fields",
        ),
        (
            "repr(C, packed) struct P { pub x: i32 } fn main() -> i32 { const p = P { x: 1 }; const r = &p.x; return *r; }",
            "cannot form aligned references",
        ),
        (
            "fn ordinary(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = intrinsic.ffi.callback(ordinary); return 0; }",
            "export C function",
        ),
        (
            "extern C fn bad(cb: Callback<Buffer, i32>) -> i32; fn main() -> i32 { return 0; }",
            "scalar or RawPointer parameters",
        ),
        (
            "extern C fn foreign() -> i32; fn main() -> i32 { unsafe { return intrinsic.comptime.eval(foreign()); } }",
            "foreign calls are unavailable",
        ),
        ("extern C fn main() -> i32;", "reserved"),
    ] {
        let work = Workspace::new("zeo-interop");
        let output = work.emit(source);
        assert!(!output.status.success(), "accepted: {source}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "expected {message}: {error}");
        assert!(!work.0.join("output.c").exists());
    }
}

#[test]
fn supports_repr_transparent_c_abi_and_rejects_invalid_layouts() {
    let work = Workspace::new("zeo-interop");
    success(&work.emit(
        r"
repr(transparent) struct Port(pub u16);
repr(transparent) struct NamedPort { pub raw: u16 }
repr(transparent) struct OuterPort(pub Port);
static DEFAULT_PORT: Port = Port(80);
extern C fn c_bump_port(p: Port) -> OuterPort;
extern C fn c_swap_ports(a: RawPtr<Port>, b: RawPtr<NamedPort>) -> void;
extern C fn c_apply_cb(cb: Callback<Port, Port>, p: Port) -> Port;
export C fn bump_port_cb(p: Port) -> Port { return Port(p.0 + 1); }
fn main() -> i32 {
    var storage: [u8; 32] = [0; 32];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0);
    defer intrinsic.mem.release(move buffer);
    const base_raw = intrinsic.mem.raw(&mut buffer);
    const a: Port = DEFAULT_PORT;
    unsafe {
        const bumped: OuterPort = c_bump_port(a);
        const base_addr = intrinsic.mem.raw_addr(base_raw);
        const rem = base_addr % 4;
        var aligned: usize = base_addr;
        if rem != 0 {
            aligned = base_addr + (4 - rem);
        }
        const pa = intrinsic.mem.raw_ptr_from_addr(Port, aligned);
        const pb = intrinsic.mem.raw_ptr_from_addr(NamedPort, aligned + 4);
        intrinsic.mem.raw_ptr_write(pa, a);
        intrinsic.mem.raw_ptr_write(pb, NamedPort { raw: 400 });
        c_swap_ports(pa, pb);
        const swapped_a = intrinsic.mem.raw_ptr_read(pa);
        const swapped_b = intrinsic.mem.raw_ptr_read(pb);
        const cb_res = c_apply_cb(intrinsic.ffi.callback(bump_port_cb), swapped_a);
        if bumped.0.0 != 82 || swapped_a.0 != 400 || swapped_b.raw != 80 || cb_res.0 != 401 {
            return 1;
        }
    }
    return 42;
}
",
    ));
    let output = work.0.join("output.c");
    let generated = std::fs::read_to_string(&output).unwrap();
    assert!(
        generated.contains("typedef uint16_t zeo_type_"),
        "expected typedef uint16_t in generated C:\n{generated}"
    );
    let foreign = work.0.join("foreign_transparent.c");
    common::write_source(
        &foreign,
        r"
#include <stdint.h>
uint16_t c_bump_port(uint16_t p) { return (uint16_t)(p + 2); }
void c_swap_ports(uint16_t *a, uint16_t *b) { uint16_t tmp = *a; *a = *b; *b = tmp; }
uint16_t c_apply_cb(uint16_t (*cb)(uint16_t), uint16_t p) { return cb(p); }
",
    )
    .unwrap();
    for optimized in [false, true] {
        let executable = work.native(&[&output, &foreign], optimized);
        assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    }

    for (source, expected) in [
        (
            "repr(transparent) struct Empty(); fn main() -> i32 { return 0; }",
            "exactly one field",
        ),
        (
            "repr(transparent) struct Two(pub u16, pub u16); fn main() -> i32 { return 0; }",
            "exactly one field",
        ),
        (
            "repr(transparent, packed) struct Bad(pub u16); fn main() -> i32 { return 0; }",
            "cannot be combined",
        ),
        (
            "repr(transparent) enum Kind { A, B } fn main() -> i32 { return 0; }",
            "requires a struct",
        ),
        (
            "repr(transparent) resource struct Fd(pub i32); extern C fn bad(fd: Fd) -> i32; fn main() -> i32 { return 0; }",
            "ABI scalars",
        ),
    ] {
        let trial = Workspace::new("zeo-interop");
        let output = trial.emit(source);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected '{expected}' for:\n{source}\ngot:\n{error}"
        );
    }
}

#[test]
fn retains_callback_storage_until_close() {
    let work = Workspace::new("zeo-retained-callback");
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/retained_callback");
    for relative in [
        "package.toml",
        "src/app/main.zeo",
        "src/request/api.zeo",
        "src/native/queue.c",
    ] {
        let path = work.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(fixture.join(relative), path).unwrap();
    }
    let manifest = work.0.join("package.toml");
    let executable = work
        .0
        .join(format!("request{}", std::env::consts::EXE_SUFFIX));
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));

    for before_release in [
        "",
        "request.cancel(&mut active);",
        "_ = request.turn(&mut active);",
    ] {
        let bad = format!(
            r"
use intrinsic;
use request;
fn main() -> i32 {{
    var backing: [u8; 1] = [0];
    var alloc = intrinsic.mem.fixed(&mut backing);
    var buffer = intrinsic.mem.allocate_or_panic(&mut alloc, 1, 0);
    match request.start(intrinsic.mem.slice_mut(&mut buffer)) {{
        Option.None => {{ intrinsic.mem.release(move buffer); }}
        Option.Some(pending) => {{
            var active = move pending;
            {before_release}
            intrinsic.mem.release(move buffer);
            request.finish(move active);
        }}
    }}
    intrinsic.mem.end(move alloc);
    return 0;
}}"
        );
        common::write_source(work.0.join("src/app/main.zeo"), bad).unwrap();
        let result = common::zeo_bin()
            .arg("check")
            .arg(&manifest)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains("borrow"),
            "{before_release}: {error}"
        );
    }
}

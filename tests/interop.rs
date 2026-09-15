use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo interop {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn emit(&self, source: &str) -> Output {
        let input = self.0.join("input.zeo");
        std::fs::write(&input, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(input)
            .arg("-o")
            .arg(self.0.join("output.c"))
            .output()
            .unwrap()
    }

    fn native(&self, sources: &[&Path], optimized: bool) -> PathBuf {
        let compiler = std::env::var_os("CC")
            .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
        let msvc = matches!(
            Path::new(&compiler)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase()
                .as_str(),
            "cl" | "clang-cl"
        );
        let executable = self.0.join(if cfg!(windows) {
            "fixture.exe"
        } else {
            "fixture"
        });
        let mut command = Command::new(compiler);
        command.current_dir(&self.0);
        if msvc {
            command
                .args([
                    "/nologo",
                    "/std:c11",
                    "/TC",
                    if optimized { "/O2" } else { "/Od" },
                ])
                .arg(format!("/Fe{}", executable.display()));
        } else {
            command
                .args([
                    "-std=c11",
                    "-pedantic-errors",
                    if optimized { "-O2" } else { "-O0" },
                ])
                .arg("-o")
                .arg(&executable);
        }
        command.args(sources);
        success(&command.output().unwrap());
        executable
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn builds_and_reuses_a_generic_wrapper_around_platform_c() {
    let work = Workspace::new();
    let source = work.0.join("input.zeo");
    std::fs::write(
        &source,
        r#"
extern C fn abs(value: i32) -> i32;
fn identity<T>(value: T) -> T { return move value; }
fn absolute(value: i32) -> i32 {
    if value == -2147483648 { return 0; }
    // C abs accepts every i32 except its minimum on the validated hosts.
    unsafe { return abs(value); }
}
fn main() -> i32 { return identity::<i32>(absolute(-42)); }
"#,
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for _ in 0..2 {
        success(
            &Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    success(&work.emit(
        r#"
repr(C) struct Pair { pub first: u8, pub second: i32 }
repr(C, packed) struct Packet { pub tag: u8, pub value: i32 }
repr(C, align(16)) struct Aligned { pub value: i32 }
extern C fn foreign_pair(pair: Pair) -> Pair;
extern C fn foreign_packet(packet: Packet) -> Packet;
extern C fn foreign_callback(callback: Callback<i32, i32>, value: i32) -> i32;
extern C fn foreign_write(bytes: RawPointer, count: usize) -> void;
export C fn callback_increment(value: i32) -> i32 { return value + 1; }
export C fn layout_pair(value: Pair) -> Pair { return value; }
export C fn layout_packet(value: Packet) -> Packet { return value; }
export C fn layout_aligned(value: Aligned) -> Aligned { return value; }
fn fill(buffer: &mut Buffer) -> void {
    const view = mem.slice(&*buffer);
    if mem.len(view) == 0 { return; }
    // Contract: C writes exactly one live byte synchronously, without retention.
    unsafe { foreign_write(mem.raw(&mut *buffer), 1); }
}
fn main() -> i32 {
    var storage: [u8; 16] = [0; 16];
    var allocator = mem.fixed(&mut storage);
    defer mem.end(move allocator);
    var buffer = mem.allocate_or_panic(&mut allocator, 1, 0);
    defer mem.release(move buffer);
    fill(&mut buffer);
    const bytes = mem.slice(&buffer);
    if bytes[0] != 42 { return 1; }
    unsafe {
        const pair = foreign_pair(new Pair { first: 2, second: 40 });
        var packets = [new Packet { tag: 1, value: 39 }; 2];
        packets[1].value = 40;
        const packet = foreign_packet(packets[1]);
        if pair.second != 42 || packet.value != 41 { return 2; }
        return foreign_callback(ffi.callback(callback_increment), packet.value);
    }
}
"#,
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
        let ty = signature.split_whitespace().next().unwrap().to_owned();
        generated.push_str(&format!("\n_Static_assert(sizeof({ty}) == {size}, \"size\");\n_Static_assert(_Alignof({ty}) == {alignment}, \"alignment\");\n"));
        if let Some(offset) = offset {
            let field = if function == "layout_pair" {
                "second"
            } else {
                "value"
            };
            generated.push_str(&format!(
                "_Static_assert(offsetof({ty}, {field}) == {offset}, \"offset\");\n"
            ));
        }
    }
    std::fs::write(&output, generated).unwrap();
    let foreign = work.0.join("foreign.c");
    std::fs::write(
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
            "export C fn cb(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = 1; const f = ffi.callback(cb); return 0; }",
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
            "repr(C, packed) struct P { pub x: i32 } fn main() -> i32 { const p = new P { x: 1 }; const r = &p.x; return *r; }",
            "cannot form aligned references",
        ),
        (
            "fn ordinary(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = ffi.callback(ordinary); return 0; }",
            "export C function",
        ),
        (
            "extern C fn bad(cb: Callback<RawPointer, i32>) -> i32; fn main() -> i32 { return 0; }",
            "scalar parameters",
        ),
        (
            "extern C fn foreign() -> i32; fn main() -> i32 { unsafe { return comptime.eval(foreign()); } }",
            "foreign calls are unavailable",
        ),
        ("extern C fn main() -> i32;", "reserved"),
    ] {
        let work = Workspace::new();
        let output = work.emit(source);
        assert!(!output.status.success(), "accepted: {source}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "expected {message}: {error}");
        assert!(!work.0.join("output.c").exists());
    }
}

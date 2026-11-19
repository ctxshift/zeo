use crate::MemoryExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn hosted_heap_supports_multiple_owned_buffers_and_resize() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        "fn main() -> i32 { var heap = std.mem.heap(); var first = std.mem.allocate_heap_or_panic(&heap, 2, 7); var second = std.mem.allocate_heap_or_panic(&heap, 3, 9); match std.mem.resize(&mut first, 5, 4) { Result.Ok => {} Result.Err(error) => { std.mem.release(move first); std.mem.release(move second); std.mem.end(move heap); return 1; } } const left = std.mem.slice(&first); const right = std.mem.slice(&second); if std.mem.len(left) != 5 || left[0] != 7 || left[4] != 4 || right[2] != 9 { std.mem.release(move first); std.mem.release(move second); std.mem.end(move heap); return 2; } std.mem.release(move first); std.mem.release(move second); std.mem.end(move heap); return 42; }",
    );
    for profile in ["debug", "shipping"] {
        let executable = workspace
            .0
            .join(format!("program-{profile}{}", std::env::consts::EXE_SUFFIX));
        let output = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .arg("--profile")
            .arg(profile)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{profile}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    }
    let invalid = Workspace::new("zeo-memory").emit("fn main() -> i32 { var heap = std.mem.heap(); var buffer = std.mem.allocate_heap_or_panic(&heap, 2, 0); std.mem.end(move heap); std.mem.release(move buffer); return 0; }");
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("live borrow"));
}

#[test]
fn typed_vector_storage_moves_values_and_grows() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r#"
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var values = try std.storage.heap(i32, &heap, 1);
    defer std.storage.end(move values);
    match std.storage.push(&mut values, 20) {
        Result.Ok => {}
        Result.Err(value) => { return Result.Ok(value); }
    }
    try std.storage.grow(&mut values, 3);
    match std.storage.push(&mut values, 22) {
        Result.Ok => {}
        Result.Err(value) => { return Result.Ok(value); }
    }
    if std.storage.len(&values) != 2 || std.storage.capacity(&values) != 3 { return Result.Ok(1); }
    const value = std.storage.get(&values, 0);
    if *value != 20 { return Result.Ok(2); }
    var answer = 0;
    match std.storage.pop(&mut values) {
        Option.Some(value) => { answer = value; }
        Option.None => { return Result.Ok(4); }
    }
    match std.storage.pop(&mut values) {
        Option.Some(value) => { answer = answer + value; }
        Option.None => { return Result.Ok(5); }
    }
    return Result.Ok(answer);
}

fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 6; } } }
"#);
    let executable = workspace
        .0
        .join(format!("vector{}", std::env::consts::EXE_SUFFIX));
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
fn fixed_typed_storage_returns_failed_push_values() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r#"
fn main() -> i32 {
    var backing = [std.region.storage(i32); 1];
    var values = std.storage.fixed(&mut backing);
    match std.storage.push(&mut values, 20) {
        Result.Ok => {}
        Result.Err(value) => { std.storage.end(move values); return 1; }
    }
    match std.storage.push(&mut values, 22) {
        Result.Ok => { std.storage.end(move values); return 2; }
        Result.Err(value) => {
            match std.storage.pop(&mut values) {
                Option.Some(first) => { std.storage.end(move values); return first + value; }
                Option.None => { std.storage.end(move values); return 3; }
            }
        }
    }
}
"#,
    );
    let executable = workspace
        .0
        .join(format!("fixed-vector{}", std::env::consts::EXE_SUFFIX));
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
fn typed_storage_transfers_resource_owners() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r#"
resource struct Ticket { id: i32 }
fn close(ticket: Ticket) -> i32 {
    const id = ticket.id;
    unsafe { std.ownership.assume_released(move ticket); }
    return id;
}
fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var values = try std.storage.heap(Ticket, &heap, 1);
    defer std.storage.end(move values);
    match std.storage.push(&mut values, new Ticket { id: 20 }) {
        Result.Ok => {}
        Result.Err(ticket) => { return Result.Ok(close(move ticket)); }
    }
    try std.storage.grow(&mut values, 2);
    match std.storage.push(&mut values, new Ticket { id: 22 }) {
        Result.Ok => {}
        Result.Err(ticket) => { return Result.Ok(close(move ticket)); }
    }
    var answer = 0;
    match std.storage.pop(&mut values) {
        Option.Some(ticket) => { answer = close(move ticket); }
        Option.None => { return Result.Ok(1); }
    }
    match std.storage.pop(&mut values) {
        Option.Some(ticket) => { answer = answer + close(move ticket); }
        Option.None => { return Result.Ok(2); }
    }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 3; } } }
"#);
    let executable = workspace
        .0
        .join(format!("owners-vector{}", std::env::consts::EXE_SUFFIX));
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
fn typed_storage_keeps_borrowed_values_live() {
    let workspace = Workspace::new("zeo-memory");
    let output = workspace.emit("fn main() -> i32 { var backing = [std.region.storage(i32); 1]; var values = std.storage.fixed(&mut backing); const borrowed = std.storage.get(&values, 0); std.storage.end(move values); return *borrowed; }");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("live borrow"));
}

#[test]
fn generic_vec_uses_typed_storage() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(include_str!("../../examples/vec_storage.zeo"));
    for profile in ["debug", "shipping"] {
        let executable = workspace
            .0
            .join(format!("vec-{profile}{}", std::env::consts::EXE_SUFFIX));
        let output = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .arg("--profile")
            .arg(profile)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{profile}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    }
}

#[test]
fn allocates_checks_and_releases_caller_backed_bytes() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r#"
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 8] = [0; 8];
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    var buffer = try std.mem.allocate(&mut allocator, 4, 0);
    const bytes = std.mem.slice_mut(&mut buffer);
    bytes[0] = 40;
    bytes[3] = 2;
    const answer = std.num.assert_exact(i32, bytes[0]) + std.num.assert_exact(i32, bytes[3]);
    std.mem.release(move buffer);
    match std.mem.allocate(&mut allocator, 9, 0) {
        Result.Ok(unexpected) => { std.mem.release(move unexpected); return Result.Ok(1); }
        Result.Err(error) => { return Result.Ok(answer); }
    }
}

fn main() -> i32 {
    match work() {
        Result.Ok(value) => { return value; }
        Result.Err(error) => { return 1; }
    }
}
"#,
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
fn returns_allocator_bound_owners_and_initializes_raw_storage() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r#"
fn allocate<'a>(allocator: &'a mut FixedAllocator) -> Result<Buffer<'a>, AllocError> {
    return std.mem.allocate(&mut *allocator, 2, 21);
}

fn read<'a>(buffer: &'a Buffer) -> Slice<'a> { return std.mem.slice(buffer); }
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 4] = [0; 4];
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    const buffer = try allocate(&mut allocator);
    const slice = read(&buffer);
    const answer = std.num.assert_exact(i32, slice[0]) + std.num.assert_exact(i32, slice[1]);
    std.mem.release(move buffer);
    var uninitialized = try std.mem.allocate_uninit(&mut allocator, 2);
    const raw = std.mem.raw(&mut uninitialized);
    unsafe {
        std.mem.raw_write(raw, 0, 40);
        std.mem.raw_write(raw, 1, 2);
        if std.mem.raw_read(raw, 0) != 40 { std.mem.release(move uninitialized); return Result.Ok(1); }
        const initialized = std.mem.assume_init(move uninitialized);
        const bytes = std.mem.slice(&initialized);
        if std.mem.len(bytes) != 2 || bytes[0] + bytes[1] != 42 { std.mem.release(move initialized); return Result.Ok(1); }
        std.mem.release(move initialized);
    }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
"#);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for checks in ["on", "off"] {
        let output = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }
}

#[test]
fn resizes_owned_fixed_buffers_with_preserved_failure_state() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r#"
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 8] = [0; 8];
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    var buffer = try std.mem.allocate(&mut allocator, 3, 65);
    defer std.mem.release(move buffer);
    try std.mem.resize(&mut buffer, 6, 66);
    {
        const view = std.mem.slice(&buffer);
        if std.mem.len(view) != 6 || view[0] != 65 || view[2] != 65 || view[3] != 66 || view[5] != 66 { return Result.Ok(1); }
    }
    try std.mem.resize(&mut buffer, 2, 0);
    try std.mem.resize(&mut buffer, 5, 67);
    match std.mem.resize(&mut buffer, 9, 0) {
        Result.Ok => { return Result.Ok(2); }
        Result.Err(error) => { match error { AllocError.OutOfMemory => {} } }
    }
    const view = std.mem.slice(&buffer);
    if std.mem.len(view) != 5 || view[0] != 65 || view[1] != 65 || view[2] != 67 || view[4] != 67 { return Result.Ok(3); }
    return Result.Ok(42);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 4; } } }
"#);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for checks in ["on", "off"] {
        let output = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }

    let invalid = Workspace::new("zeo-memory").emit("fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = std.mem.fixed(&mut storage); var buffer = std.mem.allocate_or_panic(&mut allocator, 2, 1); const view = std.mem.slice(&buffer); const outcome = std.mem.resize(&mut buffer, 4, 0); const x = view[0]; std.mem.release(move buffer); std.mem.end(move allocator); return 0; }");
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("access conflicts with a live borrow")
    );
}

#[test]
fn typed_vector_storage_clears_plain_values_and_rejects_resources() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r#"
use std;

struct PodPair { x: i32, y: i32 }

fn work() -> Result<i32, AllocError> {
    var b = [std.region.storage(u8); 2];
    var fvec = std.storage.fixed(&mut b);
    defer std.storage.end(move fvec);
    _ = std.storage.push(&mut fvec, 10);
    _ = std.storage.push(&mut fvec, 12);
    std.storage.clear(&mut fvec);
    if std.storage.len(&fvec) != 0 { return Result.Ok(1); }
    _ = std.storage.push(&mut fvec, 20);
    const fval = std.num.assert_exact(i32, *std.storage.get(&fvec, 0));
    std.storage.clear(&mut fvec);

    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var hvec = try std.storage.heap(PodPair, &heap, 2);
    defer std.storage.end(move hvec);
    _ = std.storage.push(&mut hvec, new PodPair { x: 3, y: 4 });
    _ = std.storage.push(&mut hvec, new PodPair { x: 5, y: 6 });
    std.storage.clear(&mut hvec);
    if std.storage.len(&hvec) != 0 { return Result.Ok(2); }
    _ = std.storage.push(&mut hvec, new PodPair { x: 10, y: 12 });
    const hval = std.storage.get(&hvec, 0).x + std.storage.get(&hvec, 0).y;
    std.storage.clear(&mut hvec);
    return Result.Ok(fval + hval);
}

fn main() -> i32 {
    match work() {
        Result.Ok(v) => return v,
        Result.Err(_) => return 99,
    }
}
"#,
    );
    let executable = workspace
        .0
        .join(format!("clear-vector{}", std::env::consts::EXE_SUFFIX));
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
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));

    for (src, expected) in [
        (
            "use std; resource struct R { x: i32 } fn main() -> i32 { var b = [std.region.storage(R); 1]; var v = std.storage.fixed(&mut b); match std.storage.push(&mut v, new R { x: 1 }) { Result.Ok => {} Result.Err(r) => { unsafe { std.ownership.assume_released(move r); } } } std.storage.clear(&mut v); std.storage.end(move v); return 0; }",
            "without owned resources",
        ),
        (
            "use std; fn bad(v: &mut VectorStorage<Result<i32, i32>>) -> void { std.storage.clear(v); } fn main() -> i32 { return 0; }",
            "owner slots require a type without borrowed fields or pending Results",
        ),
        (
            "use std; fn main() -> i32 { var b = [std.region.storage(i32); 1]; var v = std.storage.fixed(&mut b); std.storage.clear(&v); std.storage.end(move v); return 0; }",
            "requires &mut VectorStorage",
        ),
    ] {
        let bad = Workspace::new("zeo-memory").emit(src);
        let stderr = String::from_utf8_lossy(&bad.stderr);
        assert!(
            !bad.status.success() && stderr.contains(expected),
            "expected '{expected}' for:\n{src}\ngot:\n{stderr}"
        );
    }
}

#[test]
fn mem_size_of_and_align_of_report_layout_metrics() {
    let workspace = Workspace::new("zeo-memory");
    let write = |rel: &str, text: &str| {
        let path = workspace.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        common::write_source(path, text).unwrap();
    };
    write(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'layout'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n",
    );
    write(
        "src/sub/entry.zeo",
        "pub repr(C) struct Entry { pub a: u64, pub b: u8 }\n",
    );
    write(
        "src/main.zeo",
        r#"
use std;
use sub;

struct Pair<T> { first: T, tag: u8 }

fn size_align_sum<T>() -> usize {
    return std.mem.size_of(T) + std.mem.align_of(T) + std.mem.size_of(Pair::<T>);
}

fn main() -> i32 {
    const s_u8 = std.mem.size_of(u8);
    const a_u8 = std.mem.align_of(u8);
    const s_u32 = std.mem.size_of(u32);
    const a_u32 = std.mem.align_of(u32);
    const s_u64 = std.mem.size_of(u64);
    const a_u64 = std.mem.align_of(u64);
    if s_u8 != 1 || a_u8 != 1 || s_u32 != 4 || a_u32 != 4 || s_u64 != 8 || a_u64 != 8 {
        return 1;
    }
    const s_entry = std.mem.size_of(sub.Entry);
    const a_entry = std.mem.align_of(sub.Entry);
    if s_entry != 16 || a_entry != 8 {
        return 2;
    }
    const p_size = std.mem.size_of(RawPtr::<u8>);
    const p_align = std.mem.align_of(RawPtr::<u8>);
    if p_size != std.mem.size_of(usize) || p_align == 0 {
        return 3;
    }
    // u64: size=8, align=8, Pair::<u64> size=16 => 32; + (s_entry=16 + a_entry=8 - 14 = 10) => 42
    const g = size_align_sum::<u64>();
    if g != 32 {
        return 4;
    }
    return std.num.assert_exact(i32, g + s_entry + a_entry - 14);
}
"#,
    );
    let executable = workspace
        .0
        .join(format!("layout{}", std::env::consts::EXE_SUFFIX));
    let manifest = workspace.0.join("package.toml");
    let lock = common::zeo_bin()
        .arg("lock")
        .arg(&manifest)
        .output()
        .unwrap();
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let output = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(&executable)
        .arg("--locked")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));

    for (src, expected) in [
        (
            "use std; fn main() -> i32 { return std.num.truncate(i32, std.mem.size_of(void)); }",
            "void",
        ),
        (
            "use std; fn main() -> i32 { return std.num.truncate(i32, std.mem.align_of(void)); }",
            "void",
        ),
        (
            "use std; fn main() -> i32 { return std.num.truncate(i32, std.mem.size_of(1 + 2)); }",
            "requires a type argument",
        ),
    ] {
        let bad = Workspace::new("zeo-memory").emit(src);
        let stderr = String::from_utf8_lossy(&bad.stderr);
        assert!(
            !bad.status.success() && stderr.contains(expected),
            "expected '{expected}' for:\n{src}\ngot:\n{stderr}"
        );
    }
}

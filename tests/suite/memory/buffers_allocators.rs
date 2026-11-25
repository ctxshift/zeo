use super::MemoryExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn mixed_owner_retains_shared_heap_and_exclusive_context() {
    let ws = Workspace::new("zeo-mixed-owner");
    let source = r"
struct Ctx<'a> { storage: Buffer<'a> }
struct Handle<'a> { buf: Buffer<'a>, view: SliceMut<'a> }
fn acquire<'a>(heap: &'a HeapAllocator, ctx: &'a mut Ctx) -> Handle<'a> {
    return Handle {
        buf: intrinsic.mem.allocate_heap_or_panic(heap, 1, 40),
        view: intrinsic.mem.slice_mut(&mut ctx.storage),
    };
}
fn main() -> i32 {
    var bytes: [u8; 8] = [0; 8];
    var fixed = intrinsic.mem.fixed(&mut bytes);
    var ctx = Ctx { storage: intrinsic.mem.allocate_or_panic(&mut fixed, 1, 2) };
    var heap = intrinsic.mem.heap();
    var handle = acquire(&heap, &mut ctx);
    const extra = intrinsic.mem.allocate_heap_or_panic(&heap, 1, 0);
    intrinsic.mem.release(move extra);
    CHECK
    const count = intrinsic.num.assert_exact(i32, handle.view[0]);
    const payload = intrinsic.mem.slice(&handle.buf);
    const value = intrinsic.num.assert_exact(i32, payload[0]);
    intrinsic.mem.release(move handle.buf);
    intrinsic.mem.release(move ctx.storage);
    intrinsic.mem.end(move fixed);
    intrinsic.mem.end(move heap);
    return value + count;
}
";
    let path = ws.source(&source.replace("CHECK", ""));
    let output = ws.build_program(&path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));
    for invalid in [
        "const view = intrinsic.mem.slice(&ctx.storage);",
        "intrinsic.mem.end(move heap);",
    ] {
        let output = ws.emit(&source.replace("CHECK", invalid));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{invalid}");
        assert!(
            stderr.contains("access conflicts with a live borrow"),
            "{invalid}: {stderr}"
        );
    }
}

#[test]
fn hosted_heap_supports_multiple_owned_buffers_and_resize() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        "fn main() -> i32 { var heap = intrinsic.mem.heap(); var first = intrinsic.mem.allocate_heap_or_panic(&heap, 2, 7); var second = intrinsic.mem.allocate_heap_or_panic(&heap, 3, 9); match intrinsic.mem.resize(&mut first, 5, 4) { Result.Ok => {} Result.Err(error) => { intrinsic.mem.release(move first); intrinsic.mem.release(move second); intrinsic.mem.end(move heap); return 1; } } const left = intrinsic.mem.slice(&first); const right = intrinsic.mem.slice(&second); if intrinsic.mem.len(left) != 5 || left[0] != 7 || left[4] != 4 || right[2] != 9 { intrinsic.mem.release(move first); intrinsic.mem.release(move second); intrinsic.mem.end(move heap); return 2; } intrinsic.mem.release(move first); intrinsic.mem.release(move second); intrinsic.mem.end(move heap); return 42; }",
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
    let invalid = Workspace::new("zeo-memory").emit("fn main() -> i32 { var heap = intrinsic.mem.heap(); var buffer = intrinsic.mem.allocate_heap_or_panic(&heap, 2, 0); intrinsic.mem.end(move heap); intrinsic.mem.release(move buffer); return 0; }");
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("live borrow"));
}

#[test]
fn typed_vector_storage_moves_values_and_grows() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r"
fn work() -> Result<i32, AllocError> {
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
    if intrinsic.storage.len(&values) != 2 || intrinsic.storage.capacity(&values) != 3 { return Result.Ok(1); }
    const value = intrinsic.storage.get(&values, 0);
    if *value != 20 { return Result.Ok(2); }
    var answer = 0;
    match intrinsic.storage.pop(&mut values) {
        Option.Some(value) => { answer = value; }
        Option.None => { return Result.Ok(4); }
    }
    match intrinsic.storage.pop(&mut values) {
        Option.Some(value) => { answer = answer + value; }
        Option.None => { return Result.Ok(5); }
    }
    return Result.Ok(answer);
}

fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 6; } } }
");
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
        r"
fn main() -> i32 {
    var backing = [intrinsic.region.storage(i32); 1];
    var values = intrinsic.storage.fixed(&mut backing);
    match intrinsic.storage.push(&mut values, 20) {
        Result.Ok => {}
        Result.Err(value) => { intrinsic.storage.end(move values); return 1; }
    }
    match intrinsic.storage.push(&mut values, 22) {
        Result.Ok => { intrinsic.storage.end(move values); return 2; }
        Result.Err(value) => {
            match intrinsic.storage.pop(&mut values) {
                Option.Some(first) => { intrinsic.storage.end(move values); return first + value; }
                Option.None => { intrinsic.storage.end(move values); return 3; }
            }
        }
    }
}
",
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
    let source = workspace.source(r"
resource struct Ticket { id: i32 }
fn close(ticket: Ticket) -> i32 {
    const id = ticket.id;
    unsafe { intrinsic.ownership.assume_released(move ticket); }
    return id;
}
fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var values = try intrinsic.storage.heap(Ticket, &heap, 1);
    defer intrinsic.storage.end(move values);
    match intrinsic.storage.push(&mut values, Ticket { id: 20 }) {
        Result.Ok => {}
        Result.Err(ticket) => { return Result.Ok(close(move ticket)); }
    }
    try intrinsic.storage.grow(&mut values, 2);
    match intrinsic.storage.push(&mut values, Ticket { id: 22 }) {
        Result.Ok => {}
        Result.Err(ticket) => { return Result.Ok(close(move ticket)); }
    }
    var answer = 0;
    match intrinsic.storage.pop(&mut values) {
        Option.Some(ticket) => { answer = close(move ticket); }
        Option.None => { return Result.Ok(1); }
    }
    match intrinsic.storage.pop(&mut values) {
        Option.Some(ticket) => { answer = answer + close(move ticket); }
        Option.None => { return Result.Ok(2); }
    }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 3; } } }
");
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
    let output = workspace.emit("fn main() -> i32 { var backing = [intrinsic.region.storage(i32); 1]; var values = intrinsic.storage.fixed(&mut backing); const borrowed = intrinsic.storage.get(&values, 0); intrinsic.storage.end(move values); return *borrowed; }");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("live borrow"));
}

#[test]
fn generic_vec_uses_typed_storage() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(include_str!("../../../examples/vec_storage.zeo"));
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
        r"
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = try intrinsic.mem.allocate(&mut allocator, 4, 0);
    const bytes = intrinsic.mem.slice_mut(&mut buffer);
    bytes[0] = 40;
    bytes[3] = 2;
    const answer = intrinsic.num.assert_exact(i32, bytes[0]) + intrinsic.num.assert_exact(i32, bytes[3]);
    intrinsic.mem.release(move buffer);
    match intrinsic.mem.allocate(&mut allocator, 9, 0) {
        Result.Ok(unexpected) => { intrinsic.mem.release(move unexpected); return Result.Ok(1); }
        Result.Err(error) => { return Result.Ok(answer); }
    }
}

fn main() -> i32 {
    match work() {
        Result.Ok(value) => { return value; }
        Result.Err(error) => { return 1; }
    }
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
fn returns_allocator_bound_owners_and_initializes_raw_storage() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r"
fn allocate<'a>(allocator: &'a mut FixedAllocator) -> Result<Buffer<'a>, AllocError> {
    return intrinsic.mem.allocate(&mut *allocator, 2, 21);
}

fn read<'a>(buffer: &'a Buffer) -> Slice<'a> { return intrinsic.mem.slice(buffer); }
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 4] = [0; 4];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    const buffer = try allocate(&mut allocator);
    const slice = read(&buffer);
    const answer = intrinsic.num.assert_exact(i32, slice[0]) + intrinsic.num.assert_exact(i32, slice[1]);
    intrinsic.mem.release(move buffer);
    var uninitialized = try intrinsic.mem.allocate_uninit(&mut allocator, 2);
    const raw = intrinsic.mem.raw(&mut uninitialized);
    unsafe {
        intrinsic.mem.raw_write(raw, 0, 40);
        intrinsic.mem.raw_write(raw, 1, 2);
        if intrinsic.mem.raw_read(raw, 0) != 40 { intrinsic.mem.release(move uninitialized); return Result.Ok(1); }
        const initialized = intrinsic.mem.assume_init(move uninitialized);
        const bytes = intrinsic.mem.slice(&initialized);
        if intrinsic.mem.len(bytes) != 2 || bytes[0] + bytes[1] != 42 { intrinsic.mem.release(move initialized); return Result.Ok(1); }
        intrinsic.mem.release(move initialized);
    }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
");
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
    let source = workspace.source(r"
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 8] = [0; 8];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = try intrinsic.mem.allocate(&mut allocator, 3, 65);
    defer intrinsic.mem.release(move buffer);
    try intrinsic.mem.resize(&mut buffer, 6, 66);
    {
        const view = intrinsic.mem.slice(&buffer);
        if intrinsic.mem.len(view) != 6 || view[0] != 65 || view[2] != 65 || view[3] != 66 || view[5] != 66 { return Result.Ok(1); }
    }
    try intrinsic.mem.resize(&mut buffer, 2, 0);
    try intrinsic.mem.resize(&mut buffer, 5, 67);
    match intrinsic.mem.resize(&mut buffer, 9, 0) {
        Result.Ok => { return Result.Ok(2); }
        Result.Err(error) => { match error { AllocError.OutOfMemory => {} } }
    }
    const view = intrinsic.mem.slice(&buffer);
    if intrinsic.mem.len(view) != 5 || view[0] != 65 || view[1] != 65 || view[2] != 67 || view[4] != 67 { return Result.Ok(3); }
    return Result.Ok(42);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 4; } } }
");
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

    let invalid = Workspace::new("zeo-memory").emit("fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 2, 1); const view = intrinsic.mem.slice(&buffer); const outcome = intrinsic.mem.resize(&mut buffer, 4, 0); const x = view[0]; intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 0; }");
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("access conflicts with a live borrow")
    );
}

#[test]
fn typed_vector_storage_clears_plain_values_and_rejects_resources() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(
        r"
use intrinsic;

struct PodPair { x: i32, y: i32 }

fn work() -> Result<i32, AllocError> {
    var b = [intrinsic.region.storage(u8); 2];
    var fvec = intrinsic.storage.fixed(&mut b);
    defer intrinsic.storage.end(move fvec);
    _ = intrinsic.storage.push(&mut fvec, 10);
    _ = intrinsic.storage.push(&mut fvec, 12);
    intrinsic.storage.clear(&mut fvec);
    if intrinsic.storage.len(&fvec) != 0 { return Result.Ok(1); }
    _ = intrinsic.storage.push(&mut fvec, 20);
    const fval = intrinsic.num.assert_exact(i32, *intrinsic.storage.get(&fvec, 0));
    intrinsic.storage.clear(&mut fvec);

    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var hvec = try intrinsic.storage.heap(PodPair, &heap, 2);
    defer intrinsic.storage.end(move hvec);
    _ = intrinsic.storage.push(&mut hvec, PodPair { x: 3, y: 4 });
    _ = intrinsic.storage.push(&mut hvec, PodPair { x: 5, y: 6 });
    intrinsic.storage.clear(&mut hvec);
    if intrinsic.storage.len(&hvec) != 0 { return Result.Ok(2); }
    _ = intrinsic.storage.push(&mut hvec, PodPair { x: 10, y: 12 });
    const hval = intrinsic.storage.get(&hvec, 0).x + intrinsic.storage.get(&hvec, 0).y;
    intrinsic.storage.clear(&mut hvec);
    return Result.Ok(fval + hval);
}

fn main() -> i32 {
    match work() {
        Result.Ok(v) => return v,
        Result.Err(_) => return 99,
    }
}
",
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
            "use intrinsic; resource struct R { x: i32 } fn main() -> i32 { var b = [intrinsic.region.storage(R); 1]; var v = intrinsic.storage.fixed(&mut b); match intrinsic.storage.push(&mut v, R { x: 1 }) { Result.Ok => {} Result.Err(r) => { unsafe { intrinsic.ownership.assume_released(move r); } } } intrinsic.storage.clear(&mut v); intrinsic.storage.end(move v); return 0; }",
            "without owned resources",
        ),
        (
            "use intrinsic; fn bad(v: &mut VectorStorage<Result<i32, i32>>) -> void { intrinsic.storage.clear(v); } fn main() -> i32 { return 0; }",
            "owner slots require a type without borrowed fields or pending Results",
        ),
        (
            "use intrinsic; fn main() -> i32 { var b = [intrinsic.region.storage(i32); 1]; var v = intrinsic.storage.fixed(&mut b); intrinsic.storage.clear(&v); intrinsic.storage.end(move v); return 0; }",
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
        r"
use intrinsic;
use sub;

struct Pair<T> { first: T, tag: u8 }

fn size_align_sum<T>() -> usize {
    return intrinsic.mem.size_of(T) + intrinsic.mem.align_of(T) + intrinsic.mem.size_of(Pair::<T>);
}

fn main() -> i32 {
    const s_u8 = intrinsic.mem.size_of(u8);
    const a_u8 = intrinsic.mem.align_of(u8);
    const s_u32 = intrinsic.mem.size_of(u32);
    const a_u32 = intrinsic.mem.align_of(u32);
    const s_u64 = intrinsic.mem.size_of(u64);
    const a_u64 = intrinsic.mem.align_of(u64);
    if s_u8 != 1 || a_u8 != 1 || s_u32 != 4 || a_u32 != 4 || s_u64 != 8 || a_u64 != 8 {
        return 1;
    }
    const s_entry = intrinsic.mem.size_of(sub.Entry);
    const a_entry = intrinsic.mem.align_of(sub.Entry);
    if s_entry != 16 || a_entry != 8 {
        return 2;
    }
    const p_size = intrinsic.mem.size_of(RawPtr::<u8>);
    const p_align = intrinsic.mem.align_of(RawPtr::<u8>);
    if p_size != intrinsic.mem.size_of(usize) || p_align == 0 {
        return 3;
    }
    // u64: size=8, align=8, Pair::<u64> size=16 => 32; + (s_entry=16 + a_entry=8 - 14 = 10) => 42
    const g = size_align_sum::<u64>();
    if g != 32 {
        return 4;
    }
    return intrinsic.num.assert_exact(i32, g + s_entry + a_entry - 14);
}
",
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
            "use intrinsic; fn main() -> i32 { return intrinsic.num.truncate(i32, intrinsic.mem.size_of(void)); }",
            "void",
        ),
        (
            "use intrinsic; fn main() -> i32 { return intrinsic.num.truncate(i32, intrinsic.mem.align_of(void)); }",
            "void",
        ),
        (
            "use intrinsic; fn main() -> i32 { return intrinsic.num.truncate(i32, intrinsic.mem.size_of(1 + 2)); }",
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
#[test]
fn helper_returned_buffers_preserve_the_allocator_borrow() {
    let ws = Workspace::new("zeo-returned-buffer");
    let helpers = r"
fn alloc_heap<'a>(heap: &'a HeapAllocator, size: usize) -> Result<Buffer<'a>, AllocError> {
    return intrinsic.mem.allocate_heap(heap, size, 42);
}
fn alloc_fixed<'a>(fixed: &'a mut FixedAllocator, size: usize) -> Result<Buffer<'a>, AllocError> {
    return intrinsic.mem.allocate(move fixed, size, 42);
}
fn map(error: AllocError) -> i32 { return 1; }
fn main() -> i32 {
    match exercise() { Result.Ok(value) => return value, Result.Err(error) => return error, }
}
";
    let shared = r"
fn exercise() -> Result<i32, i32> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    const left = try alloc_heap(&heap, 1).map_err(map);
    defer intrinsic.mem.release(move left);
    const right = try alloc_heap(&heap, 1).map_err(map);
    defer intrinsic.mem.release(move right);
    const a = intrinsic.mem.slice(&left);
    const b = intrinsic.mem.slice(&right);
    return Result.Ok(intrinsic.num.assert_exact(i32, a[0])
        + intrinsic.num.assert_exact(i32, b[0]) - 42);
}
";
    let source = ws.source(&format!("{helpers}{shared}"));
    let output = ws.build_program(&source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(ws.run_exe().code(), Some(42));

    for body in [
        r"
fn exercise() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    errdefer intrinsic.mem.end(move heap);
    const buffer = try alloc_heap(&heap, 1);
    intrinsic.mem.end(move heap);
    intrinsic.mem.release(move buffer);
    return Result.Ok(42);
}
",
        r"
fn exercise() -> Result<i32, i32> {
    var storage: [u8; 8] = [0; 8];
    var fixed = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move fixed);
    const left = try alloc_fixed(&mut fixed, 1).map_err(map);
    defer intrinsic.mem.release(move left);
    const right = try alloc_fixed(&mut fixed, 1).map_err(map);
    defer intrinsic.mem.release(move right);
    return Result.Ok(42);
}
",
        r"
resource struct Owner<'a> { storage: FixedAllocator<'a> }
fn make<'a>(input: &'a mut [u8; 8]) -> Owner<'a> {
    return Owner { storage: intrinsic.mem.fixed(move input) };
}
fn release(owner: Owner) -> void {
    unsafe { intrinsic.ownership.assume_released(move owner); }
}
fn exercise() -> Result<i32, i32> {
    var input: [u8; 8] = [0; 8];
    const owner = make(&mut input);
    const read = input[0];
    release(move owner);
    return Result.Ok(intrinsic.num.assert_exact(i32, read));
}
",
    ] {
        let output = ws.emit(&format!("{helpers}{body}"));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{body}");
        assert!(
            stderr.contains("access conflicts with a live borrow"),
            "{stderr}"
        );
    }
}

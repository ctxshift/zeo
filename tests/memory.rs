use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo memory {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn source(&self, source: &str) -> PathBuf {
        let path = self.0.join("input.zeo");
        std::fs::write(&path, source).unwrap();
        path
    }
    fn compile_driver(
        &self,
        driver: &std::path::Path,
        executable: &std::path::Path,
        optimized: bool,
    ) {
        let compiler = std::env::var_os("CC").unwrap_or_else(|| {
            if cfg!(windows) {
                "cl".into()
            } else {
                "cc".into()
            }
        });
        let stem = std::path::Path::new(&compiler)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        let mut command = Command::new(compiler);
        if matches!(stem.as_str(), "cl" | "clang-cl") {
            command
                .args([
                    "/nologo",
                    "/std:c17",
                    "/TC",
                    if optimized { "/O2" } else { "/Od" },
                ])
                .arg(format!("/Fo{}", self.0.join("driver.obj").display()))
                .arg(format!("/Fe{}", executable.display()))
                .arg(driver);
        } else {
            command
                .args([
                    "-std=c17",
                    "-pedantic-errors",
                    if optimized { "-O2" } else { "-O0" },
                ])
                .arg(driver)
                .arg("-o")
                .arg(executable);
        }
        let compile = command.output().unwrap();
        assert!(
            compile.status.success(),
            "{} {}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        );
    }
    fn emit(&self, source: &str) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(self.source(source))
            .arg("-o")
            .arg(self.0.join("output.c"))
            .output()
            .unwrap()
    }
}

#[test]
fn reborrows_exclusive_slices_for_sequential_helpers() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
fn put(output: &mut SliceMut, index: usize, value: u8) -> void {
    (*output)[index] = value;
}
fn main() -> i32 {
    var storage: [u8; 8] = [0; 8];
    var allocator = mem.fixed(&mut storage);
    var buffer = mem.allocate_or_panic(&mut allocator, 4, 0);
    const output = mem.slice_mut(&mut buffer);
    put(&mut output, 0, 40);
    put(&mut output, 1, 2);
    const result = num.assert_exact(i32, output[0]) + num.assert_exact(i32, output[1]);
    mem.release(move buffer);
    mem.end(move allocator);
    return result;
}
"#,
    );
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let setup = "var storage: [u8; 8] = [0; 8]; var allocator = mem.fixed(&mut storage); var buffer = mem.allocate_or_panic(&mut allocator, 4, 0); const output = mem.slice_mut(&mut buffer);";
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
            "fn main() -> i32 {{ {setup} {body} mem.release(move buffer); mem.end(move allocator); return 0; }}"
        );
        let output = Workspace::new().emit(&source);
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
            "const bytes = mem.slice(&buffer); mem.release(move buffer); const x = bytes[0];",
            "live borrow",
        ),
        (
            "mem.end(move allocator); mem.release(move buffer);",
            "live borrow",
        ),
        (
            "const duplicate = buffer; mem.release(move duplicate); mem.release(move buffer);",
            "explicit move",
        ),
        (
            "const bytes = mem.slice(&buffer); bytes[0] = 2; mem.release(move buffer);",
            "shared reference",
        ),
        (
            "const raw = mem.raw(&mut buffer); const x = mem.raw_read(raw, 0); mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const raw = mem.raw(&mut buffer); mem.raw_write(raw, 0, 42); mem.release(move buffer);",
            "unsafe block",
        ),
        (
            "const bytes = mem.slice_mut(&mut buffer); const other = bytes; mem.release(move buffer);",
            "explicit move",
        ),
        (
            "const raw = mem.raw(&mut buffer); storage[0] = 2; mem.release(move buffer);",
            "live borrow",
        ),
        (
            "const other = mem.allocate_or_panic(&mut allocator, 1, 0); mem.release(move other); mem.release(move buffer);",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new();
        let source = format!(
            "fn main() -> i32 {{ var storage: [u8; 8] = [0; 8]; var allocator = mem.fixed(&mut storage); var buffer = mem.allocate_or_panic(&mut allocator, 4, 0); {body} mem.end(move allocator); return 0; }}"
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
            "struct Inner { buffer: Buffer } struct Outer { inner: Inner } fn escape<'a>(input: &'a mut i32) -> Buffer<'a> { var storage: [u8; 8] = [0; 8]; var allocator = mem.fixed(&mut storage); const outer = new Outer { inner: new Inner { buffer: mem.allocate_or_panic(&mut allocator, 4, 0) } }; const b = move outer.inner.buffer; mem.end(move allocator); return move b; }",
            "live borrow",
        ),
        (
            "fn replace(p: &mut Slice, source: Slice) -> void { *p = source; }",
            "borrowed assignment requires a plain value",
        ),
        (
            "fn replace<'a>(one: Slice<'a>, two: Slice<'a>) -> void { var value = one; value = two; }",
            "capability reassignment",
        ),
        (
            "fn bad<'a>(p: &'a mut i32) -> Buffer<'a> { var bytes: [u8; 8] = [0; 8]; var allocator = mem.fixed(&mut bytes); return mem.allocate_or_panic(&mut allocator, 4, 0); }",
            "input lifetime relationships",
        ),
        (
            "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = mem.fixed(&mut bytes); const raw = mem.allocate_uninit_or_panic(&mut allocator, 4); const buffer = mem.assume_init(move raw); mem.release(move buffer); mem.end(move allocator); }",
            "unsafe block",
        ),
        (
            "fn bad() -> void { var bytes: [u8; 8] = [0; 8]; var allocator = mem.fixed(&mut bytes); var raw = mem.allocate_uninit_or_panic(&mut allocator, 4); const bytes = mem.slice(&raw); mem.release(move raw); mem.end(move allocator); }",
            "expected &Buffer",
        ),
    ] {
        let workspace = Workspace::new();
        let output = workspace.emit(&format!("{source} fn main() -> i32 {{ return 0; }}"));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}, got {error}"
        );
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn hosted_heap_supports_multiple_owned_buffers_and_resize() {
    let workspace = Workspace::new();
    let source = workspace.source(
        "fn main() -> i32 { var heap = mem.heap(); var first = mem.allocate_heap_or_panic(&heap, 2, 7); var second = mem.allocate_heap_or_panic(&heap, 3, 9); match mem.resize(&mut first, 5, 4) { Result.Ok => {} Result.Err(error) => { mem.release(move first); mem.release(move second); mem.end(move heap); return 1; } } const left = mem.slice(&first); const right = mem.slice(&second); if mem.len(left) != 5 || left[0] != 7 || left[4] != 4 || right[2] != 9 { mem.release(move first); mem.release(move second); mem.end(move heap); return 2; } mem.release(move first); mem.release(move second); mem.end(move heap); return 42; }",
    );
    for profile in ["debug", "shipping"] {
        let executable = workspace
            .0
            .join(format!("program-{profile}{}", std::env::consts::EXE_SUFFIX));
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let invalid = Workspace::new().emit("fn main() -> i32 { var heap = mem.heap(); var buffer = mem.allocate_heap_or_panic(&heap, 2, 0); mem.end(move heap); mem.release(move buffer); return 0; }");
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("live borrow"));
}

#[test]
fn typed_vector_storage_moves_values_and_grows() {
    let workspace = Workspace::new();
    let source = workspace.source(r#"
fn work() -> Result<i32, AllocError> {
    var heap = mem.heap();
    defer mem.end(move heap);
    var values = try storage.heap(i32, &heap, 1);
    defer storage.end(move values);
    match storage.push(&mut values, 20) {
        Result.Ok => {}
        Result.Err(value) => { return Result.Ok(value); }
    }
    try storage.grow(&mut values, 3);
    match storage.push(&mut values, 22) {
        Result.Ok => {}
        Result.Err(value) => { return Result.Ok(value); }
    }
    if storage.len(&values) != 2 || storage.capacity(&values) != 3 { return Result.Ok(1); }
    const value = storage.get(&values, 0);
    if *value != 20 { return Result.Ok(2); }
    var answer = 0;
    match storage.pop(&mut values) {
        Option.Some(value) => { answer = value; }
        Option.None => { return Result.Ok(4); }
    }
    match storage.pop(&mut values) {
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
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
fn main() -> i32 {
    var backing = [region.storage(i32); 1];
    var values = storage.fixed(&mut backing);
    match storage.push(&mut values, 20) {
        Result.Ok => {}
        Result.Err(value) => { storage.end(move values); return 1; }
    }
    match storage.push(&mut values, 22) {
        Result.Ok => { storage.end(move values); return 2; }
        Result.Err(value) => {
            match storage.pop(&mut values) {
                Option.Some(first) => { storage.end(move values); return first + value; }
                Option.None => { storage.end(move values); return 3; }
            }
        }
    }
}
"#,
    );
    let executable = workspace
        .0
        .join(format!("fixed-vector{}", std::env::consts::EXE_SUFFIX));
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
    let source = workspace.source(r#"
resource struct Ticket { id: i32 }
fn close(ticket: Ticket) -> i32 {
    const id = ticket.id;
    unsafe { ownership.assume_released(move ticket); }
    return id;
}
fn work() -> Result<i32, AllocError> {
    var heap = mem.heap();
    defer mem.end(move heap);
    var values = try storage.heap(Ticket, &heap, 1);
    defer storage.end(move values);
    match storage.push(&mut values, new Ticket { id: 20 }) {
        Result.Ok => {}
        Result.Err(ticket) => { return Result.Ok(close(move ticket)); }
    }
    try storage.grow(&mut values, 2);
    match storage.push(&mut values, new Ticket { id: 22 }) {
        Result.Ok => {}
        Result.Err(ticket) => { return Result.Ok(close(move ticket)); }
    }
    var answer = 0;
    match storage.pop(&mut values) {
        Option.Some(ticket) => { answer = close(move ticket); }
        Option.None => { return Result.Ok(1); }
    }
    match storage.pop(&mut values) {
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
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
    let output = workspace.emit("fn main() -> i32 { var backing = [region.storage(i32); 1]; var values = storage.fixed(&mut backing); const borrowed = storage.get(&values, 0); storage.end(move values); return *borrowed; }");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("live borrow"));
}

#[test]
fn generic_vec_uses_typed_storage() {
    let workspace = Workspace::new();
    let source = workspace.source(include_str!("../examples/vec_storage.zeo"));
    for profile in ["debug", "shipping"] {
        let executable = workspace
            .0
            .join(format!("vec-{profile}{}", std::env::consts::EXE_SUFFIX));
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
fn allocates_disjoint_region_bytes_and_resets_after_last_use() {
    let workspace = Workspace::new();
    let source = workspace.source(r#"
fn work() -> Result<i32, AllocError> {
    var backing: [u8; 4] = [0; 4];
    var arena = arena.init(&mut backing);
    defer arena.end(move arena);
    var session = arena.begin(&mut arena);
    defer region.end(move session);
    const first = try region.allocate(&session, 2, 0);
    const second = try region.allocate(&session, 2, 0);
    const empty = try region.allocate(&session, 0, 0);
    if mem.len(empty) != 0 { return Result.Ok(1); }
    first[0] = 20;
    second[0] = 22;
    match region.allocate(&session, 1, 0) {
        Result.Ok(unexpected) => { return Result.Ok(1); }
        Result.Err(error) => {}
    }
    const answer = num.assert_exact(i32, first[0]) + num.assert_exact(i32, second[0]);
    region.reset(&mut session);
    const reused = try region.allocate(&session, 4, 7);
    if reused[3] != 7 { return Result.Ok(1); }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
"#);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
fn reserves_places_borrows_and_takes_region_owners() {
    let workspace = Workspace::new();
    let source = workspace.source(r#"
resource struct File { id: i32 }
fn close(file: File) -> i32 { const id = file.id; unsafe { ownership.assume_released(move file); } return id; }
fn work() -> Result<i32, AllocError> {
    var backing = [region.storage(File); 2];
    var arena = arena.owners(&mut backing);
    defer arena.end(move arena);
    var session = arena.begin(&mut arena);
    defer region.end(move session);
    const first_slot = try region.reserve_owner(&session);
    const first = region.place(move first_slot, new File { id: 20 });
    errdefer { close(region.take(move first)); }
    const second_slot = try region.reserve_owner(&session);
    const second = region.place(move second_slot, new File { id: 22 });
    const view = region.borrow(&first);
    if (*view).id != 20 { close(region.take(move first)); close(region.take(move second)); return Result.Ok(1); }
    match region.reserve_owner(&session) {
        Result.Ok(unexpected) => { region.cancel(move unexpected); }
        Result.Err(error) => {}
    }
    const answer = close(region.take(move first)) + close(region.take(move second));
    region.reset(&mut session);
    match region.reserve_owner(&session) { Result.Ok(vacant) => { region.cancel(move vacant); } Result.Err(error) => { return Result.Ok(1); } }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
"#);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
fn rejects_invalid_region_invalidation_and_view_copies() {
    for (body, expected) in [
        (
            "const bytes = try region.allocate(&session, 2, 0); region.reset(&mut session); return Result.Ok(num.assert_exact(i32, bytes[0]));",
            "live borrow",
        ),
        (
            "const bytes = try region.allocate(&session, 2, 0); region.end(move session); const x = bytes[0]; arena.end(move arena); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const bytes = try region.allocate(&session, 2, 0); arena.end(move arena); const x = bytes[0]; region.end(move session); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const bytes = try region.allocate(&session, 2, 0); backing[0] = 1; const x = bytes[0]; region.end(move session); arena.end(move arena); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const other = arena.begin(&mut arena); region.end(move other); region.end(move session); arena.end(move arena); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const result = region.allocate(&session, 2, 0); const duplicate = result;",
            "explicit move",
        ),
        (
            "const bytes = try region.allocate(&session, 2, 0); const duplicate = bytes;",
            "explicit move",
        ),
        (
            "const bytes = try region.allocate(&session, 2, 0); const child = &mut bytes[0]; bytes[0] = 1; const x = *child;",
            "live borrow",
        ),
        (
            "const bytes = try region.allocate(&session, 2, 0); defer { const x = bytes[0]; } region.reset(&mut session);",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new();
        let output = workspace.emit(&format!("fn work() -> Result<i32, AllocError> {{ var backing: [u8; 4] = [0; 4]; var arena = arena.init(&mut backing); errdefer arena.end(move arena); var session = arena.begin(&mut arena); errdefer region.end(move session); {body} }} fn main() -> i32 {{ return 0; }}"));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "{body}: expected {expected}, got {error}"
        );
    }
    let workspace = Workspace::new();
    let output = workspace.emit("fn escape<'a>(input: &'a i32) -> Result<SliceMut<'a>, AllocError> { var backing: [u8; 4] = [0; 4]; var arena = arena.init(&mut backing); var session = arena.begin(&mut arena); defer region.end(move session); defer arena.end(move arena); return region.allocate(&session, 2, 0); } fn main() -> i32 { return 0; }");
    assert!(String::from_utf8_lossy(&output.stderr).contains("input lifetime relationships"));
}

#[test]
fn rejects_region_resource_loss_and_invalid_handle_access() {
    for (body, expected) in [
        (
            "const handle = region.place(move slot, new File { id: 1 }); region.reset(&mut session); close(region.take(move handle));",
            "live borrow",
        ),
        (
            "const handle = region.place(move slot, new File { id: 1 }); region.end(move session); close(region.take(move handle));",
            "live borrow",
        ),
        (
            "const handle = region.place(move slot, new File { id: 1 });",
            "unreleased resource owner",
        ),
        (
            "region.reset(&mut session); region.cancel(move slot);",
            "live borrow",
        ),
        (
            "region.borrow(&slot); region.cancel(move slot);",
            "does not accept",
        ),
        ("region.take(move slot);", "does not accept"),
        (
            "const handle = region.place(move slot, new File { id: 1 }); region.cancel(move handle);",
            "does not accept",
        ),
        (
            "region.cancel(move slot); const handle = region.place(move slot, new File { id: 1 });",
            "moved value",
        ),
        (
            "const handle = region.place(move slot, new File { id: 1 }); const view = region.borrow(&handle); close(region.take(move handle)); const x = (*view).id;",
            "live borrow",
        ),
        (
            "const handle = region.place(move slot, new File { id: 1 }); const copy = handle;",
            "explicit move",
        ),
        (
            "const handle = region.place(move slot, new File { id: 1 }); const copy = backing; close(region.take(move handle));",
            "live borrow",
        ),
        (
            "const handle = region.place(move slot, try open());",
            "resource temporary would be lost",
        ),
    ] {
        let workspace = Workspace::new();
        let source = format!(
            "resource struct File {{ id: i32 }} fn close(file: File) -> void {{ unsafe {{ ownership.assume_released(move file); }} }} fn open() -> Result<File, AllocError> {{ return Result.Err(AllocError.OutOfMemory); }} fn work() -> Result<void, AllocError> {{ var backing = [region.storage(File); 2]; var arena = arena.owners(&mut backing); errdefer arena.end(move arena); var session = arena.begin(&mut arena); errdefer region.end(move session); const slot = try region.reserve_owner(&session); {body} }} fn main() -> i32 {{ return 0; }}"
        );
        let output = workspace.emit(&source);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "{body}: expected {expected}, got {error}"
        );
    }
}

#[test]
fn preserves_failed_collection_insertions_and_partial_owner_construction() {
    let workspace = Workspace::new();
    let source = workspace.source(include_str!("../examples/region_owners.zeo"));
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let generated = workspace.0.join("generated.c");
    let driver = workspace.0.join("driver.c");
    for checks in ["on", "off"] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(&generated)
            .args(["--runtime-checks", checks])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let code = std::fs::read_to_string(&generated).unwrap();
        let prototype = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(bool zeo_v0);"))
            .unwrap();
        let symbol = prototype
            .trim_start_matches("int32_t ")
            .trim_end_matches("(bool zeo_v0);");
        std::fs::write(&driver, format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {symbol}(argv[1][0] == '1'); }}")).unwrap();
        for optimized in [false, true] {
            workspace.compile_driver(&driver, &executable, optimized);
            for fail in ["0", "1"] {
                let run = Command::new(&executable).arg(fail).output().unwrap();
                assert_eq!(
                    run.status.code(),
                    Some(42),
                    "checks={checks}, optimized={optimized}, fail={fail}: {}",
                    String::from_utf8_lossy(&run.stderr)
                );
            }
        }
    }
}

#[test]
fn runs_region_exhaustion_and_reuse_with_runtime_inputs() {
    let workspace = Workspace::new();
    let source = workspace.source(r#"
fn scenario(length: usize) -> i32 {
    var backing: [u8; 4] = [0; 4];
    var arena = arena.init(&mut backing);
    defer arena.end(move arena);
    var session = arena.begin(&mut arena);
    defer region.end(move session);
    match region.allocate(&session, length, 20) {
        Result.Ok(first) => {
            match region.allocate(&session, 2, 22) {
                Result.Ok(second) => {
                    const answer = num.assert_exact(i32, first[0]) + num.assert_exact(i32, second[0]);
                    region.reset(&mut session);
                    match region.allocate(&session, 4, 7) {
                        Result.Ok(reused) => { if reused[3] == 7 { return answer; } return 1; }
                        Result.Err(error) => { return 2; }
                    }
                }
                Result.Err(error) => { return num.assert_exact(i32, first[0]); }
            }
        }
        Result.Err(error) => {
            match region.allocate(&session, 4, 42) {
                Result.Ok(reused) => { return num.assert_exact(i32, reused[3]); }
                Result.Err(error) => { return 3; }
            }
        }
    }
}
fn main() -> i32 { return 0; }
"#);
    let generated = workspace.0.join("generated.c");
    let driver = workspace.0.join("driver.c");
    let executable = workspace
        .0
        .join(format!("driver{}", std::env::consts::EXE_SUFFIX));
    for checks in ["on", "off"] {
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        assert!(
            !code.contains("malloc(") && !code.contains("calloc(") && !code.contains("realloc(")
        );
        let prototype = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(uintptr_t zeo_v0);"))
            .unwrap();
        let symbol = prototype
            .trim_start_matches("int32_t ")
            .trim_end_matches("(uintptr_t zeo_v0);");
        std::fs::write(&driver, format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {symbol}((uintptr_t)strtoul(argv[1], 0, 10)); }}")).unwrap();
        for optimized in [false, true] {
            workspace.compile_driver(&driver, &executable, optimized);
            for (length, expected) in [("2", 42), ("3", 20), ("5", 42)] {
                let run = Command::new(&executable).arg(length).output().unwrap();
                assert_eq!(
                    run.status.code(),
                    Some(expected),
                    "checks={checks}, optimized={optimized}, length={length}: {}",
                    String::from_utf8_lossy(&run.stderr)
                );
            }
        }
    }
}

#[test]
fn checks_runtime_slice_bounds_and_explicit_allocation_panics() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
fn scenario(index: usize, fail: bool) -> i32 {
    var storage: [u8; 4] = [0; 4];
    var allocator = mem.fixed(&mut storage);
    defer mem.end(move allocator);
    if fail {
        const impossible = mem.allocate_or_panic(&mut allocator, 9, 0);
        mem.release(move impossible);
        return 1;
    }
    const buffer = mem.allocate_or_panic(&mut allocator, 2, 21);
    defer mem.release(move buffer);
    const bytes = mem.slice(&buffer);
    return num.assert_exact(i32, bytes[index]) + 21;
}


fn main() -> i32 { return 0; }
"#,
    );
    let generated = workspace.0.join("generated.c");
    let driver = workspace.0.join("driver.c");
    let executable = workspace
        .0
        .join(format!("driver{}", std::env::consts::EXE_SUFFIX));
    for checks in ["on", "off"] {
        let emit = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        std::fs::write(&driver, format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 3) return 1; return {symbol}((uintptr_t)strtoul(argv[1], 0, 10), argv[2][0] == '1'); }}")).unwrap();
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
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
fn main() -> i32 {
    const input: [u8; 3] = [65, 195, 169];
    match text.validate(&input) {
        Result.Ok(value) => {
            const tail = mem.subslice(text.bytes(value), 1, 2);
            match text.validate(tail) {
                Result.Ok(valid) => {
                    const bytes = text.bytes(valid);
                    if text.len(valid) != 2 || bytes[0] != 195 { return 1; }
                }
                Result.Err(error) => { return 2; }
            }
            const continuation = mem.subslice(text.bytes(value), 2, 1);
            match text.validate(continuation) {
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
"#,
    );
    for checks in ["on", "off"] {
        let executable = workspace.0.join(format!("valid-{checks}.exe"));
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        r#"
fn main() -> i32 {
    const input: [u8; 2] = [65, 66];
    match text.validate(&input) {
        Result.Ok(value) => {
            const outside = mem.subslice(text.bytes(value), 2, 1);
            return num.assert_exact(i32, mem.len(outside));
        }
        Result.Err(error) => { return 1; }
    }
}
"#,
    );
    for checks in ["on", "off"] {
        let executable = workspace.0.join(format!("invalid-{checks}.exe"));
        let build = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let output = Workspace::new().emit(
        r#"
fn main() -> i32 {
    var storage: [u8; 2] = [0; 2];
    var allocator = mem.fixed(&mut storage);
    const buffer = mem.allocate_or_panic(&mut allocator, 2, 65);
    const part = mem.subslice(mem.slice(&buffer), 0, 1);
    mem.release(move buffer);
    const result = num.assert_exact(i32, part[0]);
    mem.end(move allocator);
    return result;
}
"#,
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("borrow"));
}

#[test]
fn allocates_checks_and_releases_caller_backed_bytes() {
    let workspace = Workspace::new();
    let source = workspace.source(
        r#"
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 8] = [0; 8];
    var allocator = mem.fixed(&mut storage);
    defer mem.end(move allocator);
    var buffer = try mem.allocate(&mut allocator, 4, 0);
    const bytes = mem.slice_mut(&mut buffer);
    bytes[0] = 40;
    bytes[3] = 2;
    const answer = num.assert_exact(i32, bytes[0]) + num.assert_exact(i32, bytes[3]);
    mem.release(move buffer);
    match mem.allocate(&mut allocator, 9, 0) {
        Result.Ok(unexpected) => { mem.release(move unexpected); return Result.Ok(1); }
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
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
    let source = workspace.source(r#"
fn allocate<'a>(allocator: &'a mut FixedAllocator) -> Result<Buffer<'a>, AllocError> {
    return mem.allocate(&mut *allocator, 2, 21);
}

fn read<'a>(buffer: &'a Buffer) -> Slice<'a> { return mem.slice(buffer); }
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 4] = [0; 4];
    var allocator = mem.fixed(&mut storage);
    defer mem.end(move allocator);
    const buffer = try allocate(&mut allocator);
    const slice = read(&buffer);
    const answer = num.assert_exact(i32, slice[0]) + num.assert_exact(i32, slice[1]);
    mem.release(move buffer);
    var uninitialized = try mem.allocate_uninit(&mut allocator, 2);
    const raw = mem.raw(&mut uninitialized);
    unsafe {
        mem.raw_write(raw, 0, 40);
        mem.raw_write(raw, 1, 2);
        if mem.raw_read(raw, 0) != 40 { mem.release(move uninitialized); return Result.Ok(1); }
        const initialized = mem.assume_init(move uninitialized);
        const bytes = mem.slice(&initialized);
        if mem.len(bytes) != 2 || bytes[0] + bytes[1] != 42 { mem.release(move initialized); return Result.Ok(1); }
        mem.release(move initialized);
    }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
"#);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for checks in ["on", "off"] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
    let source = workspace.source(r#"
fn work() -> Result<i32, AllocError> {
    var storage: [u8; 8] = [0; 8];
    var allocator = mem.fixed(&mut storage);
    defer mem.end(move allocator);
    var buffer = try mem.allocate(&mut allocator, 3, 65);
    defer mem.release(move buffer);
    try mem.resize(&mut buffer, 6, 66);
    {
        const view = mem.slice(&buffer);
        if mem.len(view) != 6 || view[0] != 65 || view[2] != 65 || view[3] != 66 || view[5] != 66 { return Result.Ok(1); }
    }
    try mem.resize(&mut buffer, 2, 0);
    try mem.resize(&mut buffer, 5, 67);
    match mem.resize(&mut buffer, 9, 0) {
        Result.Ok => { return Result.Ok(2); }
        Result.Err(error) => { match error { AllocError.OutOfMemory => {} } }
    }
    const view = mem.slice(&buffer);
    if mem.len(view) != 5 || view[0] != 65 || view[1] != 65 || view[2] != 67 || view[4] != 67 { return Result.Ok(3); }
    return Result.Ok(42);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 4; } } }
"#);
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for checks in ["on", "off"] {
        let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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

    let invalid = Workspace::new().emit("fn main() -> i32 { var storage: [u8; 8] = [0; 8]; var allocator = mem.fixed(&mut storage); var buffer = mem.allocate_or_panic(&mut allocator, 2, 1); const view = mem.slice(&buffer); const outcome = mem.resize(&mut buffer, 4, 0); const x = view[0]; mem.release(move buffer); mem.end(move allocator); return 0; }");
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("access conflicts with a live borrow")
    );
}

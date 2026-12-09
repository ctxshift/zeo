use super::MemoryExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn zero_capacity_arena_produces_a_non_null_empty_slice() {
    Workspace::new("zeo-empty-arena").run_program(
        r"
use intrinsic;
fn main() -> i32 {
    var backing: [u8; 0] = [0; 0];
    var arena = intrinsic.arena.init(&mut backing);
    defer intrinsic.arena.end(move arena);
    var region = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move region);
    match intrinsic.region.allocate(&region, 0, 0) {
        Result.Ok(empty) => {
            if intrinsic.mem.len(empty) != 0 { return 1; }
            unsafe {
                const raw = intrinsic.mem.raw_slice_mut(&empty);
                if intrinsic.mem.raw_is_null(raw) { return 2; }
                intrinsic.mem.raw_copy(raw, intrinsic.mem.raw_null(), 0);
            }
            return 42;
        }
        Result.Err(_) => return 3,
    }
}
",
    );
}

#[test]
fn allocates_disjoint_region_bytes_and_resets_after_last_use() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r"
fn work() -> Result<i32, AllocError> {
    var backing: [u8; 4] = [0; 4];
    var arena = intrinsic.arena.init(&mut backing);
    defer intrinsic.arena.end(move arena);
    var session = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move session);
    const first = try intrinsic.region.allocate(&session, 2, 0);
    const second = try intrinsic.region.allocate(&session, 2, 0);
    const empty = try intrinsic.region.allocate(&session, 0, 0);
    if intrinsic.mem.len(empty) != 0 { return Result.Ok(1); }
    unsafe {
        if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice_mut(&empty)) { return Result.Ok(1); }
    }
    first[0] = 20;
    second[0] = 22;
    match intrinsic.region.allocate(&session, 1, 0) {
        Result.Ok(unexpected) => { return Result.Ok(1); }
        Result.Err(error) => {}
    }
    const answer = intrinsic.num.assert_exact(i32, first[0]) + intrinsic.num.assert_exact(i32, second[0]);
    intrinsic.region.reset(&mut session);
    const reused = try intrinsic.region.allocate(&session, 4, 7);
    if reused[3] != 7 { return Result.Ok(1); }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
");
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
fn reserves_places_borrows_and_takes_region_owners() {
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r"
resource struct File { id: i32 }
fn close(file: File) -> i32 { const id = file.id; unsafe { intrinsic.ownership.assume_released(move file); } return id; }
fn work() -> Result<i32, AllocError> {
    var backing = [intrinsic.region.storage(File); 2];
    var arena = intrinsic.arena.owners(&mut backing);
    defer intrinsic.arena.end(move arena);
    var session = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move session);
    const first_slot = try intrinsic.region.reserve_owner(&session);
    const first = intrinsic.region.place(move first_slot, File { id: 20 });
    errdefer { close(intrinsic.region.take(move first)); }
    const second_slot = try intrinsic.region.reserve_owner(&session);
    const second = intrinsic.region.place(move second_slot, File { id: 22 });
    const view = intrinsic.region.borrow(&first);
    if (*view).id != 20 { close(intrinsic.region.take(move first)); close(intrinsic.region.take(move second)); return Result.Ok(1); }
    match intrinsic.region.reserve_owner(&session) {
        Result.Ok(unexpected) => { intrinsic.region.cancel(move unexpected); }
        Result.Err(error) => {}
    }
    const answer = close(intrinsic.region.take(move first)) + close(intrinsic.region.take(move second));
    intrinsic.region.reset(&mut session);
    match intrinsic.region.reserve_owner(&session) { Result.Ok(vacant) => { intrinsic.region.cancel(move vacant); } Result.Err(error) => { return Result.Ok(1); } }
    return Result.Ok(answer);
}
fn main() -> i32 { match work() { Result.Ok(value) => { return value; } Result.Err(error) => { return 1; } } }
");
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
fn rejects_invalid_region_invalidation_and_view_copies() {
    for (body, expected) in [
        (
            "const bytes = try intrinsic.region.allocate(&session, 2, 0); intrinsic.region.reset(&mut session); return Result.Ok(intrinsic.num.assert_exact(i32, bytes[0]));",
            "live borrow",
        ),
        (
            "const bytes = try intrinsic.region.allocate(&session, 2, 0); intrinsic.region.end(move session); const x = bytes[0]; intrinsic.arena.end(move arena); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const bytes = try intrinsic.region.allocate(&session, 2, 0); intrinsic.arena.end(move arena); const x = bytes[0]; intrinsic.region.end(move session); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const bytes = try intrinsic.region.allocate(&session, 2, 0); backing[0] = 1; const x = bytes[0]; intrinsic.region.end(move session); intrinsic.arena.end(move arena); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const other = intrinsic.arena.begin(&mut arena); intrinsic.region.end(move other); intrinsic.region.end(move session); intrinsic.arena.end(move arena); return Result.Ok(0);",
            "live borrow",
        ),
        (
            "const result = intrinsic.region.allocate(&session, 2, 0); const duplicate = result;",
            "explicit move",
        ),
        (
            "const bytes = try intrinsic.region.allocate(&session, 2, 0); const duplicate = bytes;",
            "explicit move",
        ),
        (
            "const bytes = try intrinsic.region.allocate(&session, 2, 0); const child = &mut bytes[0]; bytes[0] = 1; const x = *child;",
            "live borrow",
        ),
        (
            "const bytes = try intrinsic.region.allocate(&session, 2, 0); defer { const x = bytes[0]; } intrinsic.region.reset(&mut session);",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new("zeo-memory");
        let output = workspace.emit(&format!("fn work() -> Result<i32, AllocError> {{ var backing: [u8; 4] = [0; 4]; var arena = intrinsic.arena.init(&mut backing); errdefer intrinsic.arena.end(move arena); var session = intrinsic.arena.begin(&mut arena); errdefer intrinsic.region.end(move session); {body} }} fn main() -> i32 {{ return 0; }}"));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "{body}: expected {expected}, got {error}"
        );
    }
    let workspace = Workspace::new("zeo-memory");
    let output = workspace.emit("fn escape<'a>(input: &'a i32) -> Result<SliceMut<'a>, AllocError> { var backing: [u8; 4] = [0; 4]; var arena = intrinsic.arena.init(&mut backing); var session = intrinsic.arena.begin(&mut arena); defer intrinsic.region.end(move session); defer intrinsic.arena.end(move arena); return intrinsic.region.allocate(&session, 2, 0); } fn main() -> i32 { return 0; }");
    assert!(String::from_utf8_lossy(&output.stderr).contains("input lifetime relationships"));
}

#[test]
fn rejects_region_resource_loss_and_invalid_handle_access() {
    for (body, expected) in [
        (
            "const handle = intrinsic.region.place(move slot, File { id: 1 }); intrinsic.region.reset(&mut session); close(intrinsic.region.take(move handle));",
            "live borrow",
        ),
        (
            "const handle = intrinsic.region.place(move slot, File { id: 1 }); intrinsic.region.end(move session); close(intrinsic.region.take(move handle));",
            "live borrow",
        ),
        (
            "const handle = intrinsic.region.place(move slot, File { id: 1 });",
            "unreleased resource owner",
        ),
        (
            "intrinsic.region.reset(&mut session); intrinsic.region.cancel(move slot);",
            "live borrow",
        ),
        (
            "intrinsic.region.borrow(&slot); intrinsic.region.cancel(move slot);",
            "does not accept",
        ),
        ("intrinsic.region.take(move slot);", "does not accept"),
        (
            "const handle = intrinsic.region.place(move slot, File { id: 1 }); intrinsic.region.cancel(move handle);",
            "does not accept",
        ),
        (
            "intrinsic.region.cancel(move slot); const handle = intrinsic.region.place(move slot, File { id: 1 });",
            "moved value",
        ),
        (
            "const handle = intrinsic.region.place(move slot, File { id: 1 }); const view = intrinsic.region.borrow(&handle); close(intrinsic.region.take(move handle)); const x = (*view).id;",
            "live borrow",
        ),
        (
            "const handle = intrinsic.region.place(move slot, File { id: 1 }); const copy = handle;",
            "explicit move",
        ),
        (
            "const handle = intrinsic.region.place(move slot, File { id: 1 }); const copy = backing; close(intrinsic.region.take(move handle));",
            "live borrow",
        ),
        (
            "const handle = intrinsic.region.place(move slot, try open());",
            "resource temporary would be lost",
        ),
    ] {
        let workspace = Workspace::new("zeo-memory");
        let source = format!(
            "resource struct File {{ id: i32 }} fn close(file: File) -> void {{ unsafe {{ intrinsic.ownership.assume_released(move file); }} }} fn open() -> Result<File, AllocError> {{ return Result.Err(AllocError.OutOfMemory); }} fn work() -> Result<void, AllocError> {{ var backing = [intrinsic.region.storage(File); 2]; var arena = intrinsic.arena.owners(&mut backing); errdefer intrinsic.arena.end(move arena); var session = intrinsic.arena.begin(&mut arena); errdefer intrinsic.region.end(move session); const slot = try intrinsic.region.reserve_owner(&session); {body} }} fn main() -> i32 {{ return 0; }}"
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
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(include_str!("../../../examples/region_owners.zeo"));
    let executable = workspace
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let generated = workspace.0.join("generated.c");
    let driver = workspace.0.join("driver.c");
    for checks in ["on", "off"] {
        let output = common::zeo_bin()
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
        common::write_source(&driver, format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {symbol}(argv[1][0] == '1'); }}\n")).unwrap();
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
    let workspace = Workspace::new("zeo-memory");
    let source = workspace.source(r"
fn scenario(length: usize) -> i32 {
    var backing: [u8; 4] = [0; 4];
    var arena = intrinsic.arena.init(&mut backing);
    defer intrinsic.arena.end(move arena);
    var session = intrinsic.arena.begin(&mut arena);
    defer intrinsic.region.end(move session);
    match intrinsic.region.allocate(&session, length, 20) {
        Result.Ok(first) => {
            match intrinsic.region.allocate(&session, 2, 22) {
                Result.Ok(second) => {
                    const answer = intrinsic.num.assert_exact(i32, first[0]) + intrinsic.num.assert_exact(i32, second[0]);
                    intrinsic.region.reset(&mut session);
                    match intrinsic.region.allocate(&session, 4, 7) {
                        Result.Ok(reused) => { if reused[3] == 7 { return answer; } return 1; }
                        Result.Err(error) => { return 2; }
                    }
                }
                Result.Err(error) => { return intrinsic.num.assert_exact(i32, first[0]); }
            }
        }
        Result.Err(error) => {
            match intrinsic.region.allocate(&session, 4, 42) {
                Result.Ok(reused) => { return intrinsic.num.assert_exact(i32, reused[3]); }
                Result.Err(error) => { return 3; }
            }
        }
    }
}
fn main() -> i32 { return 0; }
");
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
        common::write_source(&driver, format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {symbol}((uintptr_t)strtoul(argv[1], 0, 10)); }}\n")).unwrap();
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

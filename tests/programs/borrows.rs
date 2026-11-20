use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn shortens_exclusive_borrows_across_fields_loops_and_cleanup() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
fn increment(value: &mut i32) -> void { *value = *value + 1; }
fn shorten<'a, 'b>(value: &'a mut i32) -> &'b mut i32 where 'a: 'b {
    return move value;
}
resource struct Handle { id: i32 }
fn release(handle: Handle) -> void { unsafe { std.ownership.assume_released(move handle); } }
fn main() -> i32 {
    var values = [19, 20];
    const left = &mut values[0];
    const right = &mut values[1];
    const child = shorten(&mut *left);
    increment(&mut *child);
    increment(&mut *left);
    increment(move right);
    var count = 0;
    while count < 2 {
        const item = &mut values[0];
        increment(move item);
        count = count + 1;
    }
    const stop = &values[0];
    while true {
        const saved = *stop;
        values[0] = saved;
        break;
    }
    const handle = new Handle { id: 1 };
    const borrowed = &handle;
    var observed = 0;
    {
        defer { release(move handle); }
        defer { observed = (*borrowed).id; }
    }
    return values[0] + values[1] - observed - 1;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_conflicting_borrows_and_unjustified_lifetimes() {
    for (source, message) in [
        (
            "fn bad() -> i32 { var x = 1; const p = &x; { x = 2; { const p = 0; } } return *p; }",
            "live borrow",
        ),
        (
            "struct P { value: i32, pending: Result<i32, i32> } fn get(p: &P) -> &i32 { return &(*p).value; } fn bad() -> i32 { const p = new P { value: 0, pending: Result.Err(1) }; return move *get(&p); }",
            "unhandled Result",
        ),
        (
            "enum E { A, B } fn change(p: &mut i32) -> bool { *p = 2; return true; } fn bad() -> i32 { var x = 1; const p = &x; match E.B { E.A => {} E.B if change(&mut x) => { return *p; } E.B => {} } return 0; }",
            "live borrow",
        ),
        (
            "struct Inner { x: i32 } struct Outer { dummy: i32, inner: Inner } fn get(p: &mut Outer) -> &mut Inner { return &mut (*p).inner; } fn bad() -> void { var v = new Outer { dummy: 0, inner: new Inner { x: 0 } }; const p = get(&mut v); const a = &mut (*p).x; const b = &mut v.inner.x; *a = 1; *b = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var x = 1; const p = &x; { const p = 0; x = 2; } return *p; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> void { const x = 1; const invalid: &'a i32 = &x; }",
            "declared lifetime relationship",
        ),
        (
            "fn consume(p: &mut i32) -> void { *p = 2; } fn bad() -> void { var x = 1; const p = &mut x; const child = &*p; consume(move p); const y = *child; }",
            "live borrow",
        ),
        (
            "fn bad(p: &mut i32) -> &i32 { defer { *p = 3; } return &*p; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; defer { const y = *p; } { defer { x = 2; } } }",
            "live borrow",
        ),
        (
            "resource struct H { id: i32 } fn bad() -> void { const h = new H { id: 1 }; const p = &h; defer { const y = (*p).id; } defer { std.ownership.leak(move h); } }",
            "live borrow",
        ),
        (
            "fn bad(a: &i32, b: &i32) -> &i32 { return a; }",
            "ambiguous returned borrow",
        ),
        (
            "fn bad<'a>(a: &'a i32) -> &'a i32 { const local = 1; return &local; }",
            "input lifetime relationships",
        ),
        (
            "fn bad<'a, 'b>(a: &'a i32, b: &'b i32) -> &'a i32 { return b; }",
            "input lifetime relationships",
        ),
        (
            "fn bad(a: &'missing i32) -> void {}",
            "undeclared parameter lifetime",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; x = 2; const y = *p; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const y = x; *p = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { const x = 1; const p = &mut x; }",
            "mutable storage",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; *p = 2; }",
            "shared reference",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const child = &mut *p; *p = 2; *child = 3; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &mut x; const q = move p; *p = 2; *q = 3; }",
            "moved value",
        ),
        (
            "fn both(a: &mut i32, b: &i32) -> void {} fn bad() -> void { var x = 1; both(&mut x, &x); }",
            "live borrow",
        ),
        (
            "fn bad(i: usize) -> void { var x = [1, 2]; const p = &mut x[i]; const q = &x[0]; *p = *q; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; defer { const y = *p; } x = 2; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var x = 1; const p = &x; while x < 3 { const y = *p; x = x + 1; } }",
            "live borrow",
        ),
    ] {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{source}\nfn main() -> i32 {{ return 0; }}"));
        let result = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && diagnostic.contains(message),
            "expected {message}: {diagnostic}"
        );
    }
}

#[test]
fn returns_borrows_using_declared_lifetime_relationships() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
fn choose<'a>(left: &'a i32, right: &'a i32, take_left: bool) -> &'a i32 {
    if take_left { return left; }
    return right;
}
fn identity(value: &i32) -> &i32 { return value; }
fn main() -> i32 {
    var left = 41;
    const right = 7;
    const selected = choose(&left, &right, true);
    const value = *identity(selected);
    left = 1;
    return value + left;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn executes_returned_borrows_with_runtime_c_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
fn choose<'a>(a: &'a i32, b: &'a i32, first: bool) -> &'a i32 {
    if first { return a; } return b;
}
fn increment(value: &mut i32) -> void { *value = *value + 1; }
fn scenario(input: i32) -> i32 {
    var left = 40;
    const right = 6;
    const selected = choose(&left, &right, input == 0);
    const answer = *selected;
    increment(&mut left);
    const second = choose(&answer, &left, true);
    return *second + 2;
}
fn main() -> i32 { return 0; }
"#,
    );
    for checks in ["on", "off"] {
        let generated = workspace.0.join("generated.c");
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
        let prototypes: Vec<_> = code
            .lines()
            .filter(|line| {
                line.ends_with(';') && line.contains("zeo_v0") && line.contains("zeo_v2")
            })
            .collect();
        assert_eq!(
            prototypes.len(),
            1,
            "one version of the lifetime-parameterized choose function"
        );
        let prototype = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(int32_t zeo_v0);"))
            .unwrap();
        let scenario = prototype
            .trim_start_matches("int32_t ")
            .trim_end_matches("(int32_t zeo_v0);");
        let driver = workspace.write_file("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {scenario}((int32_t)strtol(argv[1], 0, 10)); }}"));
        for optimized in [false, true] {
            let compile = crate::compile_float_driver(&workspace, &driver, optimized);
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            for (input, expected) in [("0", 42), ("1", 8)] {
                assert_eq!(
                    Command::new(workspace.executable())
                        .arg(input)
                        .status()
                        .unwrap()
                        .code(),
                    Some(expected)
                );
            }
        }
    }
}

#[test]
fn rebinds_local_references_and_views_across_control_flow() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
fn pick<'a>(first: &'a i32, second: &'a i32, choose_second: bool) -> &'a i32 {
    var current: &'a i32 = first;
    if choose_second {
        current = second;
    }
    return current;
}
fn main() -> i32 {
    var a: i32 = 10;
    var b: i32 = 32;
    var r = &a;
    if *r != 10 { return 1; }
    r = &b;
    a = 1;
    if *r != 32 { return 2; }
    var m = &mut a;
    *m = 5;
    m = &mut b;
    *m = 37;
    a = 4;
    if *m != 37 { return 3; }
    if a != 4 || b != 37 { return 3; }

    var storage_a: [u8; 8] = [0; 8];
    var storage_b: [u8; 8] = [0; 8];
    var alloc_a = std.mem.fixed(&mut storage_a);
    defer std.mem.end(move alloc_a);
    var alloc_b = std.mem.fixed(&mut storage_b);
    defer std.mem.end(move alloc_b);
    var buf_a = std.mem.allocate_or_panic(&mut alloc_a, 4, 0);
    var buf_b = std.mem.allocate_or_panic(&mut alloc_b, 4, 0);
    {
        const ma = std.mem.slice_mut(&mut buf_a);
        ma[0] = 10;
        ma[1] = 20;
        ma[2] = 30;
        ma[3] = 40;
    }
    var ok: bool = true;
    var view = std.mem.slice(&buf_a);
    var i: usize = 0;
    while i < 2 {
        view = std.mem.subslice(view, 1, std.mem.len(view) - 1);
        i = i + 1;
    }
    if view[0] != 30 { ok = false; }
    view = std.mem.slice(&buf_b);
    std.mem.release(move buf_a);
    if std.mem.len(view) != 4 { ok = false; }
    var mut_view = std.mem.slice_mut(&mut buf_b);
    mut_view = std.mem.subslice_mut(move mut_view, 1, 2);
    mut_view[0] = 12;
    std.mem.release(move buf_b);
    if !ok { return 4; }

    var text: Text = "first";
    text = "second";
    if std.text.len(text) != 6 { return 6; }

    const chosen = pick(&a, &b, true);
    return *chosen + 5;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_unsound_local_reference_reassignment() {
    let cases = [
        (
            "fn bad() -> i32 { var a: i32 = 1; var r = &a; { var b: i32 = 2; r = &b; } return *r; }",
            "outlive",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var i: i32 = 0; var r = &a; while i < 1 { var b: i32 = 2; r = &b; break; } return *r; }",
            "outlive",
        ),
        (
            "fn bad(flag: bool) -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; if flag { r = &b; } b = 9; return *r; }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; var i: i32 = 0; while i < 2 { const prev = *r; b = 9; r = &b; i = i + 1; } return 0; }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> &'a i32 { var r: &'a i32 = p; var local: i32 = 1; r = &local; return r; }",
            "local initializer",
        ),
        (
            "fn bad() -> i32 { var a: i32 = 1; var b: i32 = 2; var r = &a; r = &b; b = 9; return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn stores_borrows_in_options_structs_enums_and_tuples() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
struct SlicePair {
    head: Slice,
    label: Text,
}
enum EitherView {
    Bytes(Slice),
    Empty,
}
enum MutView {
    Writable(SliceMut),
    Done,
}
fn main() -> i32 {
    var storage: [u8; 16] = [0; 16];
    var alloc = std.mem.fixed(&mut storage);
    var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0);
    {
        const s = std.mem.slice_mut(&mut buf);
        s[0] = 20;
        s[1] = 22;
    }
    const opt: Option<Slice> = Option.Some(std.mem.slice(&buf));
    const pair = new SlicePair { head: std.mem.slice(&buf), label: "ok" };
    const tuple: (Slice, Text) = (pair.head, pair.label);
    const either: EitherView = EitherView.Bytes(tuple.0);
    var total: i32 = 0;
    var ok: bool = true;
    match opt {
        Option.Some(s) => { total = total + std.num.assert_exact(i32, s[0]); }
        Option.None => { ok = false; }
    }
    match either {
        EitherView.Bytes(s) => { total = total + std.num.assert_exact(i32, s[1]); }
        EitherView.Empty => { ok = false; }
    }
    if std.text.len(tuple.1) != 2 { ok = false; }

    const wrapped: Option<SliceMut> = Option.Some(std.mem.slice_mut(&mut buf));
    match move wrapped {
        Option.Some(mut_s) => { mut_s[2] = 42; }
        Option.None => { ok = false; }
    }
    const tagged = MutView.Writable(std.mem.slice_mut(&mut buf));
    match move tagged {
        MutView.Writable(mut_s) => {
            if mut_s[2] != 42 { ok = false; }
        }
        MutView.Done => { ok = false; }
    }
    std.mem.release(move buf);
    std.mem.end(move alloc);
    if !ok { return 1; }
    return total;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_aliasing_and_escape_through_borrow_containers() {
    let cases = [
        (
            "fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const opt: Option<Slice> = Option.Some(std.mem.slice(&buf)); std.mem.release(move buf); match opt { Option.Some(s) => { const _x = s[0]; } Option.None => {} } std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "struct BoxedSlice { slice: Slice } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const boxed = new BoxedSlice { slice: std.mem.slice(&buf) }; std.mem.release(move buf); const _x = boxed.slice[0]; std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "struct MutBox { slice: SliceMut } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const boxed = new MutBox { slice: std.mem.slice_mut(&mut buf) }; const other = std.mem.slice(&buf); const _y = other[0]; const _x = boxed.slice[0]; std.mem.release(move buf); std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "fn bad<'a>(p: &'a i32) -> Option<Slice<'a>> { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const opt = Option.Some(std.mem.slice(&buf)); std.mem.release(move buf); std.mem.end(move alloc); return opt; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("use std; {body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn validates_second_pass_assign_continue_and_defer_borrows() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
fn next_slice_idx(idx: &mut usize) -> u8 {
    *idx = 2;
    return 10;
}
fn main() -> i32 {
    var x: i32 = 10;
    var y: i32 = 20;
    var p = &mut x;
    *p = *p + 5;
    if x != 15 { return 1; }

    var storage: [u8; 8] = [0; 8];
    var alloc = std.mem.fixed(&mut storage);
    defer std.mem.end(move alloc);
    var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0);
    defer std.mem.release(move buf);
    const s = std.mem.slice_mut(&mut buf);
    s[0] = 7;
    s[1] = s[0] + 3;
    var si: usize = 0;
    s[si] = next_slice_idx(&mut si);
    if s[1] != 10 || s[2] != 10 { return 2; }

    var r = &x;
    var i: i32 = 0;
    while i < 2 {
        if i == 0 {
            r = &y;
            i = i + 1;
            continue;
        }
        i = i + 1;
    }
    if *r != 20 { return 3; }

    var a: i32 = 1;
    var b: i32 = 2;
    var dr = &a;
    {
        defer { a = 9; }
        defer { dr = &b; }
    }
    if a != 9 || *dr != 2 { return 4; }
    return *r + a + std.num.assert_exact(i32, s[2]) + 3;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn rejects_second_pass_assign_continue_and_defer_borrow_holes() {
    let cases = [
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; var p = &mut x; *p = take_mut(move p); return 0; }",
            "live borrow",
        ),
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; var p = &mut x; *p = take_mut(move p); return 0; }",
            "live borrow",
        ),
        (
            "fn take_mut(r: &mut i32) -> i32 { return *r; } fn bad() -> i32 { var x = 1; const p = &mut x; *p = take_mut(&mut *p); return *p; }",
            "live borrow",
        ),
        (
            "fn take_slice(s: SliceMut) -> u8 { return s[0]; } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const s = std.mem.slice_mut(&mut buf); s[0] = take_slice(move s); std.mem.release(move buf); std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "fn rebind_slice<'a>(s: &mut SliceMut<'a>, next: SliceMut<'a>) -> u8 { *s = move next; return 1; } fn bad() -> void { var st_a: [u8; 8] = [0; 8]; var st_b: [u8; 8] = [0; 8]; var al_a = std.mem.fixed(&mut st_a); var al_b = std.mem.fixed(&mut st_b); var buf_a = std.mem.allocate_or_panic(&mut al_a, 4, 0); var buf_b = std.mem.allocate_or_panic(&mut al_b, 4, 0); var s = std.mem.slice_mut(&mut buf_a); s[0] = rebind_slice(&mut s, std.mem.slice_mut(&mut buf_b)); std.mem.release(move buf_a); std.mem.release(move buf_b); std.mem.end(move al_a); std.mem.end(move al_b); }",
            "live borrow",
        ),
        (
            "fn drop_buf<'a>(b: Buffer<'a>) -> u8 { std.mem.release(move b); return 1; } fn bad() -> void { var storage: [u8; 8] = [0; 8]; var alloc = std.mem.fixed(&mut storage); var buf = std.mem.allocate_or_panic(&mut alloc, 4, 0); const s = std.mem.slice_mut(&mut buf); s[0] = drop_buf(move buf); std.mem.end(move alloc); }",
            "live borrow",
        ),
        (
            "resource struct Idx { val: usize } fn drop_idx(i: Idx) -> i32 { unsafe { std.ownership.assume_released(move i); } return 1; } fn bad() -> i32 { var arr = [0, 0]; const r = new Idx { val: 0 }; arr[r.val] = drop_idx(move r); return arr[0]; }",
            "moved value",
        ),
        (
            "fn bad() -> i32 { var x = 1; var y = 2; var r = &mut x; var i = 0; while i < 2 { if i == 0 { r = &mut y; i = i + 1; continue; } y = 9; i = i + 1; } return *r; }",
            "live borrow",
        ),
        (
            "fn bad(c: bool) -> i32 { var x = 1; var y = 2; var r = &mut x; var i = 0; while i < 2 { r = &mut y; if c { i = i + 1; continue; } else { r = &mut x; } y = 9; i = i + 1; } return *r; }",
            "live borrow",
        ),
        (
            "fn bad(c: bool) -> i32 { var a = 1; var b = 2; var r = &a; while true { if c { r = &b; continue; } break; } b = 9; return *r; }",
            "live borrow",
        ),
        (
            "fn bad() -> void { var a = 1; var b = 2; var r = &a; defer { b = 9; const _v = *r; } defer { r = &b; } }",
            "live borrow",
        ),
        (
            "fn bad() -> Result<i32, i32> { var a = 1; var b = 2; var r = &a; errdefer { a = 9; const _v = *r; } r = &b; return Result.Ok(0); }",
            "live borrow",
        ),
        (
            "fn bad() -> i32 { var a = 1; var b = 2; var r = &a; { defer { r = &b; } } b = 9; return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("use std; {body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn auto_reborrows_mut_ref_arguments_across_nested_calls() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
fn leaf(pos: &mut usize) -> void {
    *pos = *pos + 1;
}
fn middle(pos: &mut usize) -> void {
    leaf(pos);
    leaf(&mut *pos);
}
fn outer(pos: &mut usize) -> void {
    middle(pos);
    leaf(pos);
}
fn shorten<'a, 'b>(value: &'a mut usize) -> &'b mut usize where 'a: 'b {
    return move value;
}
fn main() -> i32 {
    var count: usize = 30;
    const p = &mut count;
    outer(p);
    middle(p);
    const child = shorten(p);
    leaf(child);
    leaf(p);
    return std.num.assert_exact(i32, count);
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    // 30 + outer(3) + middle(2) + child(1) + leaf(1) = 37
    assert_eq!(workspace.run_exe().code(), Some(37));
}

#[test]
fn rejects_double_mut_borrow_and_aliasing_with_auto_reborrow() {
    let cases = [
        (
            "fn pair(a: &mut i32, b: &mut i32) -> i32 { return *a + *b; } fn bad(p: &mut i32) -> i32 { return pair(p, p); }",
            "live borrow",
        ),
        (
            "fn pair(a: &mut i32, b: &mut i32) -> i32 { return *a + *b; } fn bad() -> i32 { var x = 1; const p = &mut x; return pair(p, p); }",
            "live borrow",
        ),
        (
            "fn pair(a: &mut i32, b: &mut i32) -> i32 { return *a + *b; } fn bad(p: &mut i32) -> i32 { return pair(p, &mut *p); }",
            "live borrow",
        ),
        (
            "fn mix(a: &mut i32, b: &i32) -> i32 { return *a + *b; } fn bad(p: &mut i32) -> i32 { return mix(p, &*p); }",
            "live borrow",
        ),
        (
            "fn leaf(p: &mut i32) -> void { *p = 2; } fn shorten<'a, 'b>(v: &'a mut i32) -> &'b mut i32 where 'a: 'b { return move v; } fn bad(p: &mut i32) -> i32 { const r = shorten(p); leaf(p); return *r; }",
            "live borrow",
        ),
    ];
    for (body, expected) in cases {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn autoderefs_checked_references_for_fields_nested_paths_arrays_and_slices() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;
struct Inner { value: i32 }
struct Outer { left: i32, right: i32, inner: Inner }
fn bump_inner(outer: &mut Outer, delta: i32) -> i32 {
    outer.inner.value += delta;
    const shared: &Outer = &*outer;
    return shared.inner.value;
}
fn main() -> i32 {
    var outer = new Outer {
        left: 10,
        right: 5,
        inner: new Inner { value: 4 },
    };
    const r = &mut outer;
    r.left = 12;
    {
        const a = &mut r.left;
        const b = r.right;
        *a += b;
    }
    const inner_total = bump_inner(r, 3);
    var pair = [1, 2];
    const arr_mut = &mut pair;
    arr_mut[1] += 3;
    const arr_ref = &pair;
    var items = [new Inner { value: 6 }, new Inner { value: 2 }];
    const items_mut = &mut items;
    items_mut[1].value += 3;
    const items_ref = &items;
    var allocator = std.mem.heap();
    var buf = std.mem.allocate_heap_or_panic(&allocator, 2, 0);
    {
        var view_mut = std.mem.slice_mut(&mut buf);
        const s_mut = &mut view_mut;
        s_mut[0] = 2;
        s_mut[1] += 1;
    }
    const view = std.mem.slice(&buf);
    const s_ref = &view;
    const slice_sum = std.num.assert_exact(i32, s_ref[0])
        + std.num.assert_exact(i32, s_ref[1]);
    std.mem.release(move buf);
    std.mem.end(move allocator);
    // 17 + 7 + (1 + 5) + (6 + 5) + 3 - 2 = 42
    return outer.left
        + inner_total
        + arr_ref[0]
        + arr_ref[1]
        + items_ref[0].value
        + items_ref[1].value
        + slice_sum
        - 2;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let rejected = [
        (
            "struct Point { x: i32 } fn bad(p: &Point) -> void { p.x = 1; }",
            "cannot mutate through a shared reference",
        ),
        (
            "struct Point { x: i32 } fn bad(p: &mut Point) -> i32 { const a = &mut p.x; p.x = 2; return *a; }",
            "live borrow",
        ),
        (
            "use std; fn bad() -> void { var allocator = std.mem.heap(); var buf = std.mem.allocate_heap_or_panic(&allocator, 2, 0); { var view = std.mem.slice_mut(&mut buf); const s_shared = &view; s_shared[0] = 1; } std.mem.release(move buf); std.mem.end(move allocator); }",
            "cannot mutate through a shared reference",
        ),
    ];
    for (body, expected) in rejected {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn autoderefs_reference_returning_expressions_and_preserves_borrow_safety() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;

struct Sub { val: i32, arr: [i32; 2] }
impl Sub {
    pub fn total(self: &Self) -> i32 { return self.val + self.arr[0] + self.arr[1]; }
    pub fn add(self: &mut Self, delta: i32) -> void { self.val += delta; }
}

struct Item { sub: Sub, count: i32 }
impl Item {
    pub fn score(self: &Self) -> i32 { return self.sub.total() + self.count; }
    pub fn bump(self: &mut Self, delta: i32) -> void {
        self.count += delta;
        self.sub.add(delta);
    }
}

struct SliceBox<'a> { bytes: Slice<'a> }

fn get_sbox_ref<'a>(b: &'a SliceBox<'a>) -> &'a SliceBox<'a> { return b; }
fn get_sub_ref<'a>(item: &'a Item) -> &'a Sub { return &item.sub; }
fn get_sub_mut<'a>(item: &'a mut Item) -> &'a mut Sub { return &mut item.sub; }

fn make_sub(v: i32) -> Sub { return new Sub { val: v, arr: [1, 2] }; }

fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var items = try std.storage.heap(Item, &heap, 2);
    _ = std.storage.push(&mut items, new Item { sub: new Sub { val: 3, arr: [1, 2] }, count: 4 });

    std.storage.get_mut(&mut items, 0).count = 5;
    std.storage.get_mut(&mut items, 0).count += 1;
    std.storage.get_mut(&mut items, 0).sub.val = 4;
    std.storage.get_mut(&mut items, 0).sub.arr[1] = 3;
    std.storage.get_mut(&mut items, 0).bump(1);
    std.storage.get_mut(&mut items, 0).sub.add(1);

    const direct_field = std.storage.get(&items, 0).count;
    const nested_field = std.storage.get(&items, 0).sub.val;
    const nested_arr = std.storage.get(&items, 0).sub.arr[1];
    const method_val = std.storage.get(&items, 0).score();
    const nested_method = std.storage.get(&items, 0).sub.total();

    var ref_total: i32 = 0;
    {
        const cf = &std.storage.get(&items, 0).sub.val;
        ref_total += *cf;
    }
    {
        const mf = &mut std.storage.get_mut(&mut items, 0).count;
        *mf += 1;
        ref_total += *mf;
    }

    var local_item = new Item { sub: new Sub { val: 2, arr: [0, 0] }, count: 1 };
    get_sub_mut(&mut local_item).arr[0] = 3;
    const via_fn = get_sub_ref(&local_item).val + get_sub_ref(&local_item).arr[0];
    const copied_sub = *get_sub_ref(&local_item);
    const deref_val = copied_sub.val;

    var bstorage: [u8; 2] = [2, 3];
    var alloc = std.mem.fixed(&mut bstorage);
    var buf = std.mem.allocate_or_panic(&mut alloc, 2, 0);
    {
        const sm = std.mem.slice_mut(&mut buf);
        sm[0] = 2;
        sm[1] = 3;
    }
    const sbox = new SliceBox { bytes: std.mem.slice(&buf) };
    const slice_byte = std.num.assert_exact(i32, get_sbox_ref(&sbox).bytes[0]);
    const rvalue_field = make_sub(1).arr[1];
    std.mem.release(move buf);
    std.mem.end(move alloc);
    std.storage.clear(&mut items);
    std.storage.end(move items);

    return Result.Ok(direct_field + nested_field + nested_arr + method_val + nested_method + ref_total + via_fn + deref_val + slice_byte + rvalue_field - 26);
}

fn main() -> i32 {
    return match work() {
        Result.Ok(v) => v,
        Result.Err(_) => 99,
    };
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let rejected = [
        (
            "use std; struct P { x: i32 } fn bad() -> void { var b = [std.region.storage(P); 1]; var v = std.storage.fixed(&mut b); _ = std.storage.push(&mut v, new P { x: 1 }); std.storage.get(&v, 0).x = 2; std.storage.clear(&mut v); std.storage.end(move v); }",
            "cannot mutate through a shared reference",
        ),
        (
            "use std; struct P { x: i32 } fn bad() -> i32 { var b = [std.region.storage(P); 1]; var v = std.storage.fixed(&mut b); _ = std.storage.push(&mut v, new P { x: 1 }); const r = &mut std.storage.get(&v, 0).x; const out = *r; std.storage.clear(&mut v); std.storage.end(move v); return out; }",
            "exclusive parent reference",
        ),
        (
            "struct P { x: i32 } fn mk() -> P { return new P { x: 1 }; } fn bad() -> void { mk().x = 2; }",
            "requires a local place",
        ),
        (
            "use std; resource struct R { x: i32 } fn drop_r(r: R) -> void { unsafe { std.ownership.assume_released(move r); } } fn bad() -> void { var b = [std.region.storage(R); 1]; var v = std.storage.fixed(&mut b); match std.storage.push(&mut v, new R { x: 1 }) { Result.Ok => {} Result.Err(x) => drop_r(move x) } drop_r(std.storage.get(&v, 0)); match std.storage.pop(&mut v) { Option.Some(x) => drop_r(move x), Option.None => {} } std.storage.end(move v); }",
            "expected ::R, found &::R",
        ),
        (
            "use std; resource struct R { x: i32 } struct W { r: R } fn drop_r(r: R) -> void { unsafe { std.ownership.assume_released(move r); } } fn drop_w(w: W) -> void { drop_r(move w.r); } fn bad() -> void { var b = [std.region.storage(W); 1]; var v = std.storage.fixed(&mut b); match std.storage.push(&mut v, new W { r: new R { x: 1 } }) { Result.Ok => {} Result.Err(x) => drop_w(move x) } drop_r(std.storage.get(&v, 0).r); match std.storage.pop(&mut v) { Option.Some(x) => drop_w(move x), Option.None => {} } std.storage.end(move v); }",
            "explicit move or reborrow",
        ),
        (
            "use std; struct P { x: i32 } fn bad() -> i32 { var b = [std.region.storage(P); 2]; var v = std.storage.fixed(&mut b); _ = std.storage.push(&mut v, new P { x: 1 }); const r = &std.storage.get(&v, 0).x; _ = std.storage.push(&mut v, new P { x: 2 }); const out = *r; std.storage.clear(&mut v); std.storage.end(move v); return out; }",
            "live borrow",
        ),
    ];
    for (body, expected) in rejected {
        let workspace = Workspace::new("zeo-programs");
        let source = workspace.source(&format!("{body} fn main() -> i32 {{ return 0; }}"));
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(workspace.0.join("bad.c"))
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&emit.stderr);
        assert!(
            !emit.status.success() && diagnostic.contains(expected),
            "{body}\nExpected {expected}: {diagnostic}"
        );
    }
}

#[test]
fn mutates_through_borrowed_parameter_method_and_field_autoderef() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
use std;

struct Slot {
    val: i32,
    arr: [i32; 2],
}

resource struct VecHolder {
    slots: VectorStorage<Slot>,
}

struct Holder {
    inline_slot: Slot,
    fallback_slot: Slot,
}

impl Holder {
    pub fn slot<'a>(self: &'a Self, idx: usize) -> &'a Slot {
        if idx == 0 {
            return &self.inline_slot;
        }
        return &self.fallback_slot;
    }

    pub fn slot_mut<'a>(self: &'a mut Self, idx: usize) -> &'a mut Slot {
        if idx == 0 {
            return &mut self.inline_slot;
        }
        return &mut self.fallback_slot;
    }
}

fn mutate_holder(h: &mut Holder, vh: &mut VecHolder) -> i32 {
    h.slot_mut(0).val = 10;
    h.slot_mut(0).arr[1] = 12;
    *h.slot_mut(1) = new Slot { val: 5, arr: [6, 0] };
    std.storage.get_mut(&mut vh.slots, 0).val = 9;
    return h.slot(0).val + h.slot(0).arr[1] + h.slot(1).val + h.slot(1).arr[0] + std.storage.get(&vh.slots, 0).val;
}

fn main() -> i32 {
    var heap = std.mem.heap();
    var slots = match std.storage.heap(Slot, &heap, 1) {
        Result.Ok(v) => move v,
        Result.Err(_) => {
            std.mem.end(move heap);
            return 1;
        }
    };
    _ = std.storage.push(&mut slots, new Slot { val: 1, arr: [0, 0] });
    var h = new Holder {
        inline_slot: new Slot { val: 0, arr: [0, 0] },
        fallback_slot: new Slot { val: 0, arr: [0, 0] },
    };
    var vh = new VecHolder { slots: move slots };
    const total = mutate_holder(&mut h, &mut vh);
    std.storage.clear(&mut vh.slots);
    std.storage.end(move vh.slots);
    std.mem.end(move heap);
    return total;
}
"#,
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let bad = "struct Slot { val: i32 } struct Holder { s: Slot } impl Holder { pub fn get<'a>(self: &'a Self) -> &'a Slot { return &self.s; } pub fn get_mut<'a>(self: &'a mut Self) -> &'a mut Slot { return &mut self.s; } } fn bad(h: &mut Holder) -> void { h.get_mut().val = h.get().val; } fn main() -> i32 { return 0; }";
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(bad);
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(source)
        .arg("-o")
        .arg(workspace.0.join("bad.c"))
        .output()
        .unwrap();
    let diagnostic = String::from_utf8_lossy(&emit.stderr);
    assert!(
        !emit.status.success() && diagnostic.contains("live borrow"),
        "Expected live borrow rejection: {diagnostic}"
    );
}

use crate::GenericsExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn shares_specialization_artifacts_across_processes_and_source_edits() {
    let workspace = Workspace::new("zeo-generics");
    let source = workspace.0.join("main.zeo");
    let text = "fn identity<T>(value: T) -> T { return move value; }\nfn other() -> i32 { return 0; }\nfn main() -> i32 { return identity::<i32>(19) + identity::<i32>(23) + other(); }";
    common::write_source(&source, text).unwrap();
    let command = |output: &str| {
        let mut command = common::zeo_bin();
        command
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.0.join(output))
            .arg("--explain")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        command
    };
    let first = command("first.exe").spawn().unwrap();
    let second = command("second.exe").spawn().unwrap();
    let mut reports = String::new();
    for child in [first, second] {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        reports.push_str(&String::from_utf8(output.stderr).unwrap());
    }
    assert_eq!(
        Command::new(workspace.0.join("second.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    if reports.contains("reuse disabled") {
        return;
    }
    assert_eq!(
        reports
            .lines()
            .filter(|line| line.starts_with("specialization ") && line.contains(": compiled"))
            .count(),
        1,
        "{reports}"
    );
    assert_eq!(
        reports
            .lines()
            .filter(|line| line.starts_with("specialization ") && line.contains(": reused"))
            .count(),
        1,
        "{reports}"
    );
    common::write_source(&source, text.replace("return 0;", "return 1;")).unwrap();
    let changed = command("changed.exe").output().unwrap();
    let report = String::from_utf8_lossy(&changed.stderr);
    assert!(
        changed.status.success()
            && report
                .lines()
                .any(|line| line.starts_with("specialization ") && line.contains(": reused")),
        "{report}"
    );
    assert_eq!(
        Command::new(workspace.0.join("changed.exe"))
            .status()
            .unwrap()
            .code(),
        Some(43)
    );
}

#[test]
fn invalidates_generic_dependencies_and_erases_lifetime_names() {
    let workspace = Workspace::new("zeo-generics");
    for module in ["a", "b", "g"] {
        std::fs::create_dir(workspace.0.join(module)).unwrap();
    }
    let generic = "pub interface Read { fn read(value: &Self) -> i32; fn score(value: &Self) -> i32 { return Self.read(value) + 0; } }\nimpl Read for i32 { fn read(value: &Self) -> i32 { return *value; } }\npub fn score<T: Read>(value: &T) -> i32 { return T.score(value); }\npub fn retain<'a, T>(value: &'a T) -> &'a T { return value; }";
    let generic_path = workspace.0.join("g/lib.zeo");
    common::write_source(&generic_path, generic).unwrap();
    for (module, value) in [("a", 19), ("b", 23)] {
        common::write_source(workspace.0.join(module).join("lib.zeo"), format!("use g; pub fn run() -> i32 {{ const value = {value}; return g.score::<i32>(g.retain::<i32>(&value)); }}")).unwrap();
    }
    common::write_source(
        workspace.0.join("main.zeo"),
        "use a; use b; fn main() -> i32 { return a.run() + b.run(); }",
    )
    .unwrap();
    let build = || {
        let output = common::zeo_bin()
            .arg("build")
            .arg(&workspace.0)
            .arg("-o")
            .arg(workspace.0.join("out.exe"))
            .arg("--explain")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stderr).unwrap()
    };
    let cold = build();
    assert_eq!(
        cold.lines()
            .filter(|line| line.starts_with("specialization "))
            .count(),
        2,
        "{cold}"
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    common::write_source(&generic_path, generic.replace("'a", "'life")).unwrap();
    let erased = build();
    if !erased.contains("reuse disabled") {
        assert_eq!(
            erased
                .lines()
                .filter(|line| line.starts_with("specialization ") && line.contains(": reused"))
                .count(),
            2,
            "{erased}"
        );
    }
    for (replacement, expected) in [
        (generic.replace("+ 0", "+ 1"), 44),
        (generic.replace("return *value;", "return *value + 2;"), 46),
        (
            generic.replace("return T.score(value);", "return T.score(value) + 3;"),
            48,
        ),
    ] {
        common::write_source(&generic_path, replacement).unwrap();
        build();
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(expected)
        );
    }
}

#[test]
fn parses_nested_generic_angle_closers() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
struct Wrap<T> { value: T }
enum Maybe<T> { None, Some(T) }
fn id<T>(value: T) -> T { return move value; }
fn peel(value: Maybe<Maybe<i32>>) -> i32 {
    match value {
        Maybe.Some(inner) => {
            match inner {
                Maybe.Some(n) => { return n; }
                Maybe.None => { return 0; }
            }
        }
        Maybe.None => { return 0; }
    }
}
fn main() -> i32 {
    const deep: Wrap<Wrap<Wrap<Wrap<i32>>>> = new Wrap<Wrap<Wrap<Wrap<i32>>>> {
        value: new Wrap<Wrap<Wrap<i32>>> {
            value: new Wrap<Wrap<i32>> {
                value: new Wrap<i32> { value: 20 },
            },
        },
    };
    const nested: Result<Maybe<Maybe<i32>>, Maybe<i32>> =
        Result.Ok(id::<Maybe<Maybe<i32>>>(Maybe.Some(Maybe.Some(22))));
    match nested {
        Result.Ok(value) => { return deep.value.value.value.value + peel(value); }
        Result.Err(_) => { return 1; }
    }
}
"#,
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn generalizes_generics_bounds_comptime_and_lifetimes_on_types_and_impls() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
use std;

interface Measure {
    type Tag;
    fn measure(value: &Self) -> i32;
}

interface FixedInfo {
    const LEN: usize;
    fn fixed_len(value: &Self) -> usize;
}

struct Metric {
    value: i32,
}

struct TagInfo {
    id: i32,
}

impl Measure for Metric {
    type Tag = TagInfo;
    fn measure(value: &Self) -> i32 {
        return (*value).value;
    }
}

struct BoundedBox<T: Measure> {
    inner: T,
    tag: T.Tag,
}

enum BoundedChoice<T: Measure> {
    Empty,
    Present(T),
}

struct OuterBox<U: Measure> {
    boxed: BoundedBox<U>,
}

struct Fixed<T, comptime N: usize> {
    items: [T; N],
}

enum Mode<T, comptime Tagged: bool> {
    Plain(T),
    Marked(T),
}

struct RefBox<'a, T> {
    slice: Slice<'a>,
    item: T,
}

enum RefChoice<'a> {
    View(Slice<'a>),
    None,
}

impl<T: Measure> Measure for BoundedBox<T> {
    type Tag = T.Tag;
    fn measure(value: &Self) -> i32 {
        return T.measure(&(*value).inner);
    }
}

impl<T, comptime N: usize> FixedInfo for Fixed<T, N> {
    const LEN: usize = N;
    fn fixed_len(value: &Self) -> usize {
        return N;
    }
}

impl<'a, T: Measure> Measure for RefBox<'a, T> {
    type Tag = T.Tag;
    fn measure(value: &Self) -> i32 {
        return T.measure(&(*value).item);
    }
}

fn read_measured<M: Measure>(value: &M) -> i32 {
    return M.measure(value);
}

fn first_fixed<'a, T, comptime N: usize>(fixed: &'a Fixed<T, N>) -> &'a T {
    return &(*fixed).items[0];
}

fn wrap_ref<'a, T>(slice: Slice<'a>, item: T) -> RefBox<'a, T> {
    return new RefBox<'a, T> { slice: slice, item: move item };
}

fn pick_ref<'a>(flag: bool, slice: Slice<'a>) -> RefChoice<'a> {
    if flag {
        return RefChoice.View(slice);
    }
    return RefChoice.None;
}

fn main() -> i32 {
    const boxed = new BoundedBox<Metric> {
        inner: new Metric { value: 10 },
        tag: new TagInfo { id: 5 },
    };
    const outer = new OuterBox<Metric> { boxed: boxed };
    const choice: BoundedChoice<Metric> = BoundedChoice.Present(new Metric { value: 4 });
    var choice_val: i32 = 0;
    match choice {
        BoundedChoice.Present(m) => { choice_val = (&m).measure(); }
        BoundedChoice.Empty => { choice_val = 0; }
    }
    const arr: Fixed<i32, 3> = new Fixed<i32, 3> { items: [7, 8, 9] };
    const mode: Mode<i32, true> = Mode.Marked(2);
    var mode_val: i32 = 0;
    match mode {
        Mode.Plain(v) => { mode_val = v; }
        Mode.Marked(v) => { mode_val = v + 1; }
    }
    var storage: [u8; 4] = [0; 4];
    var allocator = std.mem.fixed(&mut storage);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 2, 0);
    const ref_box = wrap_ref::<Metric>(std.mem.slice(&buffer), new Metric { value: 4 });
    const ref_choice = pick_ref(true, std.mem.slice(&buffer));
    var ref_choice_len: i32 = 0;
    match ref_choice {
        RefChoice.View(s) => {
            if std.mem.len(s) == 2 {
                ref_choice_len = 2;
            }
        }
        RefChoice.None => { ref_choice_len = 0; }
    }
    var arr_len_ok: i32 = 0;
    if (&arr).fixed_len() == 3 {
        arr_len_ok = 3;
    }
    const total = (&outer.boxed).measure()
        + outer.boxed.tag.id
        + read_measured::<BoundedBox<Metric>>(&boxed)
        + choice_val
        + *first_fixed::<i32, comptime 3>(&arr)
        + arr_len_ok
        + mode_val
        + (&ref_box).measure()
        + ref_choice_len;
    std.mem.release(move buffer);
    std.mem.end(move allocator);
    // 10 + 5 + 10 + 4 + 7 + 3 + 3 + 4 + 2 = 48
    return total;
}
"#,
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(48)
    );
}

#[test]
fn rejects_unsatisfied_type_and_impl_generic_constraints() {
    for (source, expected) in [
        (
            "interface Bound { fn read(value: &Self) -> i32; } struct NoBound { x: i32 } struct Box<T: Bound> { item: T } fn main() -> i32 { const b = new Box<NoBound> { item: new NoBound { x: 1 } }; return 0; }",
            "type does not implement required interface 'Bound'",
        ),
        (
            "interface Bound { fn read(value: &Self) -> i32; } struct NoBound { x: i32 } enum Choice<T: Bound> { Some(T), None } fn main() -> i32 { const c: Choice<NoBound> = Choice.None; return 0; }",
            "type does not implement required interface 'Bound'",
        ),
        (
            "interface Bound { fn read(value: &Self) -> i32; } struct NoBound { x: i32 } struct Box<T: Bound> { item: T } struct Holder { b: Box<NoBound> } fn main() -> i32 { return 0; }",
            "type does not implement required interface 'Bound'",
        ),
        (
            "interface Bound { fn read(value: &Self) -> i32; } struct Box<T: Bound> { item: T } fn bad<U>(b: Box<U>) -> i32 { return 0; } fn main() -> i32 { return 0; }",
            "type does not implement required interface 'Bound'",
        ),
        (
            "struct Fixed<T, comptime N: u8> { items: [T; N] } fn main() -> i32 { const f = new Fixed<i32, true> { items: [1] }; return 0; }",
            "integer",
        ),
        (
            "struct Fixed<T, comptime N: u8> { items: [T; N] } fn main() -> i32 { const f = new Fixed<i32, 300> { items: [1] }; return 0; }",
            "range",
        ),
        (
            "struct Bad<comptime X: f64> { x: i32 } fn main() -> i32 { return 0; }",
            "comptime value parameters currently require bool or integer types",
        ),
        (
            "struct RefBox<'a> { slice: Slice<'b> } fn main() -> i32 { return 0; }",
            "undeclared lifetime parameter",
        ),
        (
            "struct RefBox<'a> { slice: Slice<'a> } fn bad<'a, 'b>(s: Slice<'a>) -> RefBox<'b> { return new RefBox<'b> { slice: s }; } fn main() -> i32 { return 0; }",
            "returned borrow has no input lifetime that outlives it",
        ),
        (
            "interface Show { fn show(value: &Self) -> i32; } struct NoShow { x: i32 } struct Box<T> { item: T } impl<T: Show> Show for Box<T> { fn show(value: &Self) -> i32 { return T.show(&(*value).item); } } fn take<S: Show>(v: &S) -> i32 { return S.show(v); } fn main() -> i32 { const b = new Box<NoShow> { item: new NoShow { x: 1 } }; return take::<Box<NoShow>>(&b); }",
            "type does not implement required interface 'Show'",
        ),
        (
            "interface Show { fn show(value: &Self) -> i32; } struct Box<T> { item: T } impl<T> Show for Box<T> { fn show(value: &Self) -> i32 { return T.show(&(*value).item); } } fn main() -> i32 { return 0; }",
            "operation is not declared by the generic parameter's interface constraints",
        ),
        (
            "interface Show { fn show(value: &Self) -> i32; } impl Show for i32 { fn show(value: &Self) -> i32 { return *value; } } struct Box<T> { item: T } impl<T> Show for Box<T> { fn show(value: &Self) -> i32 { return 1; } } impl Show for Box<i32> { fn show(value: &Self) -> i32 { return 2; } } fn main() -> i32 { const b = new Box<i32> { item: 3 }; return (&b).show(); }",
            "overlapping interface implementation",
        ),
        (
            "interface StaticOnly { fn tag(value: Self) -> i32; } impl<T> StaticOnly for &'static T { fn tag(value: Self) -> i32 { return 1; } } fn need<U: StaticOnly>(x: U) -> i32 { return U.tag(move x); } static V: i32 = 42; fn ok() -> i32 { const s: &'static i32 = &V; return need::<&'static i32>(s); } fn bad<'a>(r: &'a i32) -> i32 { return need::<&'a i32>(r); } fn main() -> i32 { return ok(); }",
            "type does not implement required interface 'StaticOnly'",
        ),
        (
            "use std; interface StaticBox { fn tag(value: &Self) -> i32; } struct RefBox<'a, T> { slice: Slice<'a>, item: T } impl<T> StaticBox for RefBox<'static, T> { fn tag(value: &Self) -> i32 { return 1; } } fn need<U: StaticBox>(x: &U) -> i32 { return U.tag(x); } fn bad<'a>(b: RefBox<'a, i32>) -> i32 { return need::<RefBox<'a, i32>>(&b); } fn main() -> i32 { return 0; }",
            "type does not implement required interface 'StaticBox'",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let output = workspace.compile(source, "emit-c");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(expected),
            "expected `{expected}` for:\n{source}\ngot:\n{stderr}"
        );
    }
}

#[test]
fn matches_reference_and_aggregate_lifetimes_in_generic_impls() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
static VALUE: i32 = 20;

interface ReadRef {
    fn read(value: Self) -> i32;
}

interface StaticTag {
    fn tag(value: Self) -> i32;
}

impl<'a> ReadRef for &'a i32 {
    fn read(value: Self) -> i32 {
        return *value;
    }
}

impl<T> StaticTag for &'static T {
    fn tag(value: Self) -> i32 {
        return 2;
    }
}

fn read_with<'a, T: ReadRef>(value: T) -> i32 {
    return T.read(move value);
}

fn borrow_local<'a>(r: &'a i32) -> i32 {
    return read_with::<&'a i32>(r);
}

fn read_static<T: StaticTag>(value: T) -> i32 {
    return T.tag(move value);
}

fn main() -> i32 {
    const local: i32 = 20;
    const local_ref: &i32 = &local;
    const static_ref: &'static i32 = &VALUE;
    return borrow_local(local_ref)
        + read_with::<&'static i32>(static_ref)
        + read_static::<&'static i32>(static_ref);
}
"#,
        "build",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

mod common;
mod support;
use common::Workspace;
use std::process::{Command, Output};

trait GenericsExt {
    fn compile(&self, source: &str, command: &str) -> Output;
}

impl GenericsExt for Workspace {
    fn compile(&self, source: &str, command: &str) -> Output {
        let input = self.0.join("main.zeo");
        support::write(&input, source).unwrap();
        common::zeo_bin()
            .arg(command)
            .arg(input)
            .arg("-o")
            .arg(self.0.join(if command == "emit-c" {
                "out.c"
            } else {
                "out.exe"
            }))
            .output()
            .unwrap()
    }
}
#[test]
fn specializes_generic_value_records() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
struct Pair<T, U> { first: T, second: U }
fn make_pair<T, U>(first: T, second: U) -> Pair<T, U> {
    return new Pair<T, U> { first: move first, second: move second };
}
fn main() -> i32 {
    const first = make_pair::<i32, bool>(42, true);
    const second = new Pair<bool, i32> { first: false, second: 9 };
    if !first.second || second.first { return 1; }
    return first.first;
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
fn specializes_generic_value_enums() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
enum Maybe<T> { None, Some(T) }
fn main() -> i32 {
    const value: Maybe<i32> = Maybe.Some(42);
    match value {
        Maybe.Some(number) => { return number; }
        Maybe.None => { return 1; }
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
fn rejects_invalid_generic_value_specializations() {
    for (source, message) in [
        (
            "struct Box<T> { value: T } fn main() -> i32 { const item = new Box { value: 1 }; return 0; }",
            "expects 1 type arguments",
        ),
        (
            "struct Box<T> { value: T } fn main() -> i32 { const item = new Box<i32, bool> { value: 1 }; return 0; }",
            "expects 1 type arguments",
        ),
        (
            "struct Box<T, T> { value: T } fn main() -> i32 { return 0; }",
            "duplicate type parameter",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let output = workspace.compile(source, "emit-c");
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
    }
}

#[test]
fn specializes_constrained_functions_and_value_parameters() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
interface Measure { fn measure(value: &Self) -> i32; }
impl Measure for i32 { fn measure(value: &Self) -> i32 { return *value; } }
struct Count { value: i32 }
impl Measure for Count { fn measure(value: &Self) -> i32 { return (*value).value; } }
fn score<T: Measure, comptime Bonus: i32>(value: &T) -> i32 {
    return T.measure(value) + Bonus;
}


fn main() -> i32 {
    const number = 20;
    const count = new Count { value: 21 };
    return score::<i32, comptime 1>(&number) + score::<Count, comptime 0>(&count);
}
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn checks_unused_generic_bodies_and_explicit_contracts() {
    for (source, expected) in [
        (
            "fn bad<T>(value: &T) -> i32 { return T.secret(value); }",
            "not declared",
        ),
        (
            "fn bad<T>(value: &T) -> i32 { return (*value).hidden; }",
            "field",
        ),
        (
            "fn bad<T>(value: T) -> T { return value; }",
            "explicit move",
        ),
        ("fn bad<T>(value: T) -> void {}", "resource"),
        (
            "fn bad<T>(value: &T) -> i32 { return *value + 1; }",
            "non-copy",
        ),
        (
            "interface I { fn read(value: &Self) -> i32; } impl I for i32 { fn read(value: &Self) -> bool { return true; } }",
            "signature",
        ),
        (
            "interface I { fn read(value: &Self) -> i32; } impl I for i32 {}",
            "missing",
        ),
        (
            "interface I {} impl I for i32 {} impl I for i32 {}",
            "overlapping",
        ),
        ("fn bad<T, T>(value: &T) -> void {}", "duplicate generic"),
        (
            "fn same<T>() -> void {} fn same<U>() -> void {}",
            "duplicate function",
        ),
        (
            "fn same<T>() -> void {} fn same() -> void {}",
            "duplicate function",
        ),
        ("interface I {} interface I {}", "duplicate interface"),
        (
            "interface I { fn missing(value: &Self) -> Unknown; }",
            "Unknown",
        ),
        (
            "interface I { fn pick<'a, 'b>(a: &'a Self, b: &'b Self) -> &'a Self; } impl I for i32 { fn pick<'a, 'b>(a: &'a Self, b: &'b Self) -> &'b Self { return b; } }",
            "signature",
        ),
        (
            "fn bad<comptime N: i32>() -> void { const N = 1; }",
            "shadow",
        ),
        (
            "fn callee<comptime N: i32>() -> void {} fn bad<T>(runtime: i32) -> void { callee::<comptime runtime>(); }",
            "declared comptime",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let result = workspace.compile(
            &format!("{source} fn main() -> i32 {{ return 0; }}"),
            "emit-c",
        );
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn specializes_nested_calls_with_resource_and_borrow_contracts() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
resource struct Handle { value: i32 }
interface Finish { fn finish(value: Self) -> i32; }
impl Finish for Handle {
    fn finish(value: Self) -> i32 {
        const result = value.value;
        unsafe { std.ownership.assume_released(move value); }
        return result;
    }
}
fn identity<T>(value: T) -> T { return move value; }
fn borrow<'a, T>(value: &'a T) -> &'a T { return value; }
fn finish<T: Finish>(value: T) -> i32 { return T.finish(move value); }
fn forward<T: Finish>(value: T) -> i32 { return finish::<T>(move value); }
fn add<comptime Amount: u8>(value: u8) -> u8 { return value + Amount; }
fn more<comptime Amount: u8>(value: u8) -> u8 { return add::<comptime Amount>(value); }
fn main() -> i32 {
    if more::<comptime 1>(40) != 41 { return 1; }
    const h = identity::<Handle>(new Handle { value: 41 });
    const value = 1;
    const p = borrow::<i32>(&value);
    return forward::<Handle>(move h) + *p;
}
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn rejects_unsatisfied_or_invalid_specializations() {
    for (declarations, body, expected) in [
        (
            "interface I {} fn use_it<T: I>(x: &T) -> i32 { return 0; }",
            "const x = 1; return use_it::<i32>(&x);",
            "required interface",
        ),
        (
            "fn value<comptime N: u8>() -> i32 { return 0; }",
            "return value::<comptime 256>();",
            "literal matching",
        ),
        (
            "fn value<comptime N: bool>() -> i32 { return 0; }",
            "return value::<comptime 1>();",
            "literal matching",
        ),
        (
            "fn value<comptime N: i32>() -> i32 { return N; }",
            "const n = 1; return value::<comptime n>();",
            "literal matching",
        ),
        (
            "fn value<T>() -> i32 { return 0; }",
            "return value::<comptime 1>();",
            "argument kind",
        ),
        (
            "fn value<T>() -> i32 { return 0; }",
            "return value::<i32, i64>();",
            "argument count",
        ),
        (
            "interface I {} fn target<T: I>(x: &T) -> void {} fn bad<T>(x: &T) -> void { target::<T>(x); }",
            "return 0;",
            "required interface",
        ),
        (
            "fn target<comptime N: u8>() -> void {} fn bad<comptime N: i32>() -> void { target::<comptime N>(); }",
            "return 0;",
            "argument type",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let result = workspace.compile(
            &format!("{declarations} fn main() -> i32 {{ {body} }}"),
            "emit-c",
        );
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn specializes_structural_values_and_order_independent_implementations() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
interface I { fn get(value: &Self) -> i32; }
fn constant<T: I>(value: &T) -> i32 { return 42; }
impl I for i32 { fn get(value: &Self) -> i32 { return constant::<i32>(value); } }
fn read<T: I>(value: &T) -> i32 { return T.get(value); }
fn identity<T>(value: T) -> T { return move value; }
fn main() -> i32 {
    const pair = identity::<(i32, i32)>((19, 23));
    const array = identity::<[i32; 2]>([19, 23]);
    if pair.0 + array[1] != 42 { return 1; }
    return read::<i32>(&pair.0);
}
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn rejects_changed_capability_lifetimes_and_shadowed_comptime_parameters() {
    for (source, expected) in [
        (
            "interface Pick { fn pick<'a, 'b>(value: &Self, a: Slice<'a>, b: Slice<'b>) -> Slice<'a>; } impl Pick for i32 { fn pick<'a, 'b>(value: &Self, a: Slice<'a>, b: Slice<'b>) -> Slice<'b> { return b; } } fn main() -> i32 { return 0; }",
            "signature",
        ),
        (
            "fn get<comptime N: i32>() -> i32 { return N; } fn f<comptime N: i32>(x: Option<i32>) -> i32 { match x { Option.Some(N) => { return get::<comptime N>(); } Option.None => { return 0; } } } fn main() -> i32 { return f::<comptime 1>(Option.Some(42)); }",
            "shadow",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let result = workspace.compile(source, "emit-c");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn distinguishes_file_private_interface_identities() {
    let workspace = Workspace::new("zeo-generics");
    for (file, name, number) in [("a.zeo", "one", 19), ("b.zeo", "two", 23)] {
        support::write(
            workspace.0.join(file),
            format!(
                r#"
private interface I {{ fn read(value: &Self) -> i32; }}
impl I for i32 {{ fn read(value: &Self) -> i32 {{ return *value; }} }}
private fn get<T: I>(value: &T) -> i32 {{ return T.read(value); }}
fn {name}() -> i32 {{ const value = {number}; return get::<i32>(&value); }}
"#
            ),
        )
        .unwrap();
    }
    support::write(
        workspace.0.join("main.zeo"),
        "fn main() -> i32 { return one() + two(); }",
    )
    .unwrap();
    let result = common::zeo_bin()
        .args(["build"])
        .arg(&workspace.0)
        .arg("-o")
        .arg(workspace.0.join("out.exe"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn specializes_associated_items_and_default_methods() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
private fn adjustment() -> i32 { return 21; }
interface Source {
    type Item;
    const OFFSET: i32 = 1;
    fn get(value: &Self) -> Self.Item;
    fn consume(value: Self.Item) -> i32;
    fn score(value: &Self) -> i32 {
        return Self.consume(Self.get(value)) + Self.OFFSET + adjustment();
    }
}
struct Counter { value: i32 }
impl Source for Counter {
    type Item = i32;
    fn get(value: &Self) -> Self.Item { return (*value).value; }
    fn consume(value: Self.Item) -> i32 { return value; }
}
fn score<T: Source>(value: &T) -> i32 { return T.score(value); }
fn item<T: Source>(value: &T) -> T.Item { return T.get(value); }
fn relay<T: Source>(value: &T) -> T.Item { return item::<T>(value); }
fn main() -> i32 {
    const value = new Counter { value: 20 };
    if relay::<Counter>(&value) != 20 { return 1; }
    return score::<Counter>(&value);
}
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn keeps_default_lookup_and_coherence_across_packages() {
    let workspace = Workspace::new("zeo-generics");
    let write = |path: &str, text: &str| {
        let path = workspace.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        support::write(path, text).unwrap();
    };
    let package = |name: &str| {
        format!(
            "manifest-version = 1\n[package]\nname = '{name}'\nversion = '0.1.0'\nsource-root = 'src'\n"
        )
    };
    write(
        "app/package.toml",
        &(package("app")
            + "[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\ncontracts = { path = '../contracts' }\nmodels = { path = '../models' }\n"),
    );
    write("contracts/package.toml", &package("contracts"));
    write("models/package.toml", &package("models"));
    write(
        "models/src/model.zeo",
        "pub struct Value { pub value: i32 }",
    );
    write(
        "contracts/src/api.zeo",
        r#"
private fn adjustment() -> i32 { return 21; }
pub interface Source {
    type Item = i32;
    const OFFSET: i32 = 1;
    fn get(value: &Self) -> Self.Item;
    fn consume(value: Self.Item) -> i32;
    fn score(value: &Self) -> i32 { return Self.consume(Self.get(value)) + Self.OFFSET + adjustment(); }
}
pub fn score<T: Source>(value: &T) -> i32 { return T.score(value); }
"#,
    );
    let body = r#"
private fn adjustment() -> i32 { return 999; }
struct Wrapper { inner: models.Value }
impl contracts.Source for Wrapper {
    fn get(value: &Self) -> Self.Item { return (*value).inner.value; }
    fn consume(value: Self.Item) -> i32 { return value; }
}
fn main() -> i32 {
    const value = new Wrapper { inner: new models.Value { value: 20 } };
    return contracts.score::<Wrapper>(&value);
}
"#;
    write(
        "app/src/main.zeo",
        &("use contracts; use models;".to_owned() + body),
    );
    let manifest = workspace.0.join("app/package.toml");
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
    for imports in ["use contracts; use models;", "use models; use contracts;"] {
        write("app/src/main.zeo", &(imports.to_owned() + body));
        let result = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(workspace.0.join("out.exe"))
            .arg("--locked")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(42)
        );
    }
    write(
        "app/src/main.zeo",
        r#"
use contracts; use models;
impl contracts.Source for models.Value {
    fn get(value: &Self) -> Self.Item { return (*value).value; }
    fn consume(value: Self.Item) -> i32 { return value; }
}
fn main() -> i32 { return 0; }
"#,
    );
    let rejected = common::zeo_bin()
        .arg("emit-c")
        .arg(&manifest)
        .arg("-o")
        .arg(workspace.0.join("generated"))
        .arg("--locked")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        !rejected.status.success() && error.contains("must own"),
        "{error}"
    );
}

#[test]
fn checks_associated_contracts_before_concrete_use() {
    for (source, expected) in [
        (
            "interface I { type Item; } impl I for i32 {}",
            "missing associated type",
        ),
        (
            "interface I { type Item; } impl I for i32 { type Other = i32; }",
            "unknown associated type",
        ),
        (
            "interface I { type Item; type Item; }",
            "duplicate interface",
        ),
        (
            "interface I { const N: i32; } impl I for i32 {}",
            "missing associated constant",
        ),
        (
            "interface I { const N: i32; } impl I for i32 { const N: bool = true; }",
            "constant type",
        ),
        ("interface I { const N: u8 = 256; }", "literal matching"),
        (
            "interface I { const N: i32 = unknown(); }",
            "literal matching",
        ),
        (
            "interface I { type Item; fn bad(value: Self.Item) -> i32 { return value.hidden; } }",
            "field",
        ),
        (
            "interface I { fn bad(value: &Self) -> i32 { return Self.missing(value); } }",
            "not declared",
        ),
        (
            "interface I { fn bad(value: &Self) -> i32 { return 0; } } impl I for i32 { fn bad(value: &Self) -> bool { return true; } }",
            "signature",
        ),
        (
            "interface I { type Item; } fn bad<T: I>(value: T.Item) -> i32 { return value.field; }",
            "field",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let result = workspace.compile(
            &format!("{source} fn main() -> i32 {{ return 0; }}"),
            "emit-c",
        );
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn preserves_signed_associated_constants_and_overrides() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
interface I { const N: i8 = -128; }
impl I for i32 {}
impl I for i64 { const N: i8 = -1; }
fn get<T: I>() -> i8 { return T.N; }
fn value<comptime N: i8>() -> i8 { return N; }
fn main() -> i32 {
    if get::<i32>() != -128 { return 1; }
    if get::<i64>() != -1 { return 2; }
    if value::<comptime -128>() != -128 { return 3; }
    return 42;
}
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn resolves_receiver_methods_and_qualified_ambiguity() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
interface Left { fn read(value: &Self) -> i32; }
interface Right { fn read(value: &Self) -> i32; }
struct A { value: i32 }
struct B { value: i32 }
impl Left for A { fn read(value: &Self) -> i32 { return (*value).value; } }
impl Right for A { fn read(value: &Self) -> i32 { return 100; } }
impl Left for B { fn read(value: &Self) -> i32 { return (*value).value; } }
fn choose<T: Left + Right>(value: &T) -> i32 { return T.Left.read(value); }
fn read<T: Left>(value: &T) -> i32 { return value.read(); }
fn main() -> i32 {
    const a = new A { value: 19 };
    const b = new B { value: 23 };
    if Left.read::<A>(&a) != read::<A>(&a) { return 1; }
    return choose::<A>(&a) + (&b).read();
}
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn binds_operators_to_interfaces_before_specialization() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(r#"
interface Add { fn add(left: Self, right: Self) -> Self; }
impl Add for i32 { fn add(left: Self, right: Self) -> Self { return left + right + 1; } }
struct Value { number: i32 }
impl Add for Value {
    fn add(left: Self, right: Self) -> Self { return new Value { number: left.number + right.number }; }
}
fn sum<T: Add>(left: T, right: T) -> T { return move left + move right; }
fn both<T: Add>(left: T, right: T, ordinary: i32) -> (T, i32) {
    return (move left + move right, ordinary + 1);
}
fn main() -> i32 {
    const value = sum::<Value>(new Value { number: 20 }, new Value { number: 22 });
    if value.number != 42 { return 1; }
    const pair = both::<i32>(19, 21, 0);
    return pair.0 + pair.1;
}
"#, "build");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn rejects_ambiguous_methods_and_overload_selection() {
    for (source, expected) in [
        (
            "interface L { fn read(value: &Self) -> i32; } interface R { fn read(value: &Self) -> i32; } fn bad<T: L + R>(value: &T) -> i32 { return T.read(value); } fn main() -> i32 { return 0; }",
            "ambiguous interface method",
        ),
        (
            "interface L { fn read(value: &Self) -> i32; } interface R { fn read(value: &Self) -> i32; } impl L for i32 { fn read(value: &Self) -> i32 { return *value; } } impl R for i32 { fn read(value: &Self) -> i32 { return *value; } } fn main() -> i32 { const x = 0; return (&x).read(); }",
            "ambiguous interface method",
        ),
        (
            "interface I {} fn choose(value: i32) -> i32 { return value; } fn choose(value: bool) -> bool { return value; } fn main() -> i32 { return 0; }",
            "one signature",
        ),
        (
            "interface Add { fn add(left: &Self, right: &Self) -> i32; } fn main() -> i32 { return 0; }",
            "Add requires",
        ),
        (
            "interface Read { fn read(value: &Self) -> i32; } impl Read for i32 { fn read(value: &Self) -> i32 { return *value; } } fn main() -> i32 { const x = 1; return x.read(); }",
            "expected",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let result = workspace.compile(source, "emit-c");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn resolves_chained_method_results_without_repeating_calls() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
interface Advance { fn advance(value: Self) -> Self; fn finish(value: Self) -> i32; }
struct Value { number: i32 }
impl Advance for Value {
    fn advance(value: Self) -> Self { return new Value { number: value.number + 1 }; }
    fn finish(value: Self) -> i32 { return value.number; }
}
fn chain<T: Advance>(value: T) -> i32 { return (move value).advance().advance().finish(); }
fn main() -> i32 { return chain::<Value>(new Value { number: 40 }); }
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn shares_specialization_artifacts_across_processes_and_source_edits() {
    let workspace = Workspace::new("zeo-generics");
    let source = workspace.0.join("main.zeo");
    let text = "fn identity<T>(value: T) -> T { return move value; }\nfn other() -> i32 { return 0; }\nfn main() -> i32 { return identity::<i32>(19) + identity::<i32>(23) + other(); }";
    support::write(&source, text).unwrap();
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
    support::write(&source, text.replace("return 0;", "return 1;")).unwrap();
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
    support::write(&generic_path, generic).unwrap();
    for (module, value) in [("a", 19), ("b", 23)] {
        support::write(workspace.0.join(module).join("lib.zeo"), format!("use g; pub fn run() -> i32 {{ const value = {value}; return g.score::<i32>(g.retain::<i32>(&value)); }}")).unwrap();
    }
    support::write(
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
    support::write(&generic_path, generic.replace("'a", "'life")).unwrap();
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
        support::write(&generic_path, replacement).unwrap();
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
fn evaluates_typed_functions_at_compile_time() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
fn sum(n: i32) -> i32 {
    var total = 0;
    var i = 0;
    while i < n { total = total + i; i = i + 1; }
    return total;
}
fn main() -> i32 { return std.comptime.eval(sum(7)) + 21; }
"#,
        "build",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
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
fn tracks_comptime_inputs_targets_and_execution_limits() {
    let workspace = Workspace::new("zeo-generics");
    let source = workspace.0.join("main.zeo");
    let input = workspace.0.join("answer.txt");
    support::write(&input, "10").unwrap();
    support::write(&source, "fn calculate() -> i32 { return std.comptime.input.answer() + std.comptime.pointer_bits(); } fn main() -> i32 { return std.comptime.eval(calculate()); }").unwrap();
    let build = |bits: &str, options: &[&str]| {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.0.join("out.exe"))
            .args(["--target-pointer-bits", bits, "--comptime-input"])
            .arg(format!("answer={}", input.display()))
            .args(options)
            .output()
            .unwrap()
    };
    for (bits, contents, expected) in [("32", "10", 42), ("64", "10", 74), ("64", "11", 75)] {
        support::write(&input, contents).unwrap();
        let output = build(bits, &[]);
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
            Some(expected)
        );
    }
    for (option, expected) in [
        ("--comptime-steps", "step limit"),
        ("--comptime-memory", "memory limit"),
        ("--comptime-ms", "time limit"),
    ] {
        let output = build("64", &[option, "0"]);
        assert!(
            !output.status.success() && String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(75)
        );
    }
    assert!(build("64", &[]).status.success());
}

#[test]
fn rejects_invalid_comptime_arithmetic_and_runtime_effects() {
    for (source, expected) in [
        (
            "fn bad(x: u8) -> u8 { return x + 1; } fn main() -> i32 { const value = std.comptime.eval(bad(255)); return 0; }",
            "overflow",
        ),
        (
            "fn bad(x: i32) -> i32 { return 1 / x; } fn main() -> i32 { return std.comptime.eval(bad(0)); }",
            "division by zero",
        ),
        (
            "fn bad() -> i32 { return bad(); } fn main() -> i32 { return std.comptime.eval(bad()); }",
            "call depth limit",
        ),
        (
            "fn bad() -> i32 { while true {} return 0; } fn main() -> i32 { return std.comptime.eval(bad()); }",
            "limit exceeded",
        ),
        (
            "fn main() -> i32 { const x = 42; return std.comptime.eval(x); }",
            "runtime locals",
        ),
        (
            "fn main() -> i32 { return std.comptime.input.secret(); }",
            "undeclared comptime input",
        ),
        (
            "fn non_scalar() -> i32 { var pair = (41, 1); return pair.0 + pair.1; } fn main() -> i32 { return std.comptime.eval(non_scalar()); }",
            "not eligible",
        ),
        (
            "fn main() -> i32 { return std.comptime.eval(std.num.wrapping_div(1, 0)); }",
            "division by zero",
        ),
        (
            "fn bad_shift(x: u8) -> u8 { return std.num.wrapping_shl(x, 8); } fn main() -> i32 { const x = std.comptime.eval(bad_shift(1)); return 0; }",
            "shift count",
        ),
        (
            "fn bad_conv(v: i32) -> u8 { return std.num.assert_exact(u8, v); } fn main() -> i32 { const x = std.comptime.eval(bad_conv(-1)); return 0; }",
            "conversion failed",
        ),
    ] {
        let workspace = Workspace::new("zeo-generics");
        let output = workspace.compile(source, "emit-c");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn preserves_comptime_integer_widths_and_short_circuiting() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
fn inverse(x: u8) -> u8 { return ~x; }
fn remainder(x: i8) -> i8 { return x % -1; }
fn safe(x: i32) -> bool { return x == 0 || 1 / x == 1; }
fn main() -> i32 {
    if std.comptime.eval(inverse(0)) != 255 { return 1; }
    if std.comptime.eval(remainder(-128)) != 0 { return 2; }
    if !std.comptime.eval(safe(0)) { return 3; }
    return 42;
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
    let bad = workspace.compile("fn shift(x: u8, n: i32) -> u8 { return x >> n; } fn main() -> i32 { const x = std.comptime.eval(shift(1, 8)); return 0; }", "emit-c");
    assert!(
        !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("shift count"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
}

#[test]
fn generates_records_from_authorized_schemas() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Generated = reflect.record(Shape);
fn main() -> i32 {
    const value = new Generated { x: 19, y: 23 };
    return value.x + value.y;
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
fn keeps_reflection_at_the_defining_scope_and_checks_generated_fields() {
    let workspace = Workspace::new("zeo-generics");
    std::fs::create_dir(workspace.0.join("model")).unwrap();
    support::write(workspace.0.join("model/lib.zeo"), "pub struct Secret { private value: i32, private other: bool } pub schema Public = reflect.select(reflect.fields(Secret), value);").unwrap();
    let source = workspace.0.join("main.zeo");
    let compile = |body: &str| {
        support::write(&source, body).unwrap();
        common::zeo_bin()
            .arg("build")
            .arg(&workspace.0)
            .arg("-o")
            .arg(workspace.0.join("out.exe"))
            .output()
            .unwrap()
    };
    let output = compile(
        "use model; comptime struct View = reflect.record(model.Public); fn main() -> i32 { const value = new View { value: 42 }; return value.value; }",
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
    for (body, expected) in [
        (
            "use model; comptime struct View = reflect.record(reflect.fields(model.Secret)); fn main() -> i32 { return 0; }",
            "not visible",
        ),
        (
            "use model; comptime struct View = reflect.record(model.Public); fn main() -> i32 { const value = new View { value: true }; return 0; }",
            "expected i32",
        ),
        (
            "use model; schema Missing = reflect.select(model.Public, other); fn main() -> i32 { return 0; }",
            "unknown schema field",
        ),
        (
            "schema A = B; schema B = A; fn main() -> i32 { return 0; }",
            "cyclic",
        ),
        (
            "struct Source { x: i32 } schema A = reflect.fields(Source); schema A = reflect.fields(Source); fn main() -> i32 { return 0; }",
            "duplicate schema",
        ),
        (
            "struct Source { x: i32 } comptime struct View = reflect.record(reflect.fields(Source)); fn bad<T>(value: &T) -> i32 { return (*value).x; } fn main() -> i32 { return 0; }",
            "field",
        ),
    ] {
        let output = compile(body);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn resolves_forward_generators_and_preserves_nested_types() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
struct Inner { value: i32 }
struct Source { inner: Inner }
schema Shape = reflect.fields(Intermediate);
comptime struct Final = reflect.record(Shape);
comptime struct Intermediate = reflect.record(reflect.fields(Source));
fn identity<T>(value: T) -> T { return move value; }
fn main() -> i32 {
    const value = identity::<Final>(new Final { inner: new Inner { value: 42 } });
    return value.inner.value;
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
fn scales_independent_reflection_roots_without_raising_limits() {
    let workspace = Workspace::new("zeo-generics");
    let fields = (0..16)
        .map(|i| format!("field{i}: i32"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut source = String::new();
    for module in 0..80 {
        source.push_str(&format!("struct Source{module} {{ {fields} }} schema S{module} = reflect.fields(Source{module}); comptime struct R{module} = reflect.record(S{module});\n"));
        for field in 0..16 {
            source.push_str(&format!("comptime fn project{module}_{field}(value: &R{module}) -> i32 = reflect.project(S{module}, field{field});\n"));
        }
    }
    source.push_str("fn main() -> i32 { return 42; }");
    let output = workspace.compile(&source, "emit-c");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn resolves_nested_generator_dependencies_and_bounds_schema_copies() {
    let workspace = Workspace::new("zeo-generics");
    let nested = workspace.compile("struct Seed { x: i32 } struct Source { inner: Generated } schema S = reflect.fields(Source); comptime struct Generated = reflect.record(reflect.fields(Seed)); comptime struct View = reflect.record(S); fn main() -> i32 { const value = new View { inner: new Generated { x: 42 } }; return value.inner.x; }", "emit-c");
    assert!(
        nested.status.success(),
        "{}",
        String::from_utf8_lossy(&nested.stderr)
    );
    let fields = (0..20)
        .map(|i| format!("field{i}: i32"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = workspace.0.join("large.zeo");
    let baseline = format!(
        "struct Source {{ {fields} }} schema S = reflect.fields(Source); comptime struct A = reflect.record(S); comptime struct B = reflect.record(S); fn main() -> i32 {{ return 0; }}"
    );
    support::write(&source, &baseline).unwrap();
    let mut command = common::zeo_bin();
    command
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(workspace.0.join("large.c"))
        .args(["--comptime-memory", "64512"]);
    let allowed = command.output().unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    support::write(
        &source,
        format!("{baseline}\ncomptime fn total(value: &A) -> i32 = reflect.sum(S);\n"),
    )
    .unwrap();
    let limited = command.output().unwrap();
    assert!(
        !limited.status.success()
            && String::from_utf8_lossy(&limited.stderr).contains("reflection execution limit"),
        "{}",
        String::from_utf8_lossy(&limited.stderr)
    );
}

#[test]
fn bounds_work_while_resolving_shared_type_dependencies() {
    let workspace = Workspace::new("zeo-generics");
    let mut source = String::from("struct T0 { value: i32 }\n");
    for i in 1..=10 {
        source.push_str(&format!(
            "struct T{i} {{ left: T{}, right: T{} }}\n",
            i - 1,
            i - 1
        ));
    }
    source.push_str("schema Shape = reflect.fields(T10); fn main() -> i32 { return 0; }");
    let input = workspace.0.join("main.zeo");
    support::write(&input, source).unwrap();
    let output = common::zeo_bin()
        .arg("emit-c")
        .arg(input)
        .arg("-o")
        .arg(workspace.0.join("out.c"))
        .args(["--comptime-steps", "20"])
        .output()
        .unwrap();
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("reflection execution limit"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn generates_a_checked_function_from_a_schema() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Packet = reflect.record(Shape);
comptime fn total(value: &Packet) -> i32 = reflect.sum(Shape);
fn main() -> i32 { const packet = new Packet { x: 19, y: 23 }; return total(&packet); }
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
fn checks_generated_function_lifetimes_ownership_and_signatures() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
struct Data { value: i32 }
schema Shape = reflect.fields(Data);
comptime fn borrow<'a>(value: &'a Data) -> &'a i32 = reflect.borrow(Shape, value);
comptime fn project(value: &Data) -> i32 = reflect.project(Shape, value);
fn main() -> i32 { const data = new Data { value: 21 }; return *borrow(&data) + project(&data); }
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
    for (source, expected) in [
        (
            "struct Data { value: i32 } schema S = reflect.fields(Data); comptime fn bad(value: &Data) -> bool = reflect.project(S, value); fn main() -> i32 { return 0; }",
            "expected bool",
        ),
        (
            "struct Data { value: i32 } schema S = reflect.fields(Data); comptime fn bad(value: Data) -> &i32 = reflect.borrow(S, value); fn main() -> i32 { return 0; }",
            "borrow",
        ),
        (
            "resource struct Owner { value: i32 } struct Data { item: Owner } schema S = reflect.fields(Data); comptime fn bad(value: &Data) -> Owner = reflect.project(S, item); fn main() -> i32 { return 0; }",
            "move",
        ),
        (
            "struct Data { value: i32 } struct Wrong { value: bool } schema S = reflect.fields(Data); comptime fn bad(value: &Wrong) -> i32 = reflect.project(S, value); fn main() -> i32 { return 0; }",
            "does not match its schema",
        ),
        (
            "struct Data { value: i32 } schema S = reflect.fields(Data); comptime fn bad(value: &Data) -> i32 = reflect.project(S, missing); fn main() -> i32 { return 0; }",
            "unknown schema field",
        ),
    ] {
        let output = workspace.compile(source, "emit-c");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected {expected}: {error}"
        );
    }
}

#[test]
fn reuses_generated_functions_and_invalidates_schema_and_builder_changes() {
    let workspace = Workspace::new("zeo-generics");
    let input = workspace.0.join("main.zeo");
    let source = "struct Data { x: i32, y: i32 }\nschema Shape = reflect.fields(Data);\ncomptime fn total(value: &Data) -> i32 = reflect.sum(Shape);\nfn main() -> i32 { const value = new Data { x: 19, y: 23 }; return total(&value); }";
    let build = |source: &str| {
        support::write(&input, source).unwrap();
        let output = common::zeo_bin()
            .arg("build")
            .arg(&input)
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
    build(source);
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    let warm = build(source);
    if !warm.contains("reuse disabled") {
        assert!(
            warm.lines()
                .any(|line| line.starts_with("specialization ") && line.contains(": reused")),
            "{warm}"
        );
    }
    for changed in [
        source.replace(
            "reflect.fields(Data)",
            "reflect.select(reflect.fields(Data), x)",
        ),
        source.replace("reflect.sum(Shape)", "reflect.project(Shape, x)"),
    ] {
        build(&changed);
        assert_eq!(
            Command::new(workspace.0.join("out.exe"))
                .status()
                .unwrap()
                .code(),
            Some(19)
        );
    }
}

#[test]
fn bounds_generated_function_expression_depth() {
    let workspace = Workspace::new("zeo-generics");
    let allowed = (0..128)
        .map(|i| format!("field{i}: i32"))
        .collect::<Vec<_>>()
        .join(", ");
    let valid = workspace.compile(&format!("struct Data {{ {allowed} }} schema S = reflect.fields(Data); comptime fn sum(value: &Data) -> i32 = reflect.sum(S); fn main() -> i32 {{ return 0; }}"), "emit-c");
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    let fields = (0..129)
        .map(|i| format!("field{i}: i32"))
        .collect::<Vec<_>>()
        .join(", ");
    let output = workspace.compile(&format!("struct Data {{ {fields} }} schema S = reflect.fields(Data); comptime fn sum(value: &Data) -> i32 = reflect.sum(S); fn main() -> i32 {{ return 0; }}"), "emit-c");
    assert!(
        !output.status.success() && String::from_utf8_lossy(&output.stderr).contains("128 fields"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn runs_the_combined_generics_and_comptime_example() {
    let workspace = Workspace::new("zeo-generics");
    let source = include_str!("../examples/generics_comptime.zeo");
    let output = workspace.compile(source, "build");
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
    let shipping = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("main.zeo"))
        .arg("-o")
        .arg(workspace.0.join("shipping.exe"))
        .args(["--profile", "shipping", "--runtime-checks", "off"])
        .output()
        .unwrap();
    assert!(
        shipping.status.success(),
        "{}",
        String::from_utf8_lossy(&shipping.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("shipping.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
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
fn evaluates_deterministic_numeric_primitives_in_comptime() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
fn num_ops(a: u8, b: i8) -> i32 {
    var zero_u8: u8 = 0;
    var ten_u8: u8 = 10;
    var one_i32: i32 = 1;
    var neg_one_i32: i32 = -1;
    var twelve_i32: i32 = 12;
    var s16: i16 = 258;
    var w1 = std.num.wrapping_add(a, 1);
    var w2 = std.num.wrapping_sub(zero_u8, 1);
    var w3 = std.num.wrapping_div(b, -1);
    var s1 = std.num.saturating_add(a, 10);
    var s2 = std.num.saturating_sub(zero_u8, 5);
    var s3 = std.num.saturating_neg(b);
    var c1 = std.num.checked_add(a, 1);
    var c2 = std.num.checked_mul(ten_u8, 20);
    var c3 = std.num.checked_div(one_i32, 0);
    if std.num.is_ok(c1) || !std.num.is_ok(c2) || std.num.is_ok(c3) {
        return 1;
    }
    var ok_sum = std.num.value_or(c2, 0);
    var bad_sum = std.num.value_or(c1, 7);
    var t1 = std.num.truncate(u8, s16);
    var e1 = std.num.exact(u8, neg_one_i32);
    var e2 = std.num.exact(u8, twelve_i32);
    if std.num.is_ok(e1) || !std.num.is_ok(e2) {
        return 2;
    }
    var e2_val = std.num.value_or(e2, 0);
    var neg_zero: f64 = -0.0;
    if !std.num.signbit(neg_zero) || std.num.is_nan(neg_zero) || std.num.is_inf(neg_zero) {
        return 3;
    }
    var f_round: f64 = 3.75;
    var r1 = std.num.value_or(std.num.round(i32, f_round, std.num.toward_zero), 0);
    var fma_val = std.num.fma(2.0, 3.0, 4.0);
    var fma_int = std.num.value_or(std.num.exact(i32, fma_val), 0);
    if w1 != 0 || w2 != 255 || w3 != -128 || s1 != 255 || s2 != 0 || s3 != 127 {
        return 4;
    }
    if ok_sum != 200 || bad_sum != 7 || t1 != 2 || e2_val != 12 || r1 != 3 || fma_int != 10 {
        return 5;
    }
    return 42;
}
fn main() -> i32 {
    return std.comptime.eval(num_ops(255, -128));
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

#[test]
fn unifies_checked_numeric_results_with_option_and_float_comptime() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r#"
static OPT_OK: Option<i32> = std.num.checked_add(10, 5);
static OPT_OVERFLOW: Option<u8> = std.num.checked_add(255, 1);

fn scale_f64(x: f64, y: f64) -> f64 {
    return std.num.fma(x, y, 0.25);
}

fn scale_f32(x: f32) -> f32 {
    return x * 2.0 + 0.5;
}

fn match_opt(opt: Option<i32>) -> i32 {
    match opt {
        Option.Some(v) => { return v; }
        Option.None => { return -1; }
    }
}

fn comptime_match(a: u8, b: u8) -> i32 {
    var sum: Option<u8> = std.num.checked_add(a, b);
    match sum {
        Option.Some(v) => { return std.num.assert_exact(i32, v); }
        Option.None => { return 9; }
    }
}

fn main() -> i32 {
    const cf64: f64 = std.comptime.eval(scale_f64(1.5, 2.5));
    const cf32: f32 = std.comptime.eval(scale_f32(1.25));
    const cmatch: i32 = std.comptime.eval(comptime_match(250, 10) + comptime_match(3, 4));
    if cf64 != 4.0 || cf32 != 3.0 || cmatch != 16 {
        return 1;
    }

    if !std.num.is_ok(OPT_OK) || std.num.is_ok(OPT_OVERFLOW) {
        return 2;
    }
    if match_opt(OPT_OK) != 15 || std.num.value_or(OPT_OK, 0) != 15 {
        return 3;
    }

    var x: i32 = 20;
    var y: i32 = 0;
    var ok_add: Option<i32> = std.num.checked_add(x, 7);
    if match_opt(ok_add) != 27 || match_opt(std.num.checked_div(x, y)) != -1 {
        return 4;
    }

    var explicit_some: Option<i32> = Option.Some(8);
    var explicit_none: Option<i32> = Option.None;
    if !std.num.is_ok(explicit_some) || std.num.is_ok(explicit_none) {
        return 5;
    }
    if std.num.value_or(explicit_some, 0) != 8 || std.num.value_or(explicit_none, 6) != 6 {
        return 6;
    }

    var conv_ok: Option<f64> = std.num.exact(f64, x);
    var conv_bad: Option<u8> = std.num.exact(u8, -1);
    var rounded: Option<i32> = std.num.round(i32, 3.75, std.num.toward_zero);
    var conv_sum: i32 = 0;
    match conv_ok {
        Option.Some(f) => {
            if f != 20.0 {
                return 7;
            }
        }
        Option.None => { return 8; }
    }
    match conv_bad {
        Option.Some(_) => { return 9; }
        Option.None => { conv_sum = conv_sum + 1; }
    }
    match rounded {
        Option.Some(n) => { conv_sum = conv_sum + n; }
        Option.None => { return 10; }
    }
    if conv_sum != 4 {
        return 11;
    }

    return 42;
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

    let rejected = workspace.compile(
        "fn main() -> i32 { const bad = std.comptime.eval(std.num.checked_add(1, 2)); return 0; }",
        "emit-c",
    );
    assert!(
        !rejected.status.success()
            && String::from_utf8_lossy(&rejected.stderr)
                .contains("comptime currently returns an integer, float, or boolean"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
}

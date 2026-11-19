use crate::GenericsExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn distinguishes_file_private_interface_identities() {
    let workspace = Workspace::new("zeo-generics");
    for (file, name, number) in [("a.zeo", "one", 19), ("b.zeo", "two", 23)] {
        common::write_source(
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
    common::write_source(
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
        common::write_source(path, text).unwrap();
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
            "interface Read { fn read(value: &Self) -> i32; } impl Read for i32 { fn read(value: &Self) -> i32 { return *value; } } fn make() -> i32 { return 1; } fn main() -> i32 { return make().read(); }",
            "expected",
        ),
        (
            "interface Bump { fn bump(value: &mut Self) -> void; } impl Bump for i32 { fn bump(value: &mut Self) -> void { *value = *value + 1; } } fn main() -> i32 { var x = 1; const p = &x; p.bump(); return x; }",
            "expected",
        ),
        (
            "interface Bump { fn bump(value: &mut Self) -> void; } impl Bump for i32 { fn bump(value: &mut Self) -> void { *value = *value + 1; } } fn main() -> i32 { const x = 1; x.bump(); return x; }",
            "mutable",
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
fn adapts_method_receivers_and_autoderefs_fields() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
interface CounterOps {
    fn get(self: &Self) -> i32;
    fn add(self: &mut Self, delta: i32) -> void;
    fn into_value(self: Self) -> i32;
}
struct Counter { count: i32 }
impl CounterOps for Counter {
    fn get(self: &Self) -> i32 { return self.count; }
    fn add(self: &mut Self, delta: i32) -> void { self.count += delta; }
    fn into_value(self: Self) -> i32 { return self.count; }
}
fn main() -> i32 {
    var counter = new Counter { count: 10 };
    counter.add(5);
    const first = counter.get();
    const exclusive = &mut counter;
    exclusive.add(7);
    const second = exclusive.get();
    const fifth = exclusive.into_value();
    const shared: &Counter = &counter;
    const third = shared.get();
    const fourth = shared.into_value();
    const fixed = new Counter { count: 42 };
    // 15 + 22 + 22 + 22 + 22 - (42 + 19) = 42
    return first + second + third + fourth + fifth - (fixed.get() + 19);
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

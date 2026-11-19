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

#[test]
fn supports_inherent_impl_methods_associated_functions_and_generics() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
interface Scorer {
    fn score(self: &Self) -> i32;
}
struct Point { x: i32, y: i32 }
impl Scorer for Point {
    fn score(self: &Self) -> i32 { return 100; }
}
impl Point {
    pub fn origin() -> Self { return new Point { x: 1, y: 2 }; }
    pub fn sum(self: &Self) -> i32 { return self.x + self.y; }
    pub fn into_sum(self: Self) -> i32 { return self.x + self.y; }
    pub fn scale(self: &mut Self, factor: i32) -> void {
        self.x *= factor;
        self.y *= factor;
    }
    fn module_val(self: &Self) -> i32 { return self.x; }
    private fn priv_val(self: &Self) -> i32 { return self.y; }
    pub fn score(self: &Self) -> i32 { return 7; }
}
impl Point {
    pub fn make_scaled(factor: i32) -> Self {
        var base = Self.origin();
        base.scale(factor);
        return base;
    }
    pub fn doubled(self: &Self) -> i32 {
        return self.sum() * 2 + self.module_val() - self.priv_val();
    }
}
struct Pair<T> { first: T, second: T }
impl<T> Pair<T> {
    pub fn make(first: T, second: T) -> Self {
        return new Pair<T> { first: move first, second: move second };
    }
    pub fn first_ref(self: &Self) -> &T { return &self.first; }
}
struct Boxed<T> { value: T }
impl<T> Boxed<T> {
    pub fn make(value: T) -> Self { return new Boxed<T> { value: move value }; }
    pub fn unwrap(self: Self) -> T { return move self.value; }
}
fn peek<T>(pair: &Pair<T>) -> &T { return pair.first_ref(); }
fn main() -> i32 {
    var point = Point.make_scaled(2);
    const exclusive = &mut point;
    const a = exclusive.doubled();
    const shared: &Point = &point;
    const b = Point.sum(&point) + Point.origin().into_sum() + shared.sum();
    const prec = point.score() + Scorer.score::<Point>(&point) - 96;
    const pr = Pair::<i32>.make(5, 6);
    const generic_part = *peek::<i32>(&pr) + *pr.first_ref() + Boxed::<i32>.make(2).unwrap();
    // a(10) + b(15) + prec(11) + generic_part(12) - 6 = 42
    return a + b + prec + generic_part - 6;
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
fn enforces_inherent_impl_visibility_ownership_and_diagnostics() {
    let workspace = Workspace::new("zeo-generics");
    let write = |rel: &str, text: &str| {
        let path = workspace.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        common::write_source(path, text).unwrap();
    };
    let package = |name: &str| {
        format!(
            "manifest-version = 1\n[package]\nname = '{name}'\nversion = '0.1.0'\nsource-root = 'src'\n"
        )
    };
    write("models/package.toml", &package("models"));
    write(
        "relay/package.toml",
        &(package("relay") + "[dependencies]\nmodels = { path = '../models' }\n"),
    );
    write(
        "app/package.toml",
        &(package("app")
            + "[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\nrelay = { path = '../relay' }\n"),
    );
    write(
        "models/src/model.zeo",
        r#"
pub struct Item { value: i32 }
impl Item {
    pub fn make(value: i32) -> Self { return new Item { value: value }; }
    pub fn get(self: &Self) -> i32 { return self.value + self.priv_bias(); }
    fn module_bias(self: &Self) -> i32 { return self.value + 1; }
    private fn priv_bias(self: &Self) -> i32 { return 1; }
}
"#,
    );
    write(
        "models/src/helper.zeo",
        "pub fn via_module(item: &Item) -> i32 { return item.module_bias(); }",
    );
    write(
        "relay/src/relay.zeo",
        r#"
use models;
pub fn forward(v: i32) -> models.Item { return models.Item.make(v); }
pub fn mod_value(v: i32) -> i32 {
    const item = models.Item.make(v);
    return models.via_module(&item);
}
"#,
    );
    write(
        "app/src/main.zeo",
        r#"
use relay;
fn main() -> i32 {
    const item = relay.forward(20);
    return item.get() + relay.mod_value(20);
}
"#,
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
    let build = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .arg("-o")
        .arg(workspace.0.join("out.exe"))
        .arg("--locked")
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(
        Command::new(workspace.0.join("out.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );

    write(
        "app/src/main.zeo",
        "use relay; fn main() -> i32 { const item = relay.forward(1); return item.module_bias(); }",
    );
    let hidden_module = common::zeo_bin()
        .arg("check")
        .arg(&manifest)
        .arg("--locked")
        .output()
        .unwrap();
    assert!(
        !hidden_module.status.success()
            && String::from_utf8_lossy(&hidden_module.stderr).contains("no visible method"),
        "{}",
        String::from_utf8_lossy(&hidden_module.stderr)
    );

    write(
        "app/src/main.zeo",
        "use relay; fn main() -> i32 { const item = relay.forward(1); return item.get(); }",
    );
    write(
        "relay/src/relay.zeo",
        "use models; impl models.Item { pub fn hack(self: &Self) -> i32 { return 1; } } pub fn forward(v: i32) -> models.Item { return models.Item.make(v); } pub fn mod_value(v: i32) -> i32 { return v; }",
    );
    let foreign_impl = common::zeo_bin()
        .arg("check")
        .arg(&manifest)
        .arg("--locked")
        .output()
        .unwrap();
    assert!(
        !foreign_impl.status.success()
            && String::from_utf8_lossy(&foreign_impl.stderr)
                .contains("inherent implementation requires a type owned by this package"),
        "{}",
        String::from_utf8_lossy(&foreign_impl.stderr)
    );

    write(
        "relay/src/relay.zeo",
        "use models; pub fn forward(v: i32) -> models.Item { return models.Item.make(v); } pub fn mod_value(v: i32) -> i32 { return v; }",
    );
    write(
        "models/src/helper.zeo",
        "pub fn via_module(item: &Item) -> i32 { return item.priv_bias(); }",
    );
    let hidden_private = common::zeo_bin()
        .arg("check")
        .arg(&manifest)
        .arg("--locked")
        .output()
        .unwrap();
    assert!(
        !hidden_private.status.success()
            && String::from_utf8_lossy(&hidden_private.stderr).contains("no visible method"),
        "{}",
        String::from_utf8_lossy(&hidden_private.stderr)
    );

    for (source, expected) in [
        (
            "impl i32 { fn bad(self: Self) -> i32 { return self; } } fn main() -> i32 { return 0; }",
            "inherent implementation requires a type owned by this package",
        ),
        (
            "struct Point { x: i32 } impl Point { fn same(self: &Self) -> i32 { return self.x; } } impl Point { fn same(self: &Self) -> i32 { return self.x; } } fn main() -> i32 { return 0; }",
            "duplicate inherent method",
        ),
        (
            "struct Point { x: i32 } impl Point { type Item = i32; } fn main() -> i32 { return 0; }",
            "require an interface implementation",
        ),
        (
            "struct Point { x: i32 } impl Point { const N: i32 = 1; } fn main() -> i32 { return 0; }",
            "require an interface implementation",
        ),
        (
            "interface I { fn get(self: &Self) -> i32; } struct Point { x: i32 } impl I for Point { pub fn get(self: &Self) -> i32 { return self.x; } } fn main() -> i32 { return 0; }",
            "inherit interface visibility",
        ),
        (
            "struct Point { x: i32 } pub impl Point { fn ok(self: &Self) -> i32 { return self.x; } } fn main() -> i32 { return 0; }",
            "visibility modifiers belong on inherent methods",
        ),
        (
            "struct Point { x: i32 } impl Point { fn origin() -> Self { return new Point { x: 0 }; } } fn main() -> i32 { const p = Point.origin(); return p.origin().x; }",
            "no visible method",
        ),
    ] {
        let single = Workspace::new("zeo-generics");
        let output = single.compile(source, "emit-c");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(expected),
            "expected '{expected}' for:\n{source}\ngot:\n{stderr}"
        );
    }
}

#[test]
fn supports_builtin_copy_generic_bound_and_rejects_noncopy_types() {
    let workspace = Workspace::new("zeo-generics");
    let result = workspace.compile(
        r#"
use std;

struct Pair { a: i32, b: i32 }
struct Wrapper<T: Copy> { val: T }

fn vec_push<T: Copy>(vec: &mut VectorStorage<T>, value: T) -> bool {
    const length = std.storage.len(&*vec);
    const cap = std.storage.capacity(&*vec);
    if length == cap {
        const next: usize = if cap > 0 { cap + cap } else { 4 };
        match std.storage.grow(&mut *vec, next) {
            Result.Ok => {}
            Result.Err(_) => return false,
        }
    }
    return match std.storage.push(&mut *vec, value) {
        Result.Ok => true,
        Result.Err(_) => false,
    };
}

fn vec_end<T: Copy>(vec: VectorStorage<T>) -> void {
    var owned = move vec;
    std.storage.clear(&mut owned);
    std.storage.end(move owned);
}

fn copy_twice<T: Copy>(x: T) -> (T, T) {
    return (x, x);
}

fn forward_copy<T: Copy>(x: T) -> T {
    const p = copy_twice::<T>(x);
    return p.0;
}

fn work() -> Result<i32, AllocError> {
    var heap = std.mem.heap();
    defer std.mem.end(move heap);
    var v_i32 = try std.storage.heap(i32, &heap, 1);
    var v_pair = match std.storage.heap(Pair, &heap, 1) {
        Result.Ok(v) => move v,
        Result.Err(e) => {
            vec_end::<i32>(move v_i32);
            return Result.Err(e);
        }
    };
    if !vec_push::<i32>(&mut v_i32, 10) || !vec_push::<i32>(&mut v_i32, 12) {
        vec_end::<i32>(move v_i32);
        vec_end::<Pair>(move v_pair);
        return Result.Ok(1);
    }
    if !vec_push::<Pair>(&mut v_pair, new Pair { a: 7, b: 8 }) {
        vec_end::<i32>(move v_i32);
        vec_end::<Pair>(move v_pair);
        return Result.Ok(2);
    }
    const sum_i32 = *std.storage.get(&v_i32, 0) + *std.storage.get(&v_i32, 1);
    const pair_sum = std.storage.get(&v_pair, 0).a + std.storage.get(&v_pair, 0).b;
    const w = new Wrapper<i32> { val: forward_copy::<i32>(5) };
    vec_end::<i32>(move v_i32);
    vec_end::<Pair>(move v_pair);
    return Result.Ok(sum_i32 + pair_sum + w.val);
}

fn main() -> i32 {
    return match work() {
        Result.Ok(v) => v,
        Result.Err(_) => 99,
    };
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

    for (source, expected) in [
        (
            "resource struct R { x: i32 } fn id<T: Copy>(x: T) -> T { return x; } fn main() -> i32 { const r = new R { x: 1 }; const r2 = id::<R>(move r); unsafe { std.ownership.assume_released(move r2); } return 0; }",
            "Copy requires a copyable value type",
        ),
        (
            "fn id<T: Copy>(x: T) -> T { return x; } fn main() -> i32 { var b = [std.region.storage(i32); 1]; var v = std.storage.fixed(&mut b); const v2 = id::<VectorStorage<i32>>(move v); std.storage.end(move v2); return 0; }",
            "Copy requires a copyable value type",
        ),
        (
            "fn id<T: Copy>(x: T) -> T { return x; } fn main() -> i32 { const a = std.atomic.i32(1); const b = id::<AtomicI32>(a); return std.atomic.load(&b); }",
            "Copy requires a copyable value type",
        ),
        (
            "fn id<T: Copy>(x: T) -> T { return x; } fn bad(r: &i32) -> i32 { _ = id::<&i32>(r); return 0; } fn main() -> i32 { return 0; }",
            "Copy requires a copyable value type",
        ),
        (
            "fn id<T: Copy>(x: T) -> T { return x; } fn bad(r: Result<i32, i32>) -> i32 { _ = id::<Result<i32, i32>>(r); return 0; } fn main() -> i32 { return 0; }",
            "generic type arguments currently require values without pending Results",
        ),
        (
            "resource struct R { x: i32 } struct Wrapper<T: Copy> { val: T } fn bad(w: Wrapper<R>) -> i32 { unsafe { std.ownership.assume_released(move w); } return 0; } fn main() -> i32 { return 0; }",
            "Copy requires a copyable value type",
        ),
        (
            "fn need_copy<T: Copy>(x: T) -> T { return x; } fn outer<U>(x: &U) -> i32 { return 0; } fn bad<U>(x: U) -> U { return need_copy::<U>(move x); } fn main() -> i32 { return 0; }",
            "Copy requires a copyable value type",
        ),
        (
            "fn id<T: Copy + AsyncTask>(x: T) -> i32 { return 0; } fn main() -> i32 { return 0; }",
            "AsyncTask cannot be combined with Copy",
        ),
        (
            "struct Hold<'a> { s: Slice<'a> } fn need_copy<T: Copy>(x: T) -> T { return x; } fn bad<'a>(h: Hold<'a>) -> i32 { _ = need_copy::<Hold<'a>>(h); return 0; } fn main() -> i32 { return 0; }",
            "Copy requires a copyable value type",
        ),
    ] {
        let single = Workspace::new("zeo-generics");
        let output = single.compile(source, "emit-c");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(expected),
            "expected '{expected}' for:\n{source}\ngot:\n{stderr}"
        );
    }
}

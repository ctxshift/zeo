use super::GenericsExt;
use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn distinguishes_file_private_interface_identities() {
    let workspace = Workspace::new("zeo-generics");
    for (file, name, number) in [("a.zeo", "one", 19), ("b.zeo", "two", 23)] {
        common::write_source(
            workspace.0.join(file),
            format!(
                r"
private interface I {{ fn read(value: &Self) -> i32; }}
impl I for i32 {{ fn read(value: &Self) -> i32 {{ return *value; }} }}
private fn get<T: I>(value: &T) -> i32 {{ return T.read(value); }}
fn {name}() -> i32 {{ const value = {number}; return get::<i32>(&value); }}
"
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
        r"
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
    const value = Counter { value: 20 };
    if relay::<Counter>(&value) != 20 { return 1; }
    return score::<Counter>(&value);
}
",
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
        r"
private fn adjustment() -> i32 { return 21; }
pub interface Source {
    type Item = i32;
    const OFFSET: i32 = 1;
    fn get(value: &Self) -> Self.Item;
    fn consume(value: Self.Item) -> i32;
    fn score(value: &Self) -> i32 { return Self.consume(Self.get(value)) + Self.OFFSET + adjustment(); }
}
pub fn score<T: Source>(value: &T) -> i32 { return T.score(value); }
",
    );
    let body = r"
private fn adjustment() -> i32 { return 999; }
struct Wrapper { inner: models.Value }
impl contracts.Source for Wrapper {
    fn get(value: &Self) -> Self.Item { return (*value).inner.value; }
    fn consume(value: Self.Item) -> i32 { return value; }
}
fn main() -> i32 {
    const value = Wrapper { inner: models.Value { value: 20 } };
    return contracts.score::<Wrapper>(&value);
}
";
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
        r"
use contracts; use models;
impl contracts.Source for models.Value {
    fn get(value: &Self) -> Self.Item { return (*value).value; }
    fn consume(value: Self.Item) -> i32 { return value; }
}
fn main() -> i32 { return 0; }
",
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
        r"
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
",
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
        r"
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
    const a = A { value: 19 };
    const b = B { value: 23 };
    if Left.read::<A>(&a) != read::<A>(&a) { return 1; }
    return choose::<A>(&a) + (&b).read();
}
",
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
    let result = workspace.compile(
        r"
interface Add { fn add(left: Self, right: Self) -> Self; }
impl Add for i32 { fn add(left: Self, right: Self) -> Self { return left + right + 1; } }
struct Value { number: i32 }
impl Add for Value {
    fn add(left: Self, right: Self) -> Self { return Value { number: left.number + right.number }; }
}
fn sum<T: Add>(left: T, right: T) -> T { return move left + move right; }
fn both<T: Add>(left: T, right: T, ordinary: i32) -> (T, i32) {
    return (move left + move right, ordinary + 1);
}
fn main() -> i32 {
    const value = sum::<Value>(Value { number: 20 }, Value { number: 22 });
    if value.number != 42 { return 1; }
    const pair = both::<i32>(19, 21, 0);
    return pair.0 + pair.1;
}
",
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
        r"
interface Advance { fn advance(value: Self) -> Self; fn finish(value: Self) -> i32; }
struct Value { number: i32 }
impl Advance for Value {
    fn advance(value: Self) -> Self { return Value { number: value.number + 1 }; }
    fn finish(value: Self) -> i32 { return value.number; }
}
fn chain<T: Advance>(value: T) -> i32 { return (move value).advance().advance().finish(); }
fn main() -> i32 { return chain::<Value>(Value { number: 40 }); }
",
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
        r"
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
    var counter = Counter { count: 10 };
    counter.add(5);
    const first = counter.get();
    const exclusive = &mut counter;
    exclusive.add(7);
    const second = exclusive.get();
    const fifth = exclusive.into_value();
    const shared: &Counter = &counter;
    const third = shared.get();
    const fourth = shared.into_value();
    const fixed = Counter { count: 42 };
    // 15 + 22 + 22 + 22 + 22 - (42 + 19) = 42
    return first + second + third + fourth + fifth - (fixed.get() + 19);
}
",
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
        r"
interface Scorer {
    fn score(self: &Self) -> i32;
}
struct Point { x: i32, y: i32 }
impl Scorer for Point {
    fn score(self: &Self) -> i32 { return 100; }
}
impl Point {
    pub fn origin() -> Self { return Point { x: 1, y: 2 }; }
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
        return Pair::<T> { first: move first, second: move second };
    }
    pub fn first_ref(self: &Self) -> &T { return &self.first; }
}
struct Boxed<T> { value: T }
impl<T> Boxed<T> {
    pub fn make(value: T) -> Self { return Boxed::<T> { value: move value }; }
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
",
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
        r"
pub struct Item { value: i32 }
impl Item {
    pub fn make(value: i32) -> Self { return Item { value: value }; }
    pub fn get(self: &Self) -> i32 { return self.value + self.priv_bias(); }
    fn module_bias(self: &Self) -> i32 { return self.value + 1; }
    private fn priv_bias(self: &Self) -> i32 { return 1; }
}
",
    );
    write(
        "models/src/helper.zeo",
        "pub fn via_module(item: &Item) -> i32 { return item.module_bias(); }",
    );
    write(
        "relay/src/relay.zeo",
        r"
use models;
pub fn forward(v: i32) -> models.Item { return models.Item.make(v); }
pub fn mod_value(v: i32) -> i32 {
    const item = models.Item.make(v);
    return models.via_module(&item);
}
",
    );
    write(
        "app/src/main.zeo",
        r"
use relay;
fn main() -> i32 {
    const item = relay.forward(20);
    return item.get() + relay.mod_value(20);
}
",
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
            "struct Point { x: i32 } impl Point { fn origin() -> Self { return Point { x: 0 }; } } fn main() -> i32 { const p = Point.origin(); return p.origin().x; }",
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
        r"
use intrinsic;

struct Pair { a: i32, b: i32 }
struct Wrapper<T: Copy> { val: T }

fn vec_push<T: Copy>(vec: &mut VectorStorage<T>, value: T) -> bool {
    const length = intrinsic.storage.len(&*vec);
    const cap = intrinsic.storage.capacity(&*vec);
    if length == cap {
        const next: usize = if cap > 0 { cap + cap } else { 4 };
        match intrinsic.storage.grow(&mut *vec, next) {
            Result.Ok => {}
            Result.Err(_) => return false,
        }
    }
    return match intrinsic.storage.push(&mut *vec, value) {
        Result.Ok => true,
        Result.Err(_) => false,
    };
}

fn vec_end<T: Copy>(vec: VectorStorage<T>) -> void {
    var owned = move vec;
    intrinsic.storage.clear(&mut owned);
    intrinsic.storage.end(move owned);
}

fn copy_twice<T: Copy>(x: T) -> (T, T) {
    return (x, x);
}

fn forward_copy<T: Copy>(x: T) -> T {
    const p = copy_twice::<T>(x);
    return p.0;
}

fn work() -> Result<i32, AllocError> {
    var heap = intrinsic.mem.heap();
    defer intrinsic.mem.end(move heap);
    var v_i32 = try intrinsic.storage.heap(i32, &heap, 1);
    var v_pair = match intrinsic.storage.heap(Pair, &heap, 1) {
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
    if !vec_push::<Pair>(&mut v_pair, Pair { a: 7, b: 8 }) {
        vec_end::<i32>(move v_i32);
        vec_end::<Pair>(move v_pair);
        return Result.Ok(2);
    }
    const sum_i32 = *intrinsic.storage.get(&v_i32, 0) + *intrinsic.storage.get(&v_i32, 1);
    const pair_sum = intrinsic.storage.get(&v_pair, 0).a + intrinsic.storage.get(&v_pair, 0).b;
    const w = Wrapper::<i32> { val: forward_copy::<i32>(5) };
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
",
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
            "resource struct R { x: i32 } fn id<T: Copy>(x: T) -> T { return x; } fn main() -> i32 { const r = R { x: 1 }; const r2 = id::<R>(move r); unsafe { intrinsic.ownership.assume_released(move r2); } return 0; }",
            "Copy requires a copyable value type",
        ),
        (
            "fn id<T: Copy>(x: T) -> T { return x; } fn main() -> i32 { var b = [intrinsic.region.storage(i32); 1]; var v = intrinsic.storage.fixed(&mut b); const v2 = id::<VectorStorage<i32>>(move v); intrinsic.storage.end(move v2); return 0; }",
            "Copy requires a copyable value type",
        ),
        (
            "fn id<T: Copy>(x: T) -> T { return x; } fn main() -> i32 { const a = intrinsic.atomic.i32(1); const b = id::<AtomicI32>(a); return intrinsic.atomic.load(&b); }",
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
            "resource struct R { x: i32 } struct Wrapper<T: Copy> { val: T } fn bad(w: Wrapper<R>) -> i32 { unsafe { intrinsic.ownership.assume_released(move w); } return 0; } fn main() -> i32 { return 0; }",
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

#[test]
fn supports_builtin_eq_ord_and_derived_comparisons() {
    let workspace = Workspace::new("zeo-generics-eq-ord");
    std::fs::create_dir_all(workspace.0.join("src/net")).unwrap();
    std::fs::create_dir_all(workspace.0.join("src/app")).unwrap();
    common::write_source(
        workspace.0.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'cmp-app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    common::write_source(
        workspace.0.join("src/net/types.zeo"),
        r"
pub repr(transparent) derive(Eq, Ord) struct Port(private u16);
pub fn make_port(raw: u16) -> Port { return Port(raw); }
pub derive(Eq, Ord) struct Pair<T, U>(pub T, pub U);
pub derive(Eq, Ord) enum Msg<T> {
    Empty,
    Code(u16),
    Named { pub tag: u8, pub val: T },
}
pub fn msg_empty() -> Msg<Port> { return Msg.Empty; }
pub fn msg_code(code: u16) -> Msg<Port> { return Msg.Code(code); }
pub fn msg_named(tag: u8, val: Port) -> Msg<Port> { return Msg.Named { tag, val }; }
",
    )
    .unwrap();
    common::write_source(
        workspace.0.join("src/app/main.zeo"),
        r#"
use net;

derive(Eq, Ord) struct NamedPoint { pub x: i32, pub y: i32 }
derive(Eq, Ord) struct Empty {}
derive(Eq, Ord) repr(C, packed) struct PackedHeader { pub tag: u8, pub seq: u32 }
derive(Eq) struct Score { pub v: f64 }
derive(Eq, Ord) enum Alg { Sha256, Blake3 }
derive(Eq, Ord) enum SingleUnit { Only }
derive(Eq, Ord) enum SinglePayload { Val(i32) }
derive(Eq, Ord) struct Fixed<T, comptime N: usize> { pub items: [T; N] }
derive(Eq, Ord) enum LocalMsg<T> {
    Empty,
    Code(u16),
    Named { pub tag: u8, pub val: T },
}

struct Rational { pub num: i64, pub den: i64 }
impl Eq for Rational {
    fn eq(left: &Self, right: &Self) -> bool {
        return left.num * right.den == right.num * left.den;
    }
}
impl Ord for Rational {
    fn cmp(left: &Self, right: &Self) -> Order {
        const l = left.num * right.den;
        const r = right.num * left.den;
        if l < r { return Order.Less; }
        if l > r { return Order.Greater; }
        return Order.Equal;
    }
}

resource struct Handle { pub fd: i32 }
impl Eq for Handle {
    fn eq(left: &Self, right: &Self) -> bool { return left.fd == right.fd; }
}
impl Handle {
    pub fn close(h: Self) -> void {
        unsafe { intrinsic.ownership.assume_released(move h); }
    }
}

fn same<T: Eq>(a: &T, b: &T) -> bool { return *a == *b; }
fn same_ref<T: Eq>(a: &T, b: &T) -> bool { return a == b; }
fn min_val<T: Ord + Copy>(a: T, b: T) -> T {
    if a < b { return a; }
    return b;
}
fn less_ref<T: Ord>(a: &T, b: &T) -> bool { return *a < *b; }

fn main() -> i32 {
    var p = net.make_port(80);
    const q = net.make_port(443);
    if !(p == net.make_port(80)) || p != net.make_port(80) { return 1; }
    if !(p < q && p <= q && q > p && q >= p) { return 2; }
    if !(net.make_port(80) == net.make_port(80) && net.make_port(80) < net.make_port(443)) { return 3; }
    p = net.make_port(99);
    if p != net.make_port(99) { return 4; }

    const e1 = Empty {};
    const e2 = Empty {};
    if !(e1 == e2 && e1 <= e2 && !(e1 < e2)) { return 5; }

    const pt1 = NamedPoint { x: 1, y: 2 };
    const pt2 = NamedPoint { x: 1, y: 5 };
    if !(pt1 == NamedPoint { x: 1, y: 2 } && pt1 < pt2) { return 6; }

    const pk1 = PackedHeader { tag: 1, seq: 10 };
    const pk2 = PackedHeader { tag: 1, seq: 20 };
    if !(pk1 == PackedHeader { tag: 1, seq: 10 } && pk1 < pk2) { return 7; }

    const sc1 = Score { v: 1.5 };
    const sc2 = Score { v: 1.5 };
    if !(sc1 == sc2) { return 8; }

    if !(Alg.Sha256 == Alg.Sha256 && Alg.Sha256 < Alg.Blake3) { return 9; }
    if !(SingleUnit.Only == SingleUnit.Only && !(SingleUnit.Only < SingleUnit.Only)) { return 10; }
    if !(SinglePayload.Val(3) == SinglePayload.Val(3) && SinglePayload.Val(3) < SinglePayload.Val(9)) { return 11; }

    const m1: net.Msg<net.Port> = net.msg_empty();
    const m2: net.Msg<net.Port> = net.msg_code(10);
    const m3: net.Msg<net.Port> = net.msg_named(1, net.make_port(80));
    const m4: net.Msg<net.Port> = net.msg_named(1, net.make_port(443));
    const lm1: LocalMsg<net.Port> = LocalMsg.Empty;
    const lm2: LocalMsg<net.Port> = LocalMsg.Named { tag: 1, val: net.make_port(80) };
    if !(m1 == net.msg_empty() && m1 < m2 && m2 < m3 && m3 < m4 && lm1 < lm2) { return 12; }

    const half = Rational { num: 1, den: 2 };
    const two_fourths = Rational { num: 2, den: 4 };
    const third = Rational { num: 1, den: 3 };
    if !(half == two_fourths && third < half) { return 13; }

    const h1 = Handle { fd: 7 };
    const h2 = Handle { fd: 7 };
    if !(h1 == h2) {
        Handle.close(move h1);
        Handle.close(move h2);
        return 14;
    }
    Handle.close(move h1);
    Handle.close(move h2);

    if !(false < true && true == true) { return 15; }
    if !("alpha" == "alpha" && "alpha" < "beta" && "beta" > "alpha") { return 16; }
    if !(Order.Less < Order.Equal && Order.Equal < Order.Greater && Order.Equal == Order.Equal) { return 17; }

    var b1: [u8; 16] = [0; 16];
    var f1 = intrinsic.mem.fixed(&mut b1);
    defer intrinsic.mem.end(move f1);
    var b2: [u8; 16] = [0; 16];
    var f2 = intrinsic.mem.fixed(&mut b2);
    defer intrinsic.mem.end(move f2);
    const s1 = match intrinsic.text.copy(&mut f1, "alpha") {
        Result.Ok(s) => move s,
        Result.Err(_) => { return 18; }
    };
    defer intrinsic.text.release(move s1);
    const s2 = match intrinsic.text.copy(&mut f2, "beta") {
        Result.Ok(s) => move s,
        Result.Err(_) => { return 19; }
    };
    defer intrinsic.text.release(move s2);
    if !(&s1 == &s1 && s1 == s1 && s1 < s2 && same::<OwnedString>(&s1, &s1) && less_ref::<OwnedString>(&s1, &s2)) {
        return 20;
    }

    const i_a: i32 = 10;
    const i_b: i32 = 20;
    const f_a: f64 = 2.5;
    const txt_a: Text = "aaa";
    const txt_b: Text = "bbb";
    const ord_a = Order.Less;
    const ord_b = Order.Greater;
    if !(same::<i32>(&i_a, &i_a) && same_ref::<i32>(&i_a, &i_a) && min_val::<i32>(i_b, i_a) == 10) { return 21; }
    if !(same::<f64>(&f_a, &f_a)) { return 22; }
    if !(same::<Text>(&txt_a, &txt_a) && less_ref::<Text>(&txt_a, &txt_b)) { return 23; }
    if !(same::<Order>(&ord_a, &ord_a) && less_ref::<Order>(&ord_a, &ord_b)) { return 24; }
    if !(same::<net.Port>(&p, &p) && same_ref::<net.Port>(&p, &p) && min_val::<net.Port>(q, p) == p) { return 25; }
    if !(same::<Rational>(&half, &two_fourths) && less_ref::<Rational>(&third, &half)) { return 26; }

    const pair1 = net.Pair::<net.Port, i32>(net.make_port(1), 2);
    const pair2 = net.Pair::<net.Port, i32>(net.make_port(1), 5);
    if !(same::<net.Pair<net.Port, i32>>(&pair1, &pair1) && min_val::<net.Pair<net.Port, i32>>(pair2, pair1) == pair1) { return 27; }

    const tup1 = (net.make_port(1), 2);
    const tup2 = (net.make_port(1), 3);
    if !(same::<(net.Port, i32)>(&tup1, &tup1) && less_ref::<(net.Port, i32)>(&tup1, &tup2)) { return 28; }

    const fx1 = Fixed::<net.Port, 2> { items: [net.make_port(1), net.make_port(2)] };
    const fx2 = Fixed::<net.Port, 2> { items: [net.make_port(1), net.make_port(3)] };
    if !(fx1 == Fixed::<net.Port, 2> { items: [net.make_port(1), net.make_port(2)] } && fx1 < fx2) { return 29; }

    const o1: Option<net.Port> = Option.Some(net.make_port(80));
    const o2: Option<net.Port> = Option.None;
    if !(same::<Option<net.Port>>(&o1, &o1) && !same::<Option<net.Port>>(&o1, &o2)) { return 30; }

    return 42;
}
"#,
    )
    .unwrap();
    let executable = workspace
        .0
        .join(format!("cmp-app{}", std::env::consts::EXE_SUFFIX));
    let build = common::zeo_bin()
        .arg("build")
        .arg(workspace.0.join("package.toml"))
        .args(["--target", "app", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn rejects_invalid_derive_and_comparison_uses() {
    for (source, expected) in [
        (
            "struct Raw { x: i32 } fn main() -> i32 { const a = Raw { x: 1 }; if a == a { return 1; } return 0; }",
            "does not implement Eq",
        ),
        (
            "derive(Eq) struct OnlyEq(i32); fn main() -> i32 { if OnlyEq(1) < OnlyEq(2) { return 1; } return 0; }",
            "does not implement Ord",
        ),
        (
            "derive(Ord) struct Score(f64); fn main() -> i32 { return 0; }",
            "does not implement Ord",
        ),
        (
            "struct Raw { x: i32 } derive(Eq) struct Wrap(Raw); fn main() -> i32 { return 0; }",
            "does not implement Eq",
        ),
        (
            "derive(Eq) resource struct Handle(i32); fn main() -> i32 { return 0; }",
            "derive cannot be used on resource structs",
        ),
        (
            "derive(Eq) enum Bag { Str(OwnedString) } fn main() -> i32 { return 0; }",
            "resource",
        ),
        (
            "derive(Eq) struct Dup(i32); impl Eq for Dup { fn eq(left: &Self, right: &Self) -> bool { return true; } } fn main() -> i32 { return 0; }",
            "overlapping interface implementation",
        ),
        (
            "impl Eq for i32 { fn eq(left: &Self, right: &Self) -> bool { return true; } } fn main() -> i32 { return 0; }",
            "implementation package must own",
        ),
        (
            "resource struct H(i32); impl Eq for H { fn eq(left: &Self, right: &Self) -> bool { return left.0 == right.0; } } fn main() -> i32 { if H(1) == H(2) { return 1; } return 0; }",
            "cannot compare temporary resource value",
        ),
        (
            "derive(Eq) struct P(i32); fn main() -> i32 { const p = P(1); const r = &p; if r == p { return 1; } return 0; }",
            "does not implement Eq",
        ),
        (
            "derive() struct Bad(i32); fn main() -> i32 { return 0; }",
            "at least one interface",
        ),
        (
            "derive(Foo) struct Bad(i32); fn main() -> i32 { return 0; }",
            "unknown derive option",
        ),
        (
            "derive(Eq, Eq) struct Bad(i32); fn main() -> i32 { return 0; }",
            "duplicate derive option",
        ),
        (
            "derive(Eq) derive(Ord) struct Bad(i32); fn main() -> i32 { return 0; }",
            "duplicate derive modifier",
        ),
        (
            "repr(transparent) derive(Eq) fn f() -> void {} fn main() -> i32 { return 0; }",
            "requires a struct",
        ),
        (
            "derive(Eq) fn f() -> void {} fn main() -> i32 { return 0; }",
            "requires a struct or enum",
        ),
        (
            "struct Raw { x: i32 } fn same<T: Eq>(a: &T, b: &T) -> bool { return *a == *b; } fn main() -> i32 { const a = Raw { x: 1 }; if same::<Raw>(&a, &a) { return 1; } return 0; }",
            "type does not implement required interface 'Eq'",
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

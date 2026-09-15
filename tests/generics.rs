use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo generics {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn compile(&self, source: &str, command: &str) -> Output {
        let input = self.0.join("main.lang");
        std::fs::write(&input, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn specializes_constrained_functions_and_value_parameters() {
    let workspace = Workspace::new();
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
        let workspace = Workspace::new();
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
    let workspace = Workspace::new();
    let result = workspace.compile(
        r#"
resource struct Handle { value: i32 }
interface Finish { fn finish(value: Self) -> i32; }
impl Finish for Handle {
    fn finish(value: Self) -> i32 {
        const result = value.value;
        unsafe { ownership.assume_released(move value); }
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
        let workspace = Workspace::new();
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
    let workspace = Workspace::new();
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
        let workspace = Workspace::new();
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
    let workspace = Workspace::new();
    for (file, name, number) in [("a.lang", "one", 19), ("b.lang", "two", 23)] {
        std::fs::write(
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
    std::fs::write(
        workspace.0.join("main.lang"),
        "fn main() -> i32 { return one() + two(); }",
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let workspace = Workspace::new();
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
    let workspace = Workspace::new();
    let write = |path: &str, text: &str| {
        let path = workspace.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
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
        "models/src/model.lang",
        "pub struct Value { pub value: i32 }",
    );
    write(
        "contracts/src/api.lang",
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
        "app/src/main.lang",
        &("use contracts; use models;".to_owned() + body),
    );
    let manifest = workspace.0.join("app/package.toml");
    let lock = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        write("app/src/main.lang", &(imports.to_owned() + body));
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        "app/src/main.lang",
        r#"
use contracts; use models;
impl contracts.Source for models.Value {
    fn get(value: &Self) -> Self.Item { return (*value).value; }
    fn consume(value: Self.Item) -> i32 { return value; }
}
fn main() -> i32 { return 0; }
"#,
    );
    let rejected = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        let workspace = Workspace::new();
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
    let workspace = Workspace::new();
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

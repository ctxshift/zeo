use super::GenericsExt;
use crate::common::{self, Workspace};
use std::fmt::Write as _;
use std::process::Command;

#[test]
fn generates_records_from_authorized_schemas() {
    let workspace = Workspace::new("zeo-generics");
    let output = workspace.compile(
        r"
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Generated = reflect.record(Shape);
fn main() -> i32 {
    const value = Generated { x: 19, y: 23 };
    return value.x + value.y;
}
",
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
    common::write_source(workspace.0.join("model/lib.zeo"), "pub struct Secret { private value: i32, private other: bool } pub schema Public = reflect.select(reflect.fields(Secret), value);").unwrap();
    let source = workspace.0.join("main.zeo");
    let compile = |body: &str| {
        common::write_source(&source, body).unwrap();
        common::zeo_bin()
            .arg("build")
            .arg(&workspace.0)
            .arg("-o")
            .arg(workspace.0.join("out.exe"))
            .output()
            .unwrap()
    };
    let output = compile(
        "use model; comptime struct View = reflect.record(model.Public); fn main() -> i32 { const value = View { value: 42 }; return value.value; }",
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
            "use model; comptime struct View = reflect.record(model.Public); fn main() -> i32 { const value = View { value: true }; return 0; }",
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
        r"
struct Inner { value: i32 }
struct Source { inner: Inner }
schema Shape = reflect.fields(Intermediate);
comptime struct Final = reflect.record(Shape);
comptime struct Intermediate = reflect.record(reflect.fields(Source));
fn identity<T>(value: T) -> T { return move value; }
fn main() -> i32 {
    const value = identity::<Final>(Final { inner: Inner { value: 42 } });
    return value.inner.value;
}
",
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
        let _ = writeln!(
            source,
            "struct Source{module} {{ {fields} }} schema S{module} = reflect.fields(Source{module}); comptime struct R{module} = reflect.record(S{module});"
        );
        for field in 0..16 {
            let _ = writeln!(
                source,
                "comptime fn project{module}_{field}(value: &R{module}) -> i32 = reflect.project(S{module}, field{field});"
            );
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
    let nested = workspace.compile("struct Seed { x: i32 } struct Source { inner: Generated } schema S = reflect.fields(Source); comptime struct Generated = reflect.record(reflect.fields(Seed)); comptime struct View = reflect.record(S); fn main() -> i32 { const value = View { inner: Generated { x: 42 } }; return value.inner.x; }", "emit-c");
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
    common::write_source(&source, &baseline).unwrap();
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
    common::write_source(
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
        let _ = writeln!(
            source,
            "struct T{i} {{ left: T{}, right: T{} }}",
            i - 1,
            i - 1
        );
    }
    source.push_str("schema Shape = reflect.fields(T10); fn main() -> i32 { return 0; }");
    let input = workspace.0.join("main.zeo");
    common::write_source(&input, source).unwrap();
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
        r"
struct Source { x: i32, y: i32 }
schema Shape = reflect.fields(Source);
comptime struct Packet = reflect.record(Shape);
comptime fn total(value: &Packet) -> i32 = reflect.sum(Shape);
fn main() -> i32 { const packet = Packet { x: 19, y: 23 }; return total(&packet); }
",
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
        r"
struct Data { value: i32 }
schema Shape = reflect.fields(Data);
comptime fn borrow<'a>(value: &'a Data) -> &'a i32 = reflect.borrow(Shape, value);
comptime fn project(value: &Data) -> i32 = reflect.project(Shape, value);
fn main() -> i32 { const data = Data { value: 21 }; return *borrow(&data) + project(&data); }
",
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
    let source = "struct Data { x: i32, y: i32 }\nschema Shape = reflect.fields(Data);\ncomptime fn total(value: &Data) -> i32 = reflect.sum(Shape);\nfn main() -> i32 { const value = Data { x: 19, y: 23 }; return total(&value); }";
    let build = |source: &str| {
        common::write_source(&input, source).unwrap();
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

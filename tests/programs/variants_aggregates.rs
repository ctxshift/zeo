use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn matches_tagged_variants_and_nested_options() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
enum Reading { Missing, Value(i32), Point { x: i32, y: i32 } }
fn read(value: Reading) -> i32 {
    match value {
        Reading.Missing => { return 0; }
        Reading.Value(number) => { return number; }
        Reading.Point { x: a, y: b } => { return a + b; }
    }
}
fn optional(ok: bool) -> Option<Reading> {
    if ok { return Option.Some(new Reading.Point { y: 30, x: 12 }); }
    return Option.None();
}
fn main() -> i32 {
    const nested: Option<Option<Reading>> = Option.Some(optional(true));
    match nested {
        Option.Some(inner) => {
            match inner {
                Option.Some(value) => { return read(value); }
                Option.None => { return 1; }
            }
        }
        Option.None => { return 2; }
    }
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
fn matches_variant_guards_copies_and_loop_exits() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
enum Choice { Number(i32), Pair { values: [i32; 2], enabled: bool }, Empty }
fn evaluate(choice: Choice) -> i32 {
    const result: i32;
    match choice {
        Choice.Number(n) if n < 0 => { result = -n; }
        Choice.Number(n) => { result = n; }
        Choice.Pair { values: a, enabled: enabled } if enabled => { result = a[0] + a[1]; }
        Choice.Pair { values: _, enabled: _ } => { return 1; }
        Choice.Empty => { result = 0; }
    }
    return result;
}
fn main() -> i32 {
    var choice = new Choice.Pair { values: [12, 30], enabled: true };
    const copy = choice;
    choice = Choice.Empty;
    if evaluate(choice) != 0 || evaluate(Choice.Number(-42)) != 42 { return 1; }
    const optional = Option.Some(copy);
    var total = 0; var i = 0;
    while i < 3 {
        i = i + 1;
        match Choice.Number(i) {
            Choice.Number(n) if n == 1 => { continue; }
            Choice.Number(n) if n == 3 => { break; }
            _ => { total = total + 1; }
        }
    }
    if total != 1 { return 2; }
    match optional {
        Option.Some(value) => { return evaluate(value); }
        _ => { return 3; }
    }
}
"#,
    );
    for profile in ["debug", "shipping"] {
        for checks in ["on", "off"] {
            let build = common::zeo_bin()
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args(["--profile", profile, "--runtime-checks", checks])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}",
                String::from_utf8_lossy(&build.stderr)
            );
            assert_eq!(workspace.run_exe().code(), Some(42));
        }
    }
}

#[test]
fn rejects_invalid_variant_construction_and_matches() {
    let workspace = Workspace::new("zeo-programs");
    for (body, diagnostic) in [
        (
            "match Choice.None { Choice.None => { return 0; } }",
            "non-exhaustive",
        ),
        (
            "match Choice.None { _ if true => { return 0; } }",
            "non-exhaustive",
        ),
        (
            "match Choice.Some(1) { Choice.Some(n) if true => { return n; } Choice.None => { return 0; } }",
            "non-exhaustive",
        ),
        (
            "match Choice.None { Other.None => { return 0; } _ => { return 1; } }",
            "expected",
        ),
        (
            "match Choice.None { Choice.Missing => { return 0; } _ => { return 1; } }",
            "unknown enum variant",
        ),
        (
            "match Choice.None { _ => { return 0; } Choice.None => { return 1; } }",
            "unreachable match arm",
        ),
        (
            "match Choice.None { Choice.Some => { return 0; } _ => { return 1; } }",
            "pattern bindings",
        ),
        (
            "match Choice.None { Choice.None(n) => { return n; } _ => { return 1; } }",
            "pattern bindings",
        ),
        (
            "match Choice.None { Choice.Some(a, b) => { return a; } _ => { return 1; } }",
            "pattern bindings",
        ),
        ("const bad = Choice.Some(); return 0;", "number of variant"),
        ("const bad = Choice.None(1); return 0;", "unit variant"),
        ("const bad = Choice.Some(true); return 0;", "expected i32"),
        ("const bad = Choice.Some; return 0;", "requires payload"),
        ("const bad = Choice.Some(1); return bad.0;", "field access"),
        (
            "var bad: Choice; match bad { _ => { return 0; } }",
            "uninitialized",
        ),
        (
            "var result: i32; match Choice.None { Choice.None => { result = 1; } _ => {} } return result;",
            "uninitialized",
        ),
        (
            "match Choice.None { Choice.Some(n) => {} _ => {} } return n;",
            "unknown binding",
        ),
        (
            "match Choice.None { Choice.Some(n) => { n = 2; } _ => {} } return 0;",
            "cannot assign",
        ),
        (
            "const bad: Option<i32> = Option.Some(true); return 0;",
            "expected i32",
        ),
        (
            "const bad: Option<i32> = Option.Unknown(); return 0;",
            "unknown enum variant",
        ),
        ("match true { _ => { return 0; } }", "expected an enum"),
    ] {
        let source = workspace.source(&format!(
            "enum Choice {{ None, Some(i32) }} enum Other {{ None }} fn main() -> i32 {{ {body} }}"
        ));
        let build = workspace.build_program(&source);
        let stderr = String::from_utf8_lossy(&build.stderr);
        assert!(
            !build.status.success() && stderr.contains(diagnostic),
            "{body}: {stderr}"
        );
    }
    for declaration in [
        "enum Bad { X, X }",
        "enum Bad { X(Bad) }",
        "enum Bad {}",
        "enum Bad { X() }",
        "enum Bad { X(void) }",
        "enum Bad {} struct Bad {}",
    ] {
        let source = workspace.source(&format!("{declaration} fn main() -> i32 {{ return 0; }}"));
        assert!(
            !workspace.build_program(&source).status.success(),
            "{declaration}"
        );
    }
}

#[test]
fn preserves_variant_visibility_and_option_shadowing() {
    let workspace = Workspace::new("zeo-programs");
    let declaration = "pub enum Answer { Missing, Number(i32), Pair { pub x: i32, pub y: i32 } } pub fn make() -> Answer { return new Answer.Pair { x: 12, y: 30 }; }";
    workspace.write_file("app/lib/answer.zeo", declaration);
    let source = workspace.write_file("app/main.zeo", "use lib; fn main() -> i32 { match lib.make() { lib.Answer.Missing => { return 1; } lib.Answer.Number(n) => { return n; } lib.Answer.Pair { x: a, y: b } => { return a + b; } } }");
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    workspace.write_file("app/lib/answer.zeo", &declaration.replace("pub x", "x"));
    let build = workspace.build_program(&source);
    assert!(
        !build.status.success() && String::from_utf8_lossy(&build.stderr).contains("not visible")
    );

    let source = workspace.source("enum Option { None, Some(bool) } fn main() -> i32 { const value = Option.Some(true); match value { Option.Some(yes) if yes => { return 42; } _ => { return 1; } } }");
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    for declaration in ["enum i32 { Bad }", "struct bool {}"] {
        let source = workspace.source(&format!("{declaration} fn main() -> i32 {{ return 0; }}"));
        let build = workspace.build_program(&source);
        assert!(
            !build.status.success()
                && String::from_utf8_lossy(&build.stderr).contains("built-in type")
        );
    }
}

#[test]
fn executes_variant_selection_with_runtime_c_inputs() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
enum Choice { Missing, Number(i32), Pair { x: i32, y: i32 } }
fn choose(n: i32) -> i32 {
    var value: Choice;
    if n < 0 { value = Choice.Missing; }
    else if n == 100 { value = new Choice.Pair { x: 12, y: 30 }; }
    else { value = Choice.Number(n); }
    match value {
        Choice.Missing => { return 5; }
        Choice.Number(v) if v == 42 => { return 42; }
        Choice.Number(v) => { return v + 1; }
        Choice.Pair { x: a, y: b } => { return a + b; }
    }
}
fn main() -> i32 { return 0; }
"#,
    );
    let generated = workspace.0.join("generated.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated)
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let code = std::fs::read_to_string(generated).unwrap();
    let prototype = code
        .lines()
        .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(int32_t zeo_v0);"))
        .unwrap();
    let choose = prototype
        .trim_start_matches("int32_t ")
        .trim_end_matches("(int32_t zeo_v0);");
    let driver = workspace.write_file("driver.c", &format!("#define main zeo_generated_main\n#include \"generated.c\"\n#undef main\nint main(int argc, char **argv) {{ if (argc != 2) return 1; return {choose}((int32_t)strtol(argv[1], 0, 10)); }}"));
    for optimized in [false, true] {
        let compile = crate::compile_float_driver(&workspace, &driver, optimized);
        assert!(
            compile.status.success(),
            "{}",
            String::from_utf8_lossy(&compile.stderr)
        );
        for (input, expected) in [("-1", 5), ("42", 42), ("7", 8), ("100", 42)] {
            let output = Command::new(workspace.executable())
                .arg(input)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(expected));
        }
    }
}

#[test]
fn constructs_and_copies_structured_values() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
struct Point { x: i32, y: i32 }
struct Shape { points: [Point; 2], extra: (i7, f32) }
fn copy(value: Shape) -> Shape { return value; }
fn main() -> i32 {
    var p: Point;
    p.x = 10;
    p.y = 20;
    var shape = new Shape { extra: (3, 0.5), points: [p, new Point { y: 9, x: 8 }] };
    const original = copy(shape);
    shape.points[0].x = 100;
    const borrowed = &original;
    if (*borrowed).extra.0 != 3 || original.extra.1 != 0.5 { return 1; }
    return original.points[0].x + original.points[0].y + original.points[1].x + 4;
}
"#,
    );
    let output = workspace.build_program(&source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn tracks_structured_initialization_across_control_flow() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
struct Pair { x: i32, y: i32 }
struct Empty {}
fn choose(ok: bool) -> Pair {
    const p: Pair;
    if ok { p.x = 10; } else { p.x = 11; }
    p.y = 20;
    return p;
}
fn main() -> i32 {
    var matrix: [[i32; 2]; 2];
    matrix[0][0] = 1; matrix[0][1] = 2;
    matrix[1] = [3, 4];
    var p = choose(true);
    { const r = &p; if (*r).x != 10 { return 1; } }
    p.x = 11;
    const empty: [Empty; 0] = [];
    const copied = empty;
    const repeated: [i7; 3] = [2; 3];
    const tuple: ((i32,), bool) = ((6,), true);
    return p.y + p.x + matrix[1][1] + std.num.assert_exact(i32, repeated[2]) + tuple.0.0 - 1;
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
fn rejects_invalid_structured_construction_and_initialization() {
    let cases = [
        ("return 0; const invalid: i32 = true;", "expected i32"),
        (
            "while flag() { break; const invalid: i32 = true; } return 0;",
            "expected i32",
        ),
        (
            "while flag() { continue; const invalid: i32 = true; } return 0;",
            "expected i32",
        ),
        (
            "if flag() { return 0; } else { return 1; } const invalid: i32 = true;",
            "expected i32",
        ),
        ("var p: Pair; p.x = 1; return p.y;", "uninitialized"),
        (
            "var p: Pair; p.x = 1; const copy = p; return 0;",
            "uninitialized",
        ),
        (
            "var p: Pair; p.x = 1; const r = &p; return 0;",
            "uninitialized",
        ),
        (
            "var p: Pair; if flag() { p.x = 1; } p.y = 2; return p.x;",
            "uninitialized",
        ),
        (
            "var p: Pair; while flag() { p.x = 1; break; } return p.x;",
            "uninitialized",
        ),
        ("var p: Pair; p.x = p.y; return 0;", "uninitialized"),
        (
            "var a: [i32; 2]; a[0] = 1; const i: usize = 0; return a[i];",
            "uninitialized",
        ),
        (
            "var a: [i32; 2]; const i: usize = 0; a[i] = 1; return a[0];",
            "uninitialized",
        ),
        ("const p = new Pair { x: 1 }; return 0;", "every field"),
        (
            "const p = new Pair { x: 1, x: 2 }; return 0;",
            "duplicate field",
        ),
        (
            "const p = new Pair { x: 1, z: 2 }; return 0;",
            "unknown field",
        ),
        (
            "const p = new Pair { x: 1, y: true }; return 0;",
            "expected i32",
        ),
        (
            "const p: Pair; p.x = 1; p.x = 2; return 0;",
            "cannot assign",
        ),
        (
            "const p: Pair; if flag() { p.x = 1; } p.x = 2; return 0;",
            "cannot assign",
        ),
        (
            "const p: Pair; while flag() { p.x = 1; } return 0;",
            "cannot assign",
        ),
        (
            "var p = new Pair { x: 1, y: 2 }; const r = &p; p.x = 2; return (*r).x;",
            "live borrow",
        ),
        ("const t = (1, 2); return t.2;", "out of bounds"),
        ("const a = [1, 2]; return a[2];", "out of bounds"),
        (
            "const a = [1, 2]; return a[true];",
            "index must be an integer",
        ),
        ("var p; return 0;", "explicit type"),
        ("const a = [1, true]; return 0;", "expected i32"),
        ("const a: [i32; 3] = [1, 2]; return 0;", "expected"),
        (
            "const p: Pair = new Other { x: 1, y: 2 }; return 0;",
            "expected",
        ),
    ];
    let workspace = Workspace::new("zeo-programs");
    for (body, message) in cases {
        let source = workspace.source(&format!("struct Pair {{ x: i32, y: i32 }} struct Other {{ x: i32, y: i32 }} fn flag() -> bool {{ return true; }} fn main() -> i32 {{ {body} }}"));
        let build = workspace.build_program(&source);
        let stderr = String::from_utf8_lossy(&build.stderr);
        assert!(
            !build.status.success() && stderr.contains(message),
            "{body}: {stderr}"
        );
    }
    for declaration in [
        "struct Bad { x: Bad }",
        "struct Bad { x: [Bad; 1] }",
        "struct Bad { x: void }",
        "struct Bad { x: i32, x: i32 }",
        "struct Bad {} struct Bad {}",
    ] {
        let source = workspace.source(&format!("{declaration} fn main() -> i32 {{ return 0; }}"));
        assert!(
            !workspace.build_program(&source).status.success(),
            "{declaration}"
        );
    }
}

#[test]
fn enforces_structured_visibility_across_modules() {
    let workspace = Workspace::new("zeo-programs");
    workspace.write_file("app/lib/point.zeo", "pub struct Point { pub x: i32, pub y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }");
    let source = workspace.write_file("app/main.zeo", "use lib; fn main() -> i32 { const p = new lib.Point { x: 12, y: 30 }; return lib.sum(p); }");
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
    workspace.write_file(
        "app/lib/point.zeo",
        "pub struct Point { pub x: i32, y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }",
    );
    let build = workspace.build_program(&source);
    assert!(
        !build.status.success() && String::from_utf8_lossy(&build.stderr).contains("not visible")
    );
    workspace.write_file(
        "app/lib/point.zeo",
        "struct Point { pub x: i32, pub y: i32 } pub fn sum(p: Point) -> i32 { return p.x + p.y; }",
    );
    let build = workspace.build_program(&source);
    assert!(
        !build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
}

#[test]
fn guards_structured_indices_and_can_omit_dynamic_checks() {
    let workspace = Workspace::new("zeo-programs");
    for (ty, index) in [
        ("i32", "-1"),
        ("u128", "18446744073709551616"),
        ("usize", "2"),
    ] {
        let source = workspace.source(&format!("fn at(index: {ty}) -> i32 {{ const a = [40, 42]; return a[index]; }} fn main() -> i32 {{ return at({index}); }}"));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(workspace.executable()).output().unwrap();
        assert_eq!(run.status.code(), Some(101));
        assert!(String::from_utf8_lossy(&run.stderr).contains("array index out of bounds"));
    }
    let source = workspace.source("fn at(index: usize) -> i32 { var a = [40, 1]; a[index] = 42; return a[index]; } fn main() -> i32 { return at(1); }");
    for profile in ["debug", "shipping"] {
        for checks in ["on", "off"] {
            let build = common::zeo_bin()
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(workspace.executable())
                .args(["--profile", profile, "--runtime-checks", checks])
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}",
                String::from_utf8_lossy(&build.stderr)
            );
            assert_eq!(workspace.run_exe().code(), Some(42));
        }
    }
}
#[test]
fn renders_structured_source_diagnostics_and_validated_repairs() {
    let workspace = Workspace::new("zeo-programs");
    let text = "/* café */\r\nfn main() -> i32 {\r\n\treturn true;\r\n}\r\nfn other() -> i32 { return missing; }\r\n";
    let source = workspace.source(text);
    let diagnose = || {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .arg("--diagnostic-format=json")
            .env("CC", "")
            .output()
            .unwrap()
    };
    let output = diagnose();
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let errors = report["diagnostics"].as_array().unwrap();
    assert_eq!(errors.len(), 2, "{report}");
    assert_eq!(errors[0]["code"], "E0301");
    let primary = &errors[0]["primary"];
    assert_eq!(primary["byte_start"], text.find("true").unwrap());
    assert_eq!(primary["byte_end"], text.find("true").unwrap() + 4);
    assert_eq!(primary["line"], 3);
    assert_eq!(primary["column"], 9);
    assert_eq!(
        errors[0]["related"][0]["byte_start"],
        text.find("i32").unwrap()
    );
    assert_eq!(errors[1]["code"], "E0201");
    assert_eq!(diagnose().stderr, output.stderr);
    let terminal = workspace.build_program(&source);
    let terminal = String::from_utf8_lossy(&terminal.stderr);
    assert!(
        terminal.contains("return true;") && terminal.contains("^^^^"),
        "{terminal}"
    );
    assert!(terminal.contains("return type declared here"), "{terminal}");
    let broken = "fn main() -> i32 { return 42 }";
    workspace.source(broken);
    let output = diagnose();
    let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    let suggestion = &report["diagnostics"][0]["suggestions"][0];
    assert_eq!(suggestion["applicability"], "machine-applicable");
    let mut repaired = broken.to_owned();
    repaired.replace_range(
        suggestion["byte_start"].as_u64().unwrap() as usize
            ..suggestion["byte_end"].as_u64().unwrap() as usize,
        suggestion["replacement"].as_str().unwrap(),
    );
    workspace.source(&repaired);
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn validates_structured_layout_and_indices_in_independent_c() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source("struct Value { flag: bool, small: u7, wide: i128 } fn sample() -> Value { return new Value { flag: true, small: 42, wide: -170141183460469231731687303715884105728 }; } fn at(index: u128) -> i32 { const a = [40, 42]; return a[index]; } fn main() -> i32 { return 0; }");
    let generated = workspace.0.join("generated.c");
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
        assert_eq!(code.contains("zeo_bounds_failure"), checks == "on");
        let prototype = code
            .lines()
            .find(|line| line.starts_with("zeo_type_") && line.ends_with("(void);"))
            .unwrap();
        let (ty, sample) = prototype
            .trim_end_matches("(void);")
            .split_once(' ')
            .unwrap();
        let at = code
            .lines()
            .find(|line| line.starts_with("int32_t zeo_") && line.ends_with("(zeo_wide zeo_v0);"))
            .unwrap();
        let at = at
            .trim_start_matches("int32_t ")
            .trim_end_matches("(zeo_wide zeo_v0);");
        let driver = workspace.write_file("driver.c", &format!(r#"
        #define main zeo_generated_main
        #include "generated.c"
        #undef main
        #include <stddef.h>
        _Static_assert(offsetof({ty}, f2) % _Alignof(zeo_wide) == 0, "wide field alignment");
        _Static_assert(sizeof({ty}) % _Alignof({ty}) == 0, "array element alignment");
        int main(int argc, char **argv) {{
            if (argc != 3) return 1;
            {ty} values[2]; values[0] = {sample}(); values[1] = values[0];
            values[0].f1 = 0;
            if (!values[1].f0 || values[1].f1 != 42 || values[1].f2.lo != 0 || values[1].f2.hi != UINT64_C(9223372036854775808)) return 2;
            zeo_wide index = {{ strtoull(argv[1], 0, 10), strtoull(argv[2], 0, 10) }};
            return {at}(index);
        }}
        "#));
        for optimized in [false, true] {
            let compile = crate::compile_float_driver(&workspace, &driver, optimized);
            assert!(
                compile.status.success(),
                "{}",
                String::from_utf8_lossy(&compile.stderr)
            );
            let run = Command::new(workspace.executable())
                .args(["1", "0"])
                .output()
                .unwrap();
            assert_eq!(run.status.code(), Some(42));
            if checks == "on" {
                for index in [["2", "0"], ["1", "1"]] {
                    let run = Command::new(workspace.executable())
                        .args(index)
                        .output()
                        .unwrap();
                    assert_eq!(run.status.code(), Some(101));
                }
            }
        }
    }
}

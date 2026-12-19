use crate::common::{self, Workspace};
use std::process::Command;

#[test]
fn calls_by_value_methods_on_unit_variants() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
enum BlockSize { Small, Large }
impl BlockSize {
    fn bytes(self: Self) -> i32 {
        return match self { BlockSize.Small => 1, BlockSize.Large => 42 };
    }
    fn same(self: Self) -> Self { return self; }
}
fn main() -> i32 {
    if BlockSize.Large.bytes() != 42 { return 1; }
    return BlockSize.Large.same().bytes();
}
",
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
fn enum_variant_receivers_require_a_local_for_borrowing() {
    let workspace = Workspace::new("zeo-programs");
    let declaration = "
enum Choice { Empty, Full }
impl Choice {
    fn read(self: &Self) -> i32 { return 42; }
    fn clear(self: &mut Self) -> void { *self = Choice.Empty; }
    fn snapshot(self: &Self) -> Self { return *self; }
}
";
    for (call, binding) in [
        ("Choice.Full.read();", "const"),
        ("Choice.Full.clear();", "var"),
        ("Choice.Full.snapshot().read();", "const"),
    ] {
        let source = workspace.source(&format!(
            "{declaration} fn main() -> i32 {{ {call} return 0; }}"
        ));
        let check = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && stderr.contains("cannot borrow an enum variant temporary as a method receiver")
                && stderr.contains("E0302")
                && stderr.contains(&format!("{binding} value = Choice.Full;")),
            "{call}: {stderr}"
        );
    }

    let source = workspace.source(&format!(
        "{declaration}
fn main() -> i32 {{
    const choice = Choice.Full;
    var other = choice;
    other.clear();
    return match other {{ Choice.Empty => choice.read(), Choice.Full => 1 }};
}}"
    ));
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn matches_tagged_variants_and_nested_options() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
enum Reading { Missing, Value(i32), Point { x: i32, y: i32 } }
fn read(value: Reading) -> i32 {
    match value {
        Reading.Missing => { return 0; }
        Reading.Value(number) => { return number; }
        Reading.Point { x: a, y: b } => { return a + b; }
    }
}
fn optional(ok: bool) -> Option<Reading> {
    if ok { return Option.Some(Reading.Point { y: 30, x: 12 }); }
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
",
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
fn match_propagation_isolates_resource_values_between_arms() {
    let workspace = Workspace::new("zeo-programs");
    for (arms, integer_arms) in [
        (
            "Result.Ok(x) => move x, Result.Err(e) => return Result.Ok(try fail(e)),",
            "0 => Handle { id: 42 }, _ => return Result.Ok(try fail(7)),",
        ),
        (
            "Result.Err(e) => return Result.Ok(try fail(e)), Result.Ok(x) => move x,",
            "1 => return Result.Ok(try fail(7)), _ => Handle { id: 42 },",
        ),
    ] {
        let source = workspace.source(&format!(
            r"
use intrinsic;
resource struct Handle {{ id: i32 }}
fn release(x: Handle) -> i32 {{
    const id = x.id;
    unsafe {{ intrinsic.ownership.assume_released(move x); }}
    return id;
}}
fn make(ok: bool) -> Result<Handle, i32> {{
    if ok {{ return Result.Ok(Handle {{ id: 42 }}); }}
    return Result.Err(7);
}}
fn fail(e: i32) -> Result<i32, i32> {{ return Result.Err(e); }}
fn by_variant(ok: bool) -> Result<i32, i32> {{
    const x = match make(ok) {{ {arms} }};
    return Result.Ok(release(move x));
}}
fn by_integer(n: i32) -> Result<i32, i32> {{
    const x = match n {{ {integer_arms} }};
    return Result.Ok(release(move x));
}}
fn main() -> i32 {{
    match by_variant(false) {{
        Result.Ok(_) => return 1,
        Result.Err(e) => {{ if e != 7 {{ return 2; }} }}
    }}
    match by_integer(1) {{
        Result.Ok(_) => return 3,
        Result.Err(e) => {{ if e != 7 {{ return 4; }} }}
    }}
    const answer = match by_variant(true) {{
        Result.Ok(n) => n,
        Result.Err(_) => return 5,
    }};
    return match by_integer(0) {{
        Result.Ok(n) => if n == answer {{ n }} else {{ 6 }},
        Result.Err(_) => 7,
    }};
}}
"
        ));
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42));
    }
}

#[test]
fn match_propagation_preserves_pending_operands_on_the_same_path() {
    let workspace = Workspace::new("zeo-programs");
    for expression in [
        "use_both(move outer, try fallible())",
        "use_both(move outer, match 0 { _ => { const ready = 1; try fallible() + ready } })",
        "use_both(move outer, match Option.Some(0) { Option.Some(n) => n, Option.None => try fallible() })",
        "use_both(move outer, match try fallible() { _ => 0 })",
        "use_both(match 0 { _ => move outer }, try fallible())",
    ] {
        let source = workspace.source(&format!(
            r"
use intrinsic;
resource struct Handle {{ id: i32 }}
fn fallible() -> Result<i32, i32> {{ return Result.Err(7); }}
fn use_both(x: Handle, n: i32) -> Result<i32, i32> {{
    unsafe {{ intrinsic.ownership.assume_released(move x); }}
    return Result.Ok(n);
}}
fn bad() -> Result<i32, i32> {{
    const outer = Handle {{ id: 42 }};
    return {expression};
}}
fn main() -> i32 {{ return 0; }}
"
        ));
        let check = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && stderr.contains("resource temporary would be lost on propagation")
                && stderr.contains("E0302")
                && stderr.contains(expression),
            "{expression}: {stderr}"
        );
    }
}

#[test]
fn match_exit_rejects_pending_values_abandoned_by_returns() {
    let workspace = Workspace::new("zeo-programs");
    for (take, first_operand, exit, diagnostic) in [
        (
            "take",
            "match acquire() { Result.Ok(h) => move h, Result.Err(e) => return Result.Err(e), }",
            "return Result.Err(19);",
            "resource temporary would be lost on return",
        ),
        (
            "take",
            "match acquire() { Result.Ok(h) => move h, Result.Err(e) => return Result.Err(e), }",
            "tail return fail();",
            "resource temporary would be lost on return",
        ),
        (
            "take_result",
            "fail()",
            "return Result.Err(19);",
            "unhandled Result temporary on return",
        ),
    ] {
        let source = workspace.source(&format!(
            r"
use intrinsic;
resource struct Handle {{ id: i32 }}
fn acquire() -> Result<Handle, i32> {{ return Result.Ok(Handle {{ id: 42 }}); }}
fn fail() -> Result<i32, i32> {{ return Result.Err(19); }}
fn take(h: Handle, n: i32) -> Result<i32, i32> {{
    unsafe {{ intrinsic.ownership.assume_released(move h); }}
    return Result.Ok(n);
}}
fn take_result(value: Result<i32, i32>, n: i32) -> Result<i32, i32> {{
    _ = value;
    return Result.Ok(n);
}}
fn main() -> i32 {{ _ = witness(); return 0; }}
fn witness() -> Result<i32, i32> {{
    return {take}(
        {first_operand},
        match fail() {{ Result.Err(_) => {{ {exit} }} Result.Ok(n) => n, }},
    );
}}
"
        ));
        let check = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && stderr.contains(diagnostic)
                && stderr.contains("E0302")
                && stderr.contains(first_operand),
            "{exit}: {stderr}"
        );
    }
}

#[test]
fn match_exit_rejects_pending_values_abandoned_by_loop_jumps() {
    let workspace = Workspace::new("zeo-programs");
    for (loop_header, jump, keyword) in [
        ("while true", "break 'outer;", "break"),
        ("for _i in 0..1", "continue 'outer;", "continue"),
    ] {
        let source = workspace.source(&format!(
            r"
use intrinsic;
resource struct Handle {{ id: i32 }}
fn take(h: Handle, n: i32) -> i32 {{
    unsafe {{ intrinsic.ownership.assume_released(move h); }}
    return n;
}}
fn main() -> i32 {{
    'outer: {loop_header} {{
        _ = take(Handle {{ id: 42 }}, match 0 {{
            _ => {{
                while true {{ {jump} }}
                0
            }}
        }});
        break;
    }}
    return 0;
}}
"
        ));
        let check = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && stderr.contains(&format!("resource temporary would be lost on {keyword}"))
                && stderr.contains("E0302")
                && stderr.contains("Handle { id: 42 }"),
            "{jump}: {stderr}"
        );
    }
}

#[test]
fn match_exit_allows_returned_values_and_loop_local_jumps() {
    let workspace = Workspace::new("zeo-programs");
    let program = r"
use intrinsic;
resource struct Handle { id: i32 }
fn make(id: i32) -> Handle { return Handle { id: id }; }
fn by_return(h: Handle) -> Handle {
    return match h.id { 42 => return move h, _ => move h, };
}
fn by_tail_return() -> Handle { tail return make(42); }
fn take(h: Handle, n: i32) -> i32 {
    const id = h.id;
    unsafe { intrinsic.ownership.assume_released(move h); }
    return id + n;
}
fn identity(n: i32) -> i32 { return n; }
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    const total = take(by_return(by_tail_return()), match 0 {
        _ => {
            'local: for _i in 0..2 { continue 'local; }
            TEST_LOOP
            0
        }
    });
    return total;
}
";
    for loop_source in [
        "while true { return match 0 { _ => break }; }",
        "'inside: for _i in 0..1 { comptime if true { break 'inside; } return identity(99); }",
        "'inside: for _i in 0..1 { comptime if true { continue 'inside; } tail return identity(99); }",
        "'inside: for _i in 0..1 { return identity(match 0 { _ => break 'inside }); }",
        "'inside: for _i in 0..1 { return identity(match 0 { _ => continue 'inside }); }",
        "'inside: for _i in 0..1 { tail return identity(match 0 { _ => break 'inside }); }",
        "'inside: for _i in 0..1 { return pair(match 0 { _ => break 'inside }, match 0 { _ => return 99 }); }",
        "'inside: for _i in 0..1 { pair(match identity(match 0 { _ => break 'inside }) { _ => 2 }, match 0 { _ => return 99 }); }",
        "'inside: for _i in 0..1 { match identity(match 0 { _ => break 'inside }) { _ => return 99, } }",
        "'inside: for _i in 0..1 { _ = make(match 0 { _ => break 'inside }); }",
    ] {
        let source = workspace.source(&program.replace("TEST_LOOP", loop_source));
        let emitted_source = workspace.join("output.c");
        let emit = common::zeo_bin()
            .arg("emit-c")
            .arg(&source)
            .arg("-o")
            .arg(&emitted_source)
            .output()
            .unwrap();
        assert!(
            emit.status.success(),
            "{loop_source}: {}",
            String::from_utf8_lossy(&emit.stderr)
        );
        let c = std::fs::read_to_string(emitted_source).unwrap();
        assert!(
            !c.lines().any(|line| line.trim() == "return ;"),
            "{loop_source}: an operand that exits the loop must not emit a valueless C return"
        );
        let build = workspace.build_program(&source);
        assert!(
            build.status.success(),
            "{loop_source}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{loop_source}");
    }
}

#[test]
fn match_exit_checks_reachable_call_operands_and_unreachable_argument_types() {
    let workspace = Workspace::new("zeo-programs");
    for (arguments, diagnostic_code, diagnostic) in [
        (
            "match 0 { _ => return 99 }, match 0 { _ => break 'inside }",
            "E0302",
            "resource temporary would be lost on return",
        ),
        (
            "match n { 0 => break 'inside, _ => n }, match 0 { _ => return 99 }",
            "E0302",
            "resource temporary would be lost on return",
        ),
        (
            "match 0 { _ => break 'inside }, false",
            "E0301",
            "expected i32, found bool",
        ),
        (
            "match pair(0, match 0 { _ => break 'inside }) { _ => false }, 0",
            "E0301",
            "expected i32, found bool",
        ),
    ] {
        let source = workspace.source(&format!(
            r"
use intrinsic;
resource struct Handle {{ id: i32 }}
fn take(h: Handle, n: i32) -> i32 {{
    unsafe {{ intrinsic.ownership.assume_released(move h); }}
    return n;
}}
fn pair(a: i32, b: i32) -> i32 {{ return a + b; }}
fn witness(n: i32) -> i32 {{
    return take(Handle {{ id: 42 }}, match 0 {{
        _ => {{
            'inside: for _i in 0..1 {{ return pair({arguments}); }}
            42
        }}
    }});
}}
fn main() -> i32 {{ return witness(0); }}
"
        ));
        let check = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success()
                && stderr.contains(diagnostic_code)
                && stderr.contains(diagnostic),
            "{arguments}: {stderr}"
        );
    }
}

#[test]
fn match_exit_discards_loop_edges_from_unreachable_call_operands() {
    let workspace = Workspace::new("zeo-programs");
    workspace.run_program(
        r"
use intrinsic;
resource struct Handle { id: i32 }
fn release(h: Handle) -> i32 {
    const id = h.id;
    unsafe { intrinsic.ownership.assume_released(move h); }
    return id;
}
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    const h = Handle { id: 42 };
    'inside: for _i in 0..1 {
        return pair(
            match 0 { _ => break 'inside },
            match 0 { _ => { _ = release(move h); break 'inside; } },
        );
    }
    return release(move h);
}
",
    );
    workspace.run_program(
        r"
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    var value = 41;
    const read = &value;
    'inside: for _i in 0..1 {
        return pair(match 0 { _ => { value = 42; break 'inside; } }, *read);
    }
    return value;
}
",
    );
}

#[test]
fn match_exit_discarded_operand_keeps_no_unreachable_borrow_live() {
    let workspace = Workspace::new("zeo-programs");
    workspace.run_program(
        r"
fn identity(n: i32) -> i32 { return n; }
fn pair(a: i32, b: i32) -> i32 { return a + b; }
fn main() -> i32 {
    var value = 41;
    const read = &value;
    value = 42;
    'inside: for _i in 0..1 {
        return pair(match 0 { _ => { _ = identity(match 0 { _ => break 'inside }); } }, *read);
    }
    return value;
}
",
    );
}

#[test]
fn match_exit_diverging_subject_leaves_no_branch_result_to_store() {
    let workspace = Workspace::new("zeo-programs");
    for value in [
        "if i == 0 { match identity(match 0 { _ => break 'inside }) { _ => 2 } } else { 99 }",
        "match i { 0 => match identity(match 0 { _ => break 'inside }) { _ => 2 }, _ => 99, }",
    ] {
        workspace.run_program(&format!(
            r"
fn identity(n: i32) -> i32 {{ return n; }}
fn main() -> i32 {{
    'inside: for i in 0..1 {{ return {value}; }}
    return 42;
}}
"
        ));
    }
}

#[test]
fn matches_variant_guards_copies_and_loop_exits() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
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
    var choice = Choice.Pair { values: [12, 30], enabled: true };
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
",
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
    let declaration = "pub enum Answer { Missing, Number(i32), Pair { pub x: i32, pub y: i32 } } pub fn make() -> Answer { return Answer.Pair { x: 12, y: 30 }; }";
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
        r"
enum Choice { Missing, Number(i32), Pair { x: i32, y: i32 } }
fn choose(n: i32) -> i32 {
    var value: Choice;
    if n < 0 { value = Choice.Missing; }
    else if n == 100 { value = Choice.Pair { x: 12, y: 30 }; }
    else { value = Choice.Number(n); }
    match value {
        Choice.Missing => { return 5; }
        Choice.Number(v) if v == 42 => { return 42; }
        Choice.Number(v) => { return v + 1; }
        Choice.Pair { x: a, y: b } => { return a + b; }
    }
}
fn main() -> i32 { return 0; }
",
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
        let compile = super::compile_float_driver(&workspace, &driver, optimized);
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
        r"
struct Point { x: i32, y: i32 }
struct Shape { points: [Point; 2], extra: (i7, f32) }
fn copy(value: Shape) -> Shape { return value; }
fn main() -> i32 {
    var p: Point;
    p.x = 10;
    p.y = 20;
    var shape = Shape { extra: (3, 0.5), points: [p, Point { y: 9, x: 8 }] };
    const original = copy(shape);
    shape.points[0].x = 100;
    const borrowed = &original;
    if (*borrowed).extra.0 != 3 || original.extra.1 != 0.5 { return 1; }
    return original.points[0].x + original.points[0].y + original.points[1].x + 4;
}
",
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
        r"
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
    return p.y + p.x + matrix[1][1] + intrinsic.num.assert_exact(i32, repeated[2]) + tuple.0.0 - 1;
}
",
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
        ("const p = Pair { x: 1 }; return 0;", "every field"),
        (
            "const p = Pair { x: 1, x: 2 }; return 0;",
            "duplicate field",
        ),
        ("const p = Pair { x: 1, z: 2 }; return 0;", "unknown field"),
        (
            "const p = Pair { x: 1, y: true }; return 0;",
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
            "var p = Pair { x: 1, y: 2 }; const r = &p; p.x = 2; return (*r).x;",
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
            "const p: Pair = Other { x: 1, y: 2 }; return 0;",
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
    let source = workspace.write_file(
        "app/main.zeo",
        "use lib; fn main() -> i32 { const p = lib.Point { x: 12, y: 30 }; return lib.sum(p); }",
    );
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
fn native_array_element_returns_before_later_elements() {
    assert_native_array_returns(
        "[if n == 1 { return 17; } else { return 0; }, values[index]]",
        "[values[index], values[index]]",
    );
}

#[test]
fn native_array_repeat_returns_before_later_elements() {
    assert_native_array_returns(
        "[if n == 1 { return 17; } else { return 0; }; 2]",
        "[values[index], values[index]]",
    );
}

#[test]
fn native_array_repeat_after_early_return_compiles() {
    assert_native_array_returns(
        "[if n == 1 { return 17; } else { return 0; }, values[index]]",
        "[if n == 1 { return 17; } else { return 0; }; 2]",
    );
}

fn assert_native_array_returns(first_row: &str, second_row: &str) {
    let workspace = Workspace::new("zeo-array-element-return");
    let source = workspace.source(&format!(
        r"
fn probe(n: u8) -> u8 {{
    const values: [u8; 1] = [1];
    const index: usize = 1;
    const array: [[u8; 2]; 2] = [{first_row}, {second_row}];
    const row = array[1];
    return row[0];
}}
fn main() -> i32 {{
    if probe(1) != 17 {{ return 1; }}
    if probe(2) != 0 {{ return 2; }}
    return 0;
}}
",
    ));
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(0));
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
        usize::try_from(suggestion["byte_start"].as_u64().unwrap()).unwrap()
            ..usize::try_from(suggestion["byte_end"].as_u64().unwrap()).unwrap(),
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
    let source = workspace.source("struct Value { flag: bool, small: u7, wide: i128 } fn sample() -> Value { return Value { flag: true, small: 42, wide: -170141183460469231731687303715884105728 }; } fn at(index: u128) -> i32 { const a = [40, 42]; return a[index]; } fn main() -> i32 { return 0; }");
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
            let compile = super::compile_float_driver(&workspace, &driver, optimized);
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

#[test]
fn supports_bare_struct_literals_shorthand_and_unreserved_new() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;
struct Point { x: i32, y: i32 }
struct Pair<T, U> { first: T, second: U }
struct Fixed<T, comptime Enabled: bool> { items: [T; 1] }
struct BoxNew { new: i32 }
enum Expr { Lit(i32), Point { x: i32, y: i32 } }

impl BoxNew {
    pub fn new(v: i32) -> Self { return BoxNew { new: v }; }
}

fn new(v: i32) -> i32 { return v + 1; }

fn eval(e: Expr, flag: bool, limit: i32) -> i32 {
    if flag {
        const x = 1;
        const y = 2;
        const p = Point { x, y: y + 1 };
        const q = Point { x: 4, y };
        var sum = p.x + p.y + q.x + q.y;
        while flag && (Point { x: 1, y: 2 }).x == 0 {
            sum = sum + 1;
        }
        for i in 0..limit {
            sum = sum + i;
        }
        return sum;
    }
    if (Point { x: 1, y: 2 }).y != 2 {
        return 0;
    }
    return match e {
        Expr.Lit(v) => v,
        Expr.Point { x, y } => x + y,
    };
}

fn check_local_new(v: i32) -> i32 {
    const new: i32 = v;
    return new;
}

fn main() -> i32 {
    const val = check_local_new(10);
    const boxed = BoxNew.new(val);
    const pair = Pair::<i32, bool> { first: 5, second: true };
    const fixed = Fixed::<i32, true> { items: [7] };
    const a = eval(Expr.Point { x: 3, y: 4 }, true, 2);
    const b = eval(Expr.Point { x: 3, y: 4 }, false, 0);
    if !pair.second { return 1; }
    if a != 10 + 1 { return 2; }
    if b != 7 { return 3; }
    if new(boxed.new) != 11 { return 4; }
    if fixed.items[0] != 7 { return 5; }
    return 42;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let bad = workspace.source(
        r"
use intrinsic;
resource struct Handle { id: i32 }
struct Session { handle: Handle, id: i32 }
fn release(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } }
fn main() -> i32 {
    const handle = Handle { id: 1 };
    const s = Session { handle, id: 2 };
    release(move s.handle);
    return 0;
}
",
    );
    let fail = workspace.build_program(&bad);
    assert!(!fail.status.success());

    let header_struct = workspace.source(
        r"
struct Cond { ok: bool }
fn main() -> i32 {
    if Cond { ok: true }.ok { return 1; }
    return 0;
}
",
    );
    assert!(!workspace.build_program(&header_struct).status.success());
}

#[test]
fn supports_tuple_structs_visibility_resources_generics_and_c_abi() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
use intrinsic;
struct Marker();
struct Port(u16);
struct Color(u8, u8, u8);
struct Pair<T, U>(T, U);
struct Inner(i32);
struct Outer(Inner);
resource struct Fd(private i32);
local struct ThreadId(u64);
repr(C) struct RawPort(pub u16);

impl Port {
    pub fn raw(self: Self) -> u16 { return self.0; }
}

impl Fd {
    pub fn open(v: i32) -> Self { return Fd(v); }
    pub fn close(self: Self) -> i32 {
        const raw = self.0;
        unsafe { intrinsic.ownership.assume_released(move self); }
        return raw;
    }
}

fn make_pair_explicit<T, U>(a: T, b: U) -> Pair<T, U> {
    return Pair::<T, U>(move a, move b);
}

fn make_pair_inferred<T, U>(a: T, b: U) -> Pair<T, U> {
    return Pair(move a, move b);
}

export C fn c_echo_port(port: RawPort) -> RawPort {
    return port;
}

fn main() -> i32 {
    const m = Marker();
    _ = m;
    var p: Port;
    p.0 = 80;
    if Port(443).raw() != 443 || Port(12).0 != 12 { return 1; }
    const color = Color(1, 2, 3);
    if color.0 + color.1 + color.2 != 6 { return 2; }
    if Outer(Inner(21)).0.0 != 21 { return 3; }
    const g1 = Pair::<i32, bool>(10, true);
    const g2: Pair<i32, bool> = Pair(11, false);
    const g3 = make_pair_explicit::<i32, u16>(5, 6);
    const g4 = make_pair_inferred::<i32, u16>(7, 8);
    if !g1.1 || g2.1 { return 4; }
    if g1.0 + g2.0 + g3.0 + g4.0 != 33 { return 5; }
    const tid = ThreadId(99);
    if tid.0 != 99 { return 6; }
    const raw = RawPort(8080);
    if c_echo_port(raw).0 != 8080 { return 7; }
    const fd = Fd.open(9);
    if Fd.close(move fd) != 9 { return 8; }
    if p.0 == 80 && g3.1 + g4.1 == 14 { return 42; }
    return 9;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));

    let generated_c = workspace.0.join("tuple_c.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&generated_c)
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let c_text = std::fs::read_to_string(&generated_c).unwrap();
    assert!(c_text.contains("uint16_t f0;"), "{c_text}");

    for (bad_source, expected) in [
        (
            "struct Port(u16); fn main() -> i32 { const p = Port { f0: 80 }; return 0; }",
            "tuple struct requires positional construction",
        ),
        (
            "struct Point { x: i32 } fn main() -> i32 { const p = Point(1); return 0; }",
            "named struct requires brace construction",
        ),
        (
            "struct Pair(i32, i32); fn main() -> i32 { const p = Pair(1); return 0; }",
            "expected 2 arguments, found 1",
        ),
        (
            "struct Port(u16); schema S = reflect.fields(Port); fn main() -> i32 { return 0; }",
            "field reflection requires a named record",
        ),
        (
            "use intrinsic; local struct ThreadId(u64); fn main() -> i32 { const t = ThreadId(1); intrinsic.thread.require_send(&t); return 0; }",
            "thread-affine",
        ),
        (
            "resource struct Fd(i32); fn main() -> i32 { const f = Fd(1); return 0; }",
            "Fd",
        ),
    ] {
        let bad = workspace.source(bad_source);
        let fail = workspace.build_program(&bad);
        let stderr = String::from_utf8_lossy(&fail.stderr);
        assert!(
            !fail.status.success() && stderr.contains(expected),
            "{bad_source}: {stderr}"
        );
    }

    workspace.write_file(
        "pkg/package.toml",
        "manifest-version = 1\n[package]\nname = \"tuple-vis\"\nversion = \"0.1.0\"\nsource-root = \"src\"\n[targets.app]\nkind = \"executable\"\nroot-module = \"app\"\n",
    );
    workspace.write_file(
        "pkg/src/net/port.zeo",
        "pub struct Port(private u16);\nimpl Port {\n    pub fn new(raw: u16) -> Self { return Port(raw); }\n    pub fn raw(self: Self) -> u16 { return self.0; }\n}\n",
    );
    workspace.write_file(
        "pkg/src/net/port_test.zeo",
        "use intrinsic;\ntest \"paired tuple field\" {\n    const p = Port(80);\n    intrinsic.test.expect(p.0 == 80);\n}\n",
    );
    workspace.write_file(
        "pkg/src/app/main.zeo",
        "use net;\nfn main() -> i32 {\n    const p = net.Port.new(42);\n    match p.raw() {\n        42 => { return 42; }\n        _ => { return 1; }\n    }\n}\n",
    );
    let manifest = workspace.0.join("pkg/package.toml");
    let test_run = common::zeo_bin()
        .current_dir(workspace.0.join("pkg"))
        .args(["test", "package.toml", "--target", "app"])
        .output()
        .unwrap();
    assert!(
        test_run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&test_run.stdout),
        String::from_utf8_lossy(&test_run.stderr)
    );
    let exe = workspace.0.join(if cfg!(windows) {
        "pkg/app.exe"
    } else {
        "pkg/app"
    });
    let pkg_build = common::zeo_bin()
        .args(["build"])
        .arg(&manifest)
        .args(["-o"])
        .arg(&exe)
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(
        pkg_build.status.success(),
        "{}",
        String::from_utf8_lossy(&pkg_build.stderr)
    );
    assert_eq!(Command::new(&exe).output().unwrap().status.code(), Some(42));

    for bad_main in [
        "use net;\nfn main() -> i32 { const p = net.Port(80); return 0; }\n",
        "use net;\nfn main() -> i32 { const p = net.Port.new(80); if p.0 == 80 { return 1; } return 0; }\n",
    ] {
        workspace.write_file("pkg/src/app/main.zeo", bad_main);
        let check = common::zeo_bin()
            .args(["check"])
            .arg(&manifest)
            .args(["--target", "app"])
            .output()
            .unwrap();
        assert!(
            !check.status.success()
                && String::from_utf8_lossy(&check.stderr).contains("not visible"),
            "{bad_main}: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

use crate::common::Workspace;

#[cfg(target_os = "macos")]
#[test]
fn exhaustive_match_returns_compile_with_apple_clang() {
    let workspace = Workspace::new("zeo-match-return");
    let output = workspace.program_command(
        r"
fn choose(value: Option<i32>) -> i32 {
    match value {
        Option.None => { return 1; }
        Option.Some(n) if n == 40 => { return n; }
        Option.Some(n) => { return n + 1; }
    }
}

fn main() -> i32 {
    return choose(Option.None()) + choose(Option.Some(40)) + choose(Option.Some(0));
}
",
        false,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let compile = std::process::Command::new(crate::common::c_compiler())
        .current_dir(&workspace.0)
        .args(["-std=c11", "-Werror=return-type", "output.c", "-o"])
        .arg(workspace.executable())
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(42));
}

#[test]
fn if_and_else_if_expressions_with_diverging_branches() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
fn classify(x: i32) -> i32 {
    const base = if x < 0 {
        return -1;
    } else if x == 0 {
        10
    } else {
        const doubled = x * 2;
        doubled + 1
    };
    return base + 5;
}

fn loop_if_expr(limit: i32) -> i32 {
    var i: i32 = 0;
    var acc: i32 = 0;
    while i < limit {
        i = i + 1;
        const step = if i == 3 {
            continue;
        } else if i == 5 {
            break;
        } else {
            i
        };
        acc = acc + step;
    }
    return acc;
}

fn main() -> i32 {
    const a = classify(-5);
    const b = classify(0);
    const c = classify(4);
    const d = loop_if_expr(10);
    // -1 + 15 + 14 + (1 + 2 + 4) = 35
    return a + b + c + d;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(35));
}

#[test]
fn match_expressions_shorthand_arms_and_generics() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
enum Expr {
    Lit(i32),
    Pair { left: i32, right: i32 },
    None,
}

fn roundtrip_opt<T>(opt: Option<T>) -> Option<T> {
    return match move opt {
        Option.Some(v) => Option.Some(move v),
        Option.None => Option.None(),
    };
}

fn eval_expr(e: Expr) -> i32 {
    return match e {
        Expr.Lit(n) if n > 10 => n * 2,
        Expr.Lit(n) => {
            const adj = n + 1;
            adj
        },
        Expr.Pair { left: a, right: b } => a + b,
        Expr.None => return 0,
    };
}

fn int_match_expr(n: i32) -> i32 {
    const v = match n {
        0 => 10,
        1 => 20,
        _ => 30,
    };
    return v;
}

fn main() -> i32 {
    var sum: i32 = 0;
    const x: Option<i32> = Option.Some(5);
    const y: Option<i32> = Option.None();
    match x {
        Option.Some(v) => sum = sum + v,
        Option.None => return 1,
    }
    sum = sum + match roundtrip_opt::<i32>(y) {
        Option.Some(v) => v,
        Option.None => 7,
    };
    sum = sum + eval_expr(Expr.Lit(12));
    sum = sum + eval_expr(Expr.Lit(3));
    sum = sum + eval_expr(Expr.Pair { left: 4, right: 6 });
    sum = sum + eval_expr(Expr.None());
    sum = sum + int_match_expr(1);
    // 5 + 7 + 24 + 4 + 10 + 0 + 20 = 70
    return sum;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(70));
}

#[test]
fn try_on_option_with_errdefer_cleanup() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r"
fn bump(counter: &mut i32, delta: i32) -> void {
    *counter = *counter + delta;
}

fn parse_positive(x: i32) -> Option<i32> {
    if x > 0 {
        return Option.Some(x * 2);
    }
    return Option.None();
}

fn combine(a: i32, b: i32, cleanup_log: &mut i32) -> Option<i32> {
    errdefer bump(&mut *cleanup_log, 100);
    defer bump(&mut *cleanup_log, 1);
    const first = try parse_positive(a);
    const second = try parse_positive(b);
    return Option.Some(first + second);
}

fn main() -> i32 {
    var log: i32 = 0;
    const ok = combine(3, 4, &mut log);
    const fail = combine(3, -1, &mut log);
    const ok_val = match ok {
        Option.Some(v) => v,
        Option.None => 0,
    };
    const fail_val = match fail {
        Option.Some(v) => v,
        Option.None => 5,
    };
    // ok_val = 14 (defer +1 => log=1), fail_val = 5 (errdefer +100, defer +1 => log=102)
    // total = 14 + 5 + 102 = 121
    return ok_val + fail_val + log;
}
",
    );
    let build = workspace.build_program(&source);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(121));
}

#[test]
fn if_and_match_expressions_enforce_borrow_and_move_safety() {
    let workspace = Workspace::new("zeo-programs");
    let valid = workspace.source(
        r"
fn pick_ref<'a>(cond: bool, a: &'a i32, b: &'a i32) -> &'a i32 {
    return if cond { a } else { b };
}

fn main() -> i32 {
    const x: i32 = 11;
    const y: i32 = 22;
    const r = pick_ref(true, &x, &y);
    return *r;
}
",
    );
    let build = workspace.build_program(&valid);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(workspace.run_exe().code(), Some(11));

    let escaping_borrow = workspace.source(
        r"
fn bad(cond: bool, outer: &i32) -> &i32 {
    return if cond {
        const local: i32 = 5;
        &local
    } else {
        outer
    };
}
fn main() -> i32 {
    const x: i32 = 1;
    return *bad(true, &x);
}
",
    );
    let fail = workspace.build_program(&escaping_borrow);
    assert!(
        !fail.status.success(),
        "expected escaping branch borrow to fail"
    );

    let mismatched_types = workspace.source(
        r"
fn main() -> i32 {
    const x = if true { 1 } else { false };
    return 0;
}
",
    );
    let fail = workspace.build_program(&mismatched_types);
    assert!(
        !fail.status.success(),
        "expected mismatched if branch types to fail"
    );

    let mismatched_try = workspace.source(
        r"
fn opt() -> Option<i32> { return Option.Some(1); }
fn bad() -> Result<i32, i32> {
    const v = try opt();
    return Result.Ok(v);
}
fn main() -> i32 { return 0; }
",
    );
    let fail = workspace.build_program(&mismatched_try);
    assert!(
        !fail.status.success(),
        "expected try on Option inside Result fn to fail"
    );
}

use crate::common::{self, Workspace};

#[test]
fn labeled_while_break_and_continue_across_nested_match_and_if() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
enum Step { NextOuter, SkipInner, StopOuter, Count }

fn classify(outer: i32, inner: i32) -> Step {
    if outer == 2 && inner == 1 { return Step.NextOuter; }
    if outer == 4 && inner == 0 { return Step.StopOuter; }
    if inner == 0 { return Step.SkipInner; }
    return Step.Count;
}

fn main() -> i32 {
    var total = 0;
    var outer = 0;
    'outer: while outer < 5 {
        outer = outer + 1;
        var inner = 0;
        'inner: while inner < 3 {
            inner = inner + 1;
            match classify(outer, inner - 1) {
                Step.SkipInner => {
                    if outer == 1 && inner == 1 {
                        continue 'inner;
                    }
                    total = total + 1;
                }
                Step.NextOuter => {
                    total = total + 10;
                    continue 'outer;
                }
                Step.StopOuter => {
                    total = total + 12;
                    break 'outer;
                }
                Step.Count => {
                    total = total + 1;
                    if inner == 2 {
                        break 'inner;
                    }
                }
            }
        }
        total = total + 5;
    }
    // outer=1: inner=1(SkipInner->continue 'inner), inner=2(Count,+1,break 'inner) -> +5 => 6
    // outer=2: inner=1(SkipInner,+1), inner=2(NextOuter,+10,continue 'outer) => 17
    // outer=3: inner=1(SkipInner,+1), inner=2(Count,+1,break 'inner) -> +5 => 24
    // outer=4: inner=1(StopOuter,+12,break 'outer) => 36
    if total != 36 { return 1; }

    var sum = 0;
    var a = 0;
    'top: while a < 10 {
        a = a + 1;
        var b = 0;
        while b < 10 {
            b = b + 1;
            if a == 3 && b == 4 {
                break 'top;
            }
            if b == 2 {
                continue 'top;
            }
            sum = sum + 1;
        }
    }
    // a=1: b=1(+1), b=2(continue 'top) => sum=1
    // a=2: b=1(+1), b=2(continue 'top) => sum=2
    // a=3: b=1(+1), b=2(continue 'top) => sum=3
    // a=4..10: +7 => sum=10
    if sum != 10 { return 2; }
    return 42;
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
fn dispatch_match_integer_and_enum_with_loop_and_labels() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
enum Mode { Add, Sub, Done }

fn run_enum(limit: i32) -> i32 {
    var acc = 0;
    var i = 0;
    'loop: while i < limit {
        const mode: Mode;
        if i == limit - 1 {
            mode = Mode.Done;
        } else if i % 2 == 0 {
            mode = Mode.Add;
        } else {
            mode = Mode.Sub;
        }
        i = i + 1;
        dispatch match mode {
            Mode.Add => { acc = acc + 3; continue 'loop; }
            Mode.Sub => { acc = acc - 1; }
            Mode.Done => { break; }
        }
    }
    return acc;
}

fn run_signed(code: i32) -> i32 {
    match code {
        -1 => { return 10; }
        0 => { return 20; }
        0x10 => { return 12; }
        _ => { return 0; }
    }
}

fn main() -> i32 {
    // i=0(Add:+3), i=1(Sub:-1), i=2(Add:+3), i=3(Sub:-1), i=4(Done:break) => 4
    if run_enum(5) != 4 { return 1; }
    const s = run_signed(-1) + run_signed(0) + run_signed(16) + run_signed(99);
    if s != 42 { return 2; }
    return 42;
}
"#,
    );
    let c_out = workspace.0.join("dispatch_out.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&c_out)
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let emitted = std::fs::read_to_string(&c_out).unwrap();
    assert!(
        emitted.contains("static const void *const zeo_jt_") && emitted.contains("goto *zeo_jt_"),
        "expected computed-goto dispatch table in emitted C:\n{emitted}"
    );
    assert!(
        emitted.contains("switch ("),
        "expected switch fallback for MSVC in emitted C:\n{emitted}"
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
fn dispatch_match_bytecode_loop_runs_over_10000_iterations_in_debug_without_stack_overflow() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
// Bytecode opcodes:
// 0: HALT
// 1: INC_ACC (acc += 1)
// 2: DEC_CTR (ctr -= 1)
// 3: JNZ_CTR_0 (if ctr != 0 { pc = 0; } else { pc += 1; })
// 4: ADD_ACC_41 (acc += 41)
fn run_vm(iterations: i32) -> i32 {
    const code: [u8; 5] = [1, 2, 3, 4, 0];
    var pc: usize = 0;
    var acc: i32 = 0;
    var ctr: i32 = iterations;
    'vm: while true {
        const op = code[pc];
        dispatch match op {
            0 => {
                break 'vm;
            }
            1 => {
                acc = acc + 1;
                pc = pc + 1;
                continue 'vm;
            }
            2 => {
                ctr = ctr - 1;
                pc = pc + 1;
                continue 'vm;
            }
            3 => {
                if ctr != 0 {
                    pc = 0;
                    continue 'vm;
                }
                pc = pc + 1;
            }
            4 => {
                acc = acc + 41;
                pc = pc + 1;
            }
            _ => {
                return -1;
            }
        }
    }
    return acc;
}

fn main() -> i32 {
    // 20,000 loop iterations * 3 opcodes/iter = 60,000+ dispatch steps
    const result = run_vm(20000);
    if result != 20041 {
        return 1;
    }
    return 42;
}
"#,
    );
    for profile in ["debug", "iteration", "shipping"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{profile}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{profile}");
    }
}

#[test]
fn rejects_invalid_labeled_loops_and_dispatch_matches() {
    let workspace = Workspace::new("zeo-programs");
    for (body, diagnostic) in [
        (
            "fn main() -> i32 { while true { break 'missing; } return 0; }",
            "undeclared loop label",
        ),
        (
            "fn main() -> i32 { while true { continue 'missing; } return 0; }",
            "undeclared loop label",
        ),
        (
            "fn main() -> i32 { const x: i32 = 1; dispatch match x { 0 if true => {} _ => {} } return 0; }",
            "dispatch match arms cannot have guards",
        ),
        (
            "fn main() -> i32 { const x: i32 = 1; match x { 0 => {} 1 => {} } return 0; }",
            "non-exhaustive integer match",
        ),
        (
            "fn main() -> i32 { const x: i32 = 1; match x { 0 => {} 0 => {} _ => {} } return 0; }",
            "unreachable match arm",
        ),
        (
            "fn main() -> i32 { const x: u8 = 1; match x { 256 => {} _ => {} } return 0; }",
            "outside u8 range",
        ),
    ] {
        let source = workspace.source(body);
        let check = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            !check.status.success(),
            "expected failure for {body}, got success"
        );
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            stderr.contains(diagnostic),
            "expected '{diagnostic}' in stderr:\n{stderr}"
        );
    }
}

#[test]
fn direct_threaded_dispatch_wide_tables_sparse_fallback_and_exhaustive_enum() {
    let workspace = Workspace::new("zeo-programs");
    let source = workspace.source(
        r#"
enum Op { Inc, Mul2, Done }

fn run_threaded_vm(limit: i32) -> i32 {
    const code: [i32; 5] = [1, 300, 512, 300, 0];
    var pc: usize = 0;
    var acc: i32 = 0;
    var rounds: i32 = limit;
    'vm: while true {
        if rounds < 0 {
            return -99;
        }
        const op = code[pc];
        dispatch match op {
            0 => {
                if rounds > 1 {
                    rounds = rounds - 1;
                    pc = 0;
                    continue 'vm;
                }
                break 'vm;
            }
            1 => {
                var inner: i32 = 0;
                while inner < 3 {
                    inner = inner + 1;
                    if inner == 3 {
                        break;
                    }
                    acc = acc + 1;
                }
                pc = pc + 1;
                continue 'vm;
            }
            300 => {
                acc = acc + 2;
                pc = pc + 1;
            }
            512 => {
                acc = acc + 4;
                pc = pc + 1;
            }
            _ => {
                return -1;
            }
        }
    }
    return acc;
}

fn run_sparse(code: i32) -> i32 {
    dispatch match code {
        0 => { return 10; }
        100000 => { return 32; }
        _ => { return 0; }
    }
}

fn run_exhaustive_enum(op: Op) -> i32 {
    dispatch match op {
        Op.Inc => { return 1; }
        Op.Mul2 => { return 2; }
        Op.Done => { return 3; }
    }
}

fn main() -> i32 {
    // Each round: op 1 (+2), op 300 (+2), op 512 (+4), op 300 (+2) = +10; 4 rounds => 40
    const vm_res = run_threaded_vm(4);
    if vm_res != 40 {
        return 1;
    }
    const sparse = run_sparse(0) + run_sparse(100000) + run_sparse(7);
    if sparse != 42 {
        return 2;
    }
    if run_exhaustive_enum(Op.Inc) + run_exhaustive_enum(Op.Mul2) != 3 {
        return 3;
    }
    return 42;
}
"#,
    );

    let c_out = workspace.0.join("threaded_dispatch.c");
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&source)
        .arg("-o")
        .arg(&c_out)
        .output()
        .unwrap();
    assert!(
        emit.status.success(),
        "{}",
        String::from_utf8_lossy(&emit.stderr)
    );
    let emitted = std::fs::read_to_string(&c_out).unwrap();
    assert!(
        emitted.contains("static const void *const zeo_jt_"),
        "expected read-only direct-threaded table:\n{emitted}"
    );
    assert!(
        emitted.matches("goto *zeo_jt_").count() >= 3,
        "expected per-arm direct-threaded jumps in emitted C:\n{emitted}"
    );
    let (threaded_part, rest_part) = emitted
        .split_once("zeo_entry_1:")
        .expect("expected direct-threaded entry label in emitted C");
    assert!(
        !threaded_part.contains("zeo_match_end_"),
        "unexpected match_end bounce in direct-threaded loop:\n{threaded_part}"
    );
    assert!(
        rest_part.contains("__builtin_unreachable()") && rest_part.contains("__assume(0)"),
        "expected unreachable default hints for exhaustive enum:\n{rest_part}"
    );
    assert!(
        emitted.contains("case ((int32_t)(UINT64_C(100000))):"),
        "expected switch fallback for sparse huge range:\n{emitted}"
    );

    for profile in ["debug", "iteration", "shipping"] {
        let build = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(workspace.executable())
            .args(["--profile", profile])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{profile}: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert_eq!(workspace.run_exe().code(), Some(42), "{profile}");
    }
}

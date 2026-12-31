import assert from "node:assert/strict";
import { read, reject, splitOnce, succeed, type Suite } from "./support.ts";

export const cases: Suite = {
    labeled_while_break_and_continue_across_nested_match_and_if(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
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
`,
        );
        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    dispatch_match_integer_and_enum_with_loop_and_labels(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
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
`,
        );
        const cOut = workspace.path("dispatch_out.c");
        const emit = context.zeo(["emit-c", source, "-o", cOut]);
        succeed(emit);
        const emitted = read(cOut);
        assert.ok(emitted.includes("static const void *const zeo_jt_") && emitted.includes("goto *zeo_jt_"), `expected computed-goto dispatch table in emitted C:
${emitted}`);
        assert.ok(emitted.includes("switch ("), `expected switch fallback for MSVC in emitted C:
${emitted}`);

        const build = workspace.buildProgram(source);
        succeed(build);
        assert.equal(workspace.runExe().status, 42);
    },

    dispatch_match_bytecode_loop_runs_over_10000_iterations_in_debug_without_stack_overflow(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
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
`,
        );
        for (const profile of ["debug", "iteration", "shipping"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile]);
            assert.ok(build.status === 0, `${profile}: ${build.stderr}`);
            assert.equal(workspace.runExe().status, 42, `${profile}`);
        }
    },

    rejects_invalid_labeled_loops_and_dispatch_matches(context) {
        const workspace = context.workspace();
        for (const [body, diagnostic] of [
            [
                "fn main() -> i32 { while true { break 'missing; } return 0; }",
                "undeclared loop label",
            ],
            [
                "fn main() -> i32 { while true { continue 'missing; } return 0; }",
                "undeclared loop label",
            ],
            [
                "fn main() -> i32 { const x: i32 = 1; dispatch match x { 0 if true => {} _ => {} } return 0; }",
                "dispatch match arms cannot have guards",
            ],
            [
                "fn main() -> i32 { const x: i32 = 1; match x { 0 => {} 1 => {} } return 0; }",
                "non-exhaustive integer match",
            ],
            [
                "fn main() -> i32 { const x: i32 = 1; match x { 0 => {} 0 => {} _ => {} } return 0; }",
                "unreachable match arm",
            ],
            [
                "fn main() -> i32 { const x: u8 = 1; match x { 256 => {} _ => {} } return 0; }",
                "outside u8 range",
            ],
        ]) {
            const source = workspace.source(body);
            const check = context.zeo(["check", source]);
            reject(check);
            const stderr = check.stderr;
            assert.ok(stderr.includes(diagnostic), `expected '${diagnostic}' in stderr:
${stderr}`);
        }
    },

    direct_threaded_dispatch_wide_tables_sparse_fallback_and_exhaustive_enum(context) {
        const workspace = context.workspace();
        const source = workspace.source(
            `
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
`,
        );

        const cOut = workspace.path("threaded_dispatch.c");
        const emit = context.zeo(["emit-c", source, "-o", cOut]);
        succeed(emit);
        const emitted = read(cOut);
        assert.ok(emitted.includes("static const void *const zeo_jt_"), `expected read-only direct-threaded table:
${emitted}`);
        assert.ok(emitted.split("goto *zeo_jt_").length - 1 >= 3, `expected per-arm direct-threaded jumps in emitted C:
${emitted}`);
        let [threadedPart, restPart] = splitOnce(emitted, "zeo_entry_1:");
        assert.ok(!threadedPart.includes("zeo_match_end_"), `unexpected match_end bounce in direct-threaded loop:
${threadedPart}`);
        assert.ok(restPart.includes("__builtin_unreachable()") && restPart.includes("__assume(0)"), `expected unreachable default hints for exhaustive enum:
${restPart}`);
        assert.ok(emitted.includes("case ((int32_t)(UINT64_C(100000))):"), `expected switch fallback for sparse huge range:
${emitted}`);

        for (const profile of ["debug", "iteration", "shipping"]) {
            const build = context.zeo(["build", source, "-o", workspace.executable(), "--profile", profile]);
            assert.ok(build.status === 0, `${profile}: ${build.stderr}`);
            assert.equal(workspace.runExe().status, 42, `${profile}`);
        }
    },
};

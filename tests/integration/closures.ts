import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { read, write, succeed, reject, root, lines } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    executes_explicit_shared_exclusive_and_owned_captures(context) {
        const work = context.workspace();
        const source = read(join(root, "examples/closures.zeo"));
        work.runProgram(source);
        const output = work.programCommand(source, false);
        succeed(output);
        const c = read(work.path("output.c"));
        assert.ok(!c.includes("malloc("));
        assert.ok(!c.includes("zeo_fixed_allocate("));
        assert.ok(!c.includes("(*zeo_closure"));
    },
    rejects_capture_escapes_copies_conflicts_and_missing_cleanup(context) {
        const prefix =
            "fn read(x: &i32) -> i32 { return *x; } fn write(x: &mut i32) -> i32 { *x = 42; return *x; } resource struct File { id: i32 } fn close(f: File) -> i32 {const id = f.id; unsafe {intrinsic.ownership.assume_released(move f);} return id;}";
        const cases = [
            [
                "fn main() -> i32 {var x=42; const c=closure [&x] read; x=1; return intrinsic.closure.call(c);}",
                "borrow",
            ],
            [
                "fn main() -> i32 {var x=42; const c=closure [&mut x] write; const other=c; return intrinsic.closure.call(move other);}",
                "move",
            ],
            [
                "fn main() -> i32 {const f=File{id:42}; const c=closure [move f] close; return 42;}",
                "resource",
            ],
            [
                "fn main() -> i32 {const f=File{id:42}; const c=closure [move f] close; return intrinsic.closure.call(c);}",
                "move",
            ],
            [
                "fn bad<'a>(input: &'a i32) -> Closure<'a, read, 1> {const local=42; return closure [&local] read;} fn main()->i32{return 42;}",
                "returned borrow",
            ],
            [
                "fn main() -> i32 {const x=42; const c=closure [x] read; return intrinsic.closure.call(c);}",
                "explicit",
            ],
            [
                "fn main() -> i32 {const c=closure [] read; return intrinsic.closure.call(c);}",
                "argument count",
            ],
            [
                "fn main() -> i32 {const f=File{id:42}; const c=closure [move f] close; intrinsic.closure.call(move c); return intrinsic.closure.call(move c);}",
                "moved",
            ],
        ];
        for (const [body, expected] of cases) {
            const output = context.workspace().programCommand(`${prefix} ${body}`, false);
            const error = output.stderr;
            const diagnostics = lines(error).filter((line) => line.includes(": error:")).join(`
`);
            assert.ok(
                output.status === 1 && diagnostics.includes(expected),
                `expected ${expected}: ${error}`,
            );
        }
    },
    retains_capture_borrows_while_evaluating_call_arguments(context) {
        const source =
            "fn add(x: &i32, y: i32) -> i32 { return *x + y; } fn change(x: &mut i32) -> i32 {*x=0; return 2;} fn main() -> i32 {var x=40; const c=closure [&x] add; return intrinsic.closure.call(c, change(&mut x));}";
        const output = context.workspace().programCommand(source, false);
        reject(output);
        assert.ok(output.stderr.includes("access conflicts with a live borrow"));
    },
    closes_owned_captures_on_success_and_error_exits(context) {
        context.workspace().runProgram(`
        resource struct Token { id: i32 }
        fn release(value: Token) -> void { unsafe {intrinsic.ownership.assume_released(move value);} }
        fn attempt(fail: bool) -> Result<i32, i32> {
            const token = Token { id: 42 };
            const cleanup = closure [move token] release;
            defer intrinsic.closure.call(move cleanup);
            if fail { return Result.Err(42); }
            return Result.Ok(42);
        }
        fn main() -> i32 {
            match attempt(true) {Result.Ok(value)=>{return 1;} Result.Err(error)=>{if error!=42{return 2;}}}
            match attempt(false) {Result.Ok(value)=>{return value;} Result.Err(error)=>{return 3;}}
        }
    `);
    },
    resolves_closure_types_across_modules_and_rejects_recursive_signatures(context) {
        const work = context.workspace();
        mkdirSync(work.path("api"), { recursive: true });
        work.write(
            "api/api.zeo",
            "pub fn add(x:&i32,y:i32)->i32{return *x+y;} private fn hidden(x:&i32,y:i32)->i32{return *x+y;} pub fn private_body<'a>(x:&'a i32)->Closure<'a,hidden,1>{return closure [move x] hidden;} pub fn make<'a>(x:&'a i32)->Closure<'a,add,1>{return closure [move x] add;}",
        );
        work.runProgram(
            "use api; fn main()->i32{const x=40; const c:Closure<api.add,1> =api.make(&x); if intrinsic.closure.call(c,2)!=42{return 1;} const opaque=api.private_body(&x); return intrinsic.closure.call(opaque,2);}",
        );
        const output = work.programCommand(
            "fn recurse(c:Closure<recurse,1>)->i32{return 42;} fn main()->i32{return 42;}",
            false,
        );
        reject(output);
        assert.ok(output.stderr.includes("recursive closure signatures"));
    },
};

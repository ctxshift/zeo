import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { read, succeed, reject, root, lines, writeSource } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    suspends_and_resumes_in_stable_caller_storage(context) {
        const work = context.workspace();
        const source = read(join(root, "examples/async_frames.zeo"));
        work.runProgram(source);
        const output = work.programCommand(source, false);
        succeed(output);
        const c = read(work.path("output.c"));
        assert.ok(c.includes("_frame"));
        assert.ok(c.includes("zeo_resume_"));
        assert.ok(!c.includes("malloc("));
    },
    specializes_generic_async_tasks_with_inferred_storage(context) {
        context.workspace().runProgram(`
use intrinsic;
async fn identity<T>(value: T) -> T {
    await intrinsic.task.suspend();
    return move value;
}
fn main() -> i32 {
    const pending = identity::<i32>(42);
    var storage = intrinsic.task.storage_for(&pending);
    const running = intrinsic.task.start(&mut storage, move pending);
    return intrinsic.task.run(move running);
}
`);
    },
    specializes_typed_task_driver(context) {
        context.workspace().runProgram(`
use intrinsic;
async fn answer() -> i32 {
    await intrinsic.task.suspend();
    return 42;
}
async fn flag() -> bool {
    await intrinsic.task.suspend();
    return true;
}
async fn borrowed(value: &i32) -> i32 {
    await intrinsic.task.suspend();
    return *value;
}
fn drive<T: AsyncTask>(pending: T) -> T.Output {
    var storage = intrinsic.task.storage_for(&pending);
    const running = intrinsic.task.start(&mut storage, move pending);
    return intrinsic.task.run(move running);
}
fn main() -> i32 {
    if !drive::<Task<flag>>(flag()) {
        return 1;
    }
    const value = 40;
    return drive::<Task<answer>>(answer()) - 40 + drive::<Task<borrowed>>(borrowed(&value));
}
`);
    },
    generic_driver_creates_root_after_opening_borrowed_state(context) {
        context.workspace().runProgram(`
use intrinsic;
resource struct Loop { value: i32 }
async fn root(loop: &Loop) -> i32 {
    await intrinsic.task.suspend();
    return (*loop).value;
}
fn drive<T: AsyncTask>() -> T.Output {
    const loop = Loop { value: 42 };
    const pending: T = intrinsic.task.create(&loop);
    var storage = intrinsic.task.storage_for(&pending);
    const running = intrinsic.task.start(&mut storage, move pending);
    const result = intrinsic.task.run(move running);
    unsafe { intrinsic.ownership.assume_released(move loop); }
    return move result;
}
fn main() -> i32 { return drive::<Task<root>>(); }
`);
    },
    generic_async_driver_accepts_borrowed_context_fields(context) {
        context.workspace().runProgram(`
use intrinsic;
struct Paths { input: Text, output: Text }
async fn root(paths: &Paths) -> i32 {
    await intrinsic.task.suspend();
    if intrinsic.text.len((*paths).input) == 1 && intrinsic.text.len((*paths).output) == 2 {
        return 42;
    }
    return 1;
}
fn drive<T: AsyncTask, A>(context: &A) -> T.Output {
    const pending: T = intrinsic.task.create(context);
    var storage = intrinsic.task.storage_for(&pending);
    return intrinsic.task.run(intrinsic.task.start(&mut storage, move pending));
}
fn main() -> i32 {
    const input_bytes: [u8; 1] = [65];
    const output_bytes: [u8; 2] = [66, 67];
    match intrinsic.text.validate(&input_bytes) {
        Result.Err(_) => { return 2; }
        Result.Ok(input) => {
            match intrinsic.text.validate(&output_bytes) {
                Result.Err(_) => { return 3; }
                Result.Ok(output) => {
                    const paths = Paths { input: input, output: output };
                    return drive::<Task<root>, Paths>(&paths);
                }
            }
        }
    }
}
`);
    },
    generic_async_driver_preserves_borrow_conflicts(context) {
        const output = context.workspace().programCommand(
            `
use intrinsic;
struct Paths { input: Text }
async fn root(paths: &Paths) -> i32 { return intrinsic.text.len((*paths).input); }
fn drive<T: AsyncTask, A>(context: &A) -> T.Output {
    const pending: T = intrinsic.task.create(context);
    var storage = intrinsic.task.storage_for(&pending);
    return intrinsic.task.run(intrinsic.task.start(&mut storage, move pending));
}
fn main() -> i32 {
    var bytes: [u8; 1] = [65];
    match intrinsic.text.validate(&bytes) {
        Result.Err(_) => { return 1; }
        Result.Ok(input) => {
            const paths = Paths { input: input };
            bytes[0] = 0;
            return drive::<Task<root>, Paths>(&paths);
        }
    }
}
`,
            false,
        );
        reject(output);
        assert.ok(output.stderr.includes("live borrow"), `${output.stderr}`);
    },
    rejects_invalid_generic_task_construction(context) {
        for (const [source, message] of [
            [
                "use intrinsic; fn drive<T:AsyncTask>(pending:T)->T.Output{var slot=intrinsic.task.storage_for(&pending);const running=intrinsic.task.start(&mut slot,move pending);return intrinsic.task.run(move running);} fn main()->i32{return drive::<i32>(42);}",
                "AsyncTask requires an unstarted task type",
            ],
            [
                "use intrinsic; async fn root()->i32{return 42;} fn main()->i32{const pending=intrinsic.task.create();return 42;}",
                "task.create needs an expected Task type",
            ],
            [
                "use intrinsic; async fn root(value:i32)->i32{return value;} fn main()->i32{const pending:Task<root> = intrinsic.task.create();var slot=intrinsic.task.storage_for(&pending);return intrinsic.task.run(intrinsic.task.start(&mut slot,move pending));}",
                "task.create expects 1 root arguments",
            ],
            [
                "use intrinsic; async fn root()->i32{return 42;} fn main()->i32{var slot=intrinsic.task.storage_for(&root());return 42;}",
                "task.storage_for requires &name",
            ],
        ]) {
            const output = context.workspace().programCommand(source, false);
            reject(output);
            assert.ok(output.stderr.includes(message), `${output.stderr}`);
        }
    },
    rejects_running_frame_moves_reclamation_and_leaks(context) {
        const prefix = "async fn work(value:i32)->i32{await intrinsic.task.suspend();return value;}";
        const cases = [
            [
                "const future=work(42);var storage=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut storage,move future);const copied=storage;return intrinsic.task.run(move running);",
                "borrow",
            ],
            [
                "const future=work(42);var storage=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut storage,move future);storage=intrinsic.task.storage(work);return intrinsic.task.run(move running);",
                "borrow",
            ],
            [
                "const future=work(42);var storage=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut storage,move future);intrinsic.ownership.leak(move running);return 42;",
                "complete",
            ],
            [
                "const future=work(42);var storage=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut storage,move future);return 42;",
                "unreleased",
            ],
            ["const future=work(42);return 42;", "unreleased"],
            ["return await work(42);", "async function"],
            [
                "const future=work(42);var storage=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut storage,move future);defer intrinsic.task.run(move running);return 42;",
                "deferred",
            ],
        ];
        for (const [body, expected] of cases) {
            const output = context.workspace().programCommand(`${prefix} fn main()->i32{${body}}`, false);
            const error = output.stderr;
            const diagnostics = lines(error).filter((line) => line.includes(": error:")).join(`
`);
            assert.ok(
                output.status === 1 && diagnostics.includes(expected),
                `expected ${expected}: ${error}`,
            );
        }
    },
    runs_control_flow_results_and_explicit_cleanup_after_suspension(context) {
        context.workspace().runProgram(`
        resource struct File { id:i32 }
        fn close(file:File)->void {unsafe{intrinsic.ownership.assume_released(move file);}}
        async fn child(value:i32)->Result<i32,i32> {await intrinsic.task.suspend();if value==2{return Result.Err(42);}return Result.Ok(value);}
        async fn work(fail:bool)->Result<i32,i32> {
            const file=File{id:42}; defer close(move file);
            var i=0;
            while i<2 {const number=try await child(i);i=number+1;}
            if fail {const bad=try await child(2);return Result.Ok(bad);}
            match await child(40) {Result.Ok(value)=>{await intrinsic.task.suspend();return Result.Ok(value+2);} Result.Err(error)=>{return Result.Err(error);}}
        }
        fn execute(fail:bool)->i32 {const future=work(fail);var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,move future);match intrinsic.task.run(move running){Result.Ok(value)=>{return value;}Result.Err(error)=>{return error;}}}
        fn main()->i32 {if execute(true)!=42{return 1;}return execute(false);}
    `);
    },
    rejects_recursive_frames_and_completion_laundering(context) {
        const cases = [
            [
                "async fn work()->i32{return await work();} fn main()->i32{return 42;}",
                "recursive caller-owned",
            ],
            [
                "async fn child()->i32{await intrinsic.task.suspend();return 42;} async fn wrapper(handle:RunningTask<child>)->i32{return intrinsic.task.run(move handle);} fn main()->i32{const future=child();var slot=intrinsic.task.storage(child);const running=intrinsic.task.start(&mut slot,move future);const outer=wrapper(move running);intrinsic.ownership.leak(move outer);return 42;}",
                "must complete",
            ],
            [
                "async fn work()->i32{return 42;} fn bad<'a>(input:&'a i32)->RunningTask<'a,work>{var slot=intrinsic.task.storage(work);return intrinsic.task.start(&mut slot,work());} fn main()->i32{return 42;}",
                "returned borrow",
            ],
        ];
        for (const [source, expected] of cases) {
            const output = context.workspace().programCommand(source, false);
            const error = output.stderr;
            assert.ok(output.status === 1 && error.includes(expected), `expected ${expected}: ${error}`);
        }
    },
    invalidates_allocating_callers_only_when_observed_frame_changes(context) {
        const work = context.workspace();
        const app = work.path("app");
        mkdirSync(app, { recursive: true });
        work.write(
            "app/main.zeo",
            "fn main()->i32{const future=work();var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,move future);return intrinsic.task.run(move running)+other();}",
        );
        work.write("app/other.zeo", "fn other()->i32{return 0;}");
        const helper = work.path("app/helper.zeo");
        writeSource(helper, "async fn work()->i32{await intrinsic.task.suspend();return 42;}");
        const build = () => {
            const output = context.zeo([
                "build",
                app,
                "-o",
                work.path("program.exe"),
                "--cache-dir",
                work.path("cache"),
                "--explain",
            ]);
            succeed(output);
            return output.stderr;
        };
        build();
        const warm = build();
        assert.ok(!warm.includes("reuse disabled"), warm);
        assert.ok(warm.includes("check: reused") && warm.includes("object /main.zeo: reused"), `${warm}`);
        writeSource(helper, "async fn work()->i32{await intrinsic.task.suspend();return 43;}");
        const body = build();
        assert.ok(
            body.includes("object /main.zeo: reused") && body.includes("object /helper.zeo: compiled"),
            `${body}`,
        );
        writeSource(
            helper,
            "async fn work()->i32{const extra=[40,0];await intrinsic.task.suspend();return extra[0]+2;}",
        );
        const layout = build();
        assert.ok(
            layout.includes("object /main.zeo: compiled") && layout.includes("object /other.zeo: reused"),
            `${layout}`,
        );
        assert.equal(context.run(work.path("program.exe")).status, 42);
    },
    preserves_external_borrows_and_returns_owning_results(context) {
        context.workspace().runProgram(`
        resource struct File {id:i32}
        async fn work(value:&mut i32)->File {await intrinsic.task.suspend();*value=*value+2;return File{id:*value};}
        fn main()->i32 {var value=40;const future=work(&mut value);var slot=intrinsic.task.storage(work);const handle=intrinsic.task.start(&mut slot,move future);const file=intrinsic.task.run(move handle);const answer=file.id;unsafe{intrinsic.ownership.assume_released(move file);}if value!=42{return 1;}return answer;}
    `);
        const source =
            "async fn work(value:&mut i32)->i32{await intrinsic.task.suspend();*value=42;return *value;}fn main()->i32{var value=0;const future=work(&mut value);var slot=intrinsic.task.storage(work);const handle=intrinsic.task.start(&mut slot,move future);value=1;return intrinsic.task.run(move handle);}";
        const output = context.workspace().programCommand(source, false);
        reject(output);
        assert.ok(output.stderr.includes("live borrow"));
    },
};

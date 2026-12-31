import assert from "node:assert/strict";
import { join } from "node:path";
import { read, root } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    cancellation_before_poll_awaits_shielded_shutdown_and_retains_request(context) {
        context.workspace().runProgram(read(join(root, "examples/cancellation.zeo")));
    },
    noncooperating_work_finishes_and_returns_its_owning_result(context) {
        context.workspace().runProgram(`
        resource struct File { id:i32 }
        fn close(file:File)->void{unsafe{intrinsic.ownership.assume_released(move file);}}
        async fn foreign_operation(token:CancelToken, value:&mut i32)->Result<File,Cancelled>{
            await intrinsic.task.suspend();
            *value=42;
            return Result.Ok(File{id:42});
        }
        fn main()->i32{
            const source=intrinsic.cancel.source();var value=0;
            const future=foreign_operation(intrinsic.cancel.token(&source),&mut value);
            var slot=intrinsic.task.storage(foreign_operation);
            const running=intrinsic.task.start(&mut slot,move future);
            const ready=intrinsic.task.poll(&running);
            intrinsic.cancel.request(&source);
            match intrinsic.task.run(move running){
                Result.Ok(file)=>{const id=file.id;close(move file);if ready || value!=42{return 2;}return id;}
                Result.Err(error)=>{return 3;}
            }
        }
    `);
    },
    cancellation_does_not_waive_completion_or_token_lifetimes(context) {
        const cases = [
            [
                "fn bad()->CancelToken{const source=intrinsic.cancel.source();return intrinsic.cancel.token(&source);}fn main()->i32{return 42;}",
                "returned borrow",
            ],
            [
                "fn main()->i32{var source=intrinsic.cancel.source();const token=intrinsic.cancel.token(&source);source=intrinsic.cancel.source();if intrinsic.cancel.requested(token){return 0;}return 42;}",
                "borrow",
            ],
            [
                "async fn work(token:CancelToken)->void{await intrinsic.task.suspend();} fn main()->i32{const source=intrinsic.cancel.source();var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,work(intrinsic.cancel.token(&source)));intrinsic.cancel.request(&source);intrinsic.ownership.leak(move running);return 42;}",
                "must complete",
            ],
            [
                "async fn work()->void{defer {await intrinsic.task.suspend();}}fn main()->i32{return 42;}",
                "deferred",
            ],
        ];
        for (const [source, expected] of cases) {
            const output = context.workspace().programCommand(source, false);
            const error = output.stderr;
            assert.ok(output.status === 1 && error.includes(expected), `expected ${expected}: ${error}`);
        }
    },
    explicit_checks_propagate_typed_errors_after_a_suspension(context) {
        context.workspace().runProgram(`
        fn token<'a>(source:&'a CancelSource)->CancelToken<'a>{return intrinsic.cancel.token(source);}
        async fn work(token:CancelToken)->Result<i32,Cancelled>{
            try intrinsic.cancel.check(token);
            await intrinsic.task.suspend();
            try intrinsic.cancel.check(token);
            return Result.Ok(0);
        }
        fn main()->i32{
            const source=intrinsic.cancel.source();var slot=intrinsic.task.storage(work);
            const running=intrinsic.task.start(&mut slot,work(token(&source)));
            const ready=intrinsic.task.poll(&running);
            intrinsic.cancel.request(&source);
            match intrinsic.task.run(move running){
                Result.Ok(value)=>{return value;}
                Result.Err(error)=>{if ready{return 1;}return 42;}
            }
        }
    `);
    },
    mixed_task_captures_preserve_exclusive_data_access(context) {
        for (const access of ["const copied=value;", "value=7;"]) {
            const source = `
            async fn work(token:CancelToken,value:&mut i32)->void{await intrinsic.task.suspend();*value=42;}
            fn main()->i32{
                const source=intrinsic.cancel.source();var value=0;var slot=intrinsic.task.storage(work);
                const running=intrinsic.task.start(&mut slot,work(intrinsic.cancel.token(&source),&mut value));
                intrinsic.cancel.request(&source);${access}
                intrinsic.task.run(move running);return value;
            }
        `;
            const output = context.workspace().programCommand(source, false);
            const error = output.stderr;
            assert.ok(output.status === 1 && error.includes("live borrow"), `${error}`);
        }
    },
    exclusive_reborrows_of_region_storage_exclude_independent_reads(context) {
        const output = context.workspace().programCommand(
            `fn run() -> Result<i32,AllocError> {
 var backing:[u8;4]=[0,0,0,0];
 var arena=intrinsic.arena.init(&mut backing); defer intrinsic.arena.end(move arena);
 var session=intrinsic.arena.begin(&mut arena); defer intrinsic.region.end(move session);
 const bytes=try intrinsic.region.allocate(&session,4,0);
 const exclusive=&mut bytes[0];
 const observed=bytes[0];
 *exclusive=42;
 return Result.Ok(intrinsic.num.assert_exact(i32,observed));
}
fn main()->i32{match run(){Result.Ok(value)=>{return value;}Result.Err(error)=>{return 1;}}}
`,
            false,
        );
        const error = output.stderr;
        assert.ok(output.status === 1 && error.includes("live borrow"), `${error}`);
    },
};

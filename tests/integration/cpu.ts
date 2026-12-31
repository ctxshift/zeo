import assert from "node:assert/strict";
import { join } from "node:path";
import { read, succeed, root, suffix, cCompiler, writeSource } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    executes_parallel_jobs_on_explicit_worker_storage(context) {
        context.workspace().runProgram(read(join(root, "examples/parallel.zeo")));
    },
    awaits_worker_completion_and_preserves_owning_results(context) {
        context.workspace().runProgram(`
        resource struct File{id:i32}
        fn close(file:File)->void{unsafe{intrinsic.ownership.assume_released(move file);}}
        portable async fn job(file:File)->File{await intrinsic.task.suspend();return move file;}
        async fn launch()->i32{
            var executor=intrinsic.cpu.storage(job);
            match intrinsic.cpu.start(&mut executor,job(File{id:42})){
                Result.Ok(worker)=>{
                    const file=await intrinsic.cpu.join(move worker);
                    const id=file.id;close(move file);intrinsic.cpu.shutdown(&mut executor);return id;
                }
                Result.Err(future)=>{
                    const file=await move future;const id=file.id;close(move file);return id;
                }
            }
        }
        fn main()->i32{var slot=intrinsic.task.storage(launch);const running=intrinsic.task.start(&mut slot,launch());return intrinsic.task.run(move running);}
    `);
    },
    rejects_affine_inputs_leaks_and_premature_shutdown(context) {
        const source = read(join(root, "examples/parallel.zeo"));
        for (const replacement of [
            "intrinsic.ownership.leak(move first);return 42;",
            "intrinsic.cpu.shutdown(&mut left);intrinsic.cpu.run(move first);return 42;",
            "left=intrinsic.cpu.storage(job);intrinsic.cpu.run(move first);return 42;",
            "return 42;",
        ]) {
            const start = source.indexOf("            match intrinsic.cpu.start(&mut right");
            assert.ok(start >= 0, "parallel example is missing the second worker");
            const bad = `${source.slice(0, start)}${replacement}}}}`;
            const output = context.workspace().programCommand(bad, false);
            const error = output.stderr;
            assert.ok(
                output.status === 1 &&
                    (error.includes("borrow") || error.includes("complete") || error.includes("unreleased")),
                `${error}`,
            );
        }
        for (const source of [
            "local struct Handle{id:i32}async fn job(h:Handle)->i32{return h.id;}fn main()->i32{var executor=intrinsic.cpu.storage(job);match intrinsic.cpu.start(&mut executor,job(Handle{id:42})){Result.Ok(w)=>{return intrinsic.cpu.run(move w);}Result.Err(f)=>{intrinsic.task.discard(move f);return 1;}}}",
            "async fn job(value:&CellI32)->i32{return intrinsic.cell.get(value);}fn main()->i32{const c=intrinsic.cell.i32(42);var executor=intrinsic.cpu.storage(job);match intrinsic.cpu.start(&mut executor,job(&c)){Result.Ok(w)=>{return intrinsic.cpu.run(move w);}Result.Err(f)=>{intrinsic.task.discard(move f);return 1;}}}",
        ]) {
            const output = context.workspace().programCommand(source, false);
            assert.ok(output.status === 1 && output.stderr.includes("thread-affine"), `${output.stderr}`);
        }
    },
    failed_worker_admission_returns_the_original_owning_task(context) {
        const work = context.workspace();
        const source = `
        resource struct File{id:i32}
        fn close(file:File)->void{unsafe{intrinsic.ownership.assume_released(move file);}}
        portable async fn job(file:File)->File{return move file;}
        async fn launch()->i32{
            var executor=intrinsic.cpu.storage(job);
            match intrinsic.cpu.start(&mut executor,job(File{id:42})){
                Result.Ok(worker)=>{const file=await intrinsic.cpu.join(move worker);close(move file);return 1;}
                Result.Err(future)=>{const file=await move future;const id=file.id;close(move file);intrinsic.cpu.shutdown(&mut executor);return id;}
            }
        }
        fn main()->i32{var slot=intrinsic.task.storage(launch);const running=intrinsic.task.start(&mut slot,launch());return intrinsic.task.run(move running);}
    `;
        const output = work.programCommand(source, false);
        succeed(output);
        const path = work.path("output.c");
        const c = read(path);
        assert.ok(c.includes("if (zeo_worker_start("));
        writeSource(path, c.replaceAll("if (zeo_worker_start(", "if (false && zeo_worker_start("));
        const exe = work.path(`failed${suffix}`);
        const driver = cCompiler();
        const flags =
            process.platform === "win32"
                ? ["/nologo", "/std:c11", "/TC", path, `/Fe${exe}`, `/Fo${work.path("failed.obj")}`]
                : ["-std=c11", "-pedantic-errors", "-pthread", path, "-o", exe];
        succeed(context.exec(driver, flags, { cwd: work.directory }));
        assert.equal(context.run(exe).status, 42);
    },
};

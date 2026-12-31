import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { read, reject, root, succeed } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    derives_permissions_for_records_closures_and_async_tasks(context) {
        context.workspace().runProgram(read(join(root, "examples/transfer.zeo")));
        context.workspace().runProgram(`
        struct Job{value:i32}
        fn add(job:Job,value:i32)->i32{return job.value+value;}
        fn main()->i32{const job=Job{value:40};const environment=closure [move job] add;intrinsic.thread.require_send(&environment);intrinsic.thread.require_sync(&environment);return intrinsic.closure.call(environment,2);}
    `);
    },
    accepts_local_uses_and_rejects_nested_affine_transfers_and_promises(context) {
        const local =
            "local struct Handle{value:i32} async fn work(handle:Handle)->i32{await intrinsic.task.suspend();return handle.value;}fn main()->i32{const future=work(Handle{value:42});var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,move future);return intrinsic.task.run(move running);}";
        context.workspace().runProgram(local);
        for (const source of [
            local.replace("var slot=", "intrinsic.thread.require_send(&future);var slot="),
            local.replace("async fn work", "portable async fn work"),
            "local struct Handle{value:i32}struct Wrapper{handle:Handle}fn main()->i32{const wrapper=Wrapper{handle:Handle{value:42}};intrinsic.thread.require_send(&wrapper);return 42;}",
            "fn main()->i32{const source=intrinsic.cancel.source();intrinsic.thread.require_sync(&source);return 42;}",
            "async fn child()->i32{const source=intrinsic.cancel.source();const token=intrinsic.cancel.token(&source);await intrinsic.task.suspend();if intrinsic.cancel.requested(token){return 0;}return 42;}portable async fn parent()->i32{return await child();}fn main()->i32{return 42;}",
            "local struct Handle{value:i32}fn work(h:Handle)->i32{return h.value;}fn main()->i32{const h=Handle{value:42};const environment=closure [move h] work;unsafe{intrinsic.thread.require_send(&environment);}return intrinsic.closure.call(environment);}",
        ]) {
            const result = context.workspace().programCommand(source, false);
            reject(result);
            assert.match(result.stderr, /thread-affine|concurrent shared access/);
        }
    },
    permission_changes_recheck_callers_without_changing_c_layout(context) {
        const workspace = context.workspace();
        const source =
            "struct Value{value:i32} async fn work()->i32{const v=Value{value:42};await intrinsic.task.suspend();return v.value;}fn main()->i32{const future=work();var slot=intrinsic.task.storage(work);const running=intrinsic.task.start(&mut slot,move future);return intrinsic.task.run(move running);}";
        const changed = source.replace("struct Value", "local struct Value");
        succeed(workspace.programCommand(source, false));
        const before = readFileSync(workspace.path("output.c"));
        succeed(workspace.programCommand(changed, false));
        assert.deepEqual(readFileSync(workspace.path("output.c")), before);

        const build = (text: string) => {
            const result = context.zeo([
                "build",
                workspace.source(text),
                "-o",
                workspace.path("cached.exe"),
                "--cache-dir",
                workspace.path("cache"),
                "--explain",
            ]);
            succeed(result);
            return result.stderr;
        };
        build(source);
        build(source);
        const changedLog = build(changed);
        assert.ok(changedLog.includes("check: checked"), changedLog);
        assert.ok(!changedLog.includes("reuse disabled"), changedLog);
        assert.ok(changedLog.includes("object /input.zeo: reused"), changedLog);
        assert.ok(changedLog.includes("transfer changed"), changedLog);

        const checked = source.replace("var slot=", "intrinsic.thread.require_send(&future);var slot=");
        succeed(workspace.programCommand(checked, true));
        const result = workspace.programCommand(checked.replace("struct Value", "local struct Value"), true);
        reject(result);
        assert.ok(result.stderr.includes("thread-affine"), result.stderr);
    },
    send_raw_ptr_provides_audited_send_sync_escape_hatch(context) {
        for (const rejected of [
            "fn main() -> i32 { var s: [u8; 8] = [0; 8]; var a = intrinsic.mem.fixed(&mut s); var b = intrinsic.mem.allocate_or_panic(&mut a, 8, 0); const p = intrinsic.mem.raw(&mut b); intrinsic.thread.require_send(&p); intrinsic.mem.release(move b); intrinsic.mem.end(move a); return 0; }",
            "fn main() -> i32 { var s: [u8; 8] = [0; 8]; var a = intrinsic.mem.fixed(&mut s); var b = intrinsic.mem.allocate_or_panic(&mut a, 8, 0); const p = intrinsic.mem.raw(&mut b); intrinsic.thread.require_sync(&p); intrinsic.mem.release(move b); intrinsic.mem.end(move a); return 0; }",
            "fn main() -> i32 { var s: [u8; 8] = [0; 8]; var a = intrinsic.mem.fixed(&mut s); var b = intrinsic.mem.allocate_or_panic(&mut a, 8, 0); const p = intrinsic.mem.raw(&mut b); const sp = intrinsic.thread.send_raw(p); intrinsic.mem.release(move b); intrinsic.mem.end(move a); return 0; }",
        ]) {
            const output = context.workspace().programCommand(rejected, false);
            reject(output);
        }
        context.workspace().runProgram(`
        struct SharedSlot { ptr: SendRawPtr }
        fn update_slot(ptr: SendRawPtr) -> u32 {
            const raw = intrinsic.thread.raw_ptr(ptr);
            unsafe {
                const prev = intrinsic.mem.raw_read_u32(raw, 0);
                intrinsic.mem.raw_write_u32(raw, 0, prev + 2);
                return intrinsic.mem.raw_read_u32(raw, 0);
            }
        }
        async fn worker(slot: SharedSlot) -> u32 {
            return update_slot(slot.ptr);
        }
        fn main() -> i32 {
            var storage: [u8; 16] = [0; 16];
            var allocator = intrinsic.mem.fixed(&mut storage);
            var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 16, 0);
            const raw = intrinsic.mem.raw(&mut buffer);
            unsafe {
                intrinsic.mem.raw_write_u32(raw, 0, 40);
                const sp = intrinsic.thread.send_raw(raw);
                intrinsic.thread.require_send(&sp);
                intrinsic.thread.require_sync(&sp);
                const slot = SharedSlot { ptr: sp };
                intrinsic.thread.require_send(&slot);
                intrinsic.thread.require_sync(&slot);
                var executor = intrinsic.cpu.storage(worker);
                match intrinsic.cpu.start(&mut executor, worker(slot)) {
                    Result.Ok(running) => {
                        const got = intrinsic.cpu.run(move running);
                        intrinsic.cpu.shutdown(&mut executor);
                        if got != 42 {
                            intrinsic.mem.release(move buffer);
                            intrinsic.mem.end(move allocator);
                            return 1;
                        }
                    }
                    Result.Err(future) => {
                        intrinsic.task.discard(move future);
                        intrinsic.cpu.shutdown(&mut executor);
                        intrinsic.mem.release(move buffer);
                        intrinsic.mem.end(move allocator);
                        return 2;
                    }
                }
            }
            intrinsic.mem.release(move buffer);
            intrinsic.mem.end(move allocator);
            return 42;
        }
        `);
    },
};

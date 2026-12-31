import assert from "node:assert/strict";
import { succeed, reject, describe, rejectWithDiagnostic } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    io_stdout_stderr_and_stdin(context) {
        const workspace = context.workspace();
        const source = `
        fn main() -> i32 {
            var storage: [u8; 64] = [0; 64];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 64, 0);
            defer intrinsic.mem.release(move buf);

            var n: usize = 0;
            match intrinsic.io.stdin_read(intrinsic.mem.slice_mut(&mut buf)) {
                Result.Ok(count) => { n = count; }
                Result.Err(_) => { return 1; }
            }
            if n != 5 { return 2; }
            const sub = intrinsic.mem.subslice(intrinsic.mem.slice(&buf), 0, n);
            match intrinsic.io.stdout_write(sub) {
                Result.Ok(w) => { if w != 5 { return 3; } }
                Result.Err(_) => { return 4; }
            }
            const err_bytes = intrinsic.text.bytes("err!");
            match intrinsic.io.stderr_write(err_bytes) {
                Result.Ok(w) => { if w != 4 { return 5; } }
                Result.Err(_) => { return 6; }
            }
            return 42;
        }
    `;
        succeed(workspace.programCommand(source, true));
        const result = context.exec(workspace.executable(), [], { runtime: true, input: "ping!" });
        assert.equal(result.status, 42, describe(result));
        assert.equal(result.stdout, "ping!");
        assert.equal(result.stderr, "err!");
    },
    wasm_targets_reject_host_os_modules(context) {
        const cases = [
            [
                "use intrinsic; fn main() -> i32 { const _ = intrinsic.env.arg_count(); return 0; }",
                "intrinsic.env is not supported on WASM targets",
            ],
            [
                'use intrinsic; fn main() -> i32 { const _ = intrinsic.io.stdout_write(intrinsic.text.bytes("a")); return 0; }',
                "intrinsic.io is not supported on WASM targets",
            ],
            [
                'use intrinsic; fn main() -> i32 { if intrinsic.fs.exists("a") { return 1; } return 0; }',
                "intrinsic.fs is not supported on WASM targets",
            ],
            [
                "use intrinsic; fn main() -> i32 { const _ = intrinsic.time.monotonic_ns(); return 0; }",
                "intrinsic.time is not supported on WASM targets",
            ],
            [
                "use intrinsic; fn take(f: File) -> void { intrinsic.fs.close(move f); } fn main() -> i32 { return 0; }",
                "intrinsic.fs.File is not supported on WASM targets",
            ],
        ];
        for (const settings of [
            "kind = 'component'\nworld = 'wasi:cli/command@0.3.0'\n",
            "kind = 'executable'\nplatform = 'wasm32-freestanding'\n",
        ]) {
            const workspace = context.workspace();
            workspace.write(
                "package.toml",
                `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
root-module = 'app'
${settings}`,
            );
            for (const [source, expected] of cases) {
                workspace.write("src/app/main.zeo", source);
                const result = workspace.zeo(["check", "package.toml", "--target", "app"]);
                rejectWithDiagnostic(result, expected);
            }
        }
    },

    env_args_and_var_capture(context) {
        const ws = context.workspace();
        const source = `
        fn main() -> i32 {
            if intrinsic.env.arg_count() != 3 {
                return 1;
            }
            var storage: [u8; 64] = [0; 64];
            var alloc = intrinsic.mem.fixed(&mut storage);
            defer intrinsic.mem.end(move alloc);
            var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 64, 0);
            defer intrinsic.mem.release(move buf);

            match intrinsic.env.arg_at(1, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(len) => {
                    if len != 5 { return 2; }
                    const view = intrinsic.mem.slice(&buf);
                    if view[0] != 104 || view[4] != 111 { return 3; }
                }
                Option.None => { return 4; }
            }

            match intrinsic.env.arg_at(99, intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 5; }
                Option.None => {}
            }

            var small_storage: [u8; 2] = [0; 2];
            var small_alloc = intrinsic.mem.fixed(&mut small_storage);
            defer intrinsic.mem.end(move small_alloc);
            var small_buf = intrinsic.mem.allocate_or_panic(&mut small_alloc, 2, 0);
            defer intrinsic.mem.release(move small_buf);
            match intrinsic.env.arg_at(1, intrinsic.mem.slice_mut(&mut small_buf)) {
                Option.Some(_) => { return 6; }
                Option.None => {}
            }

            match intrinsic.env.var("ZEO_TEST_ENV_VAR", intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(len) => {
                    if len != 4 { return 7; }
                    const view = intrinsic.mem.slice(&buf);
                    if view[0] != 122 || view[1] != 101 || view[2] != 111 || view[3] != 49 {
                        return 8;
                    }
                }
                Option.None => { return 9; }
            }

            match intrinsic.env.var("ZEO_TEST_ENV_MISSING_12345", intrinsic.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 10; }
                Option.None => {}
            }

            match intrinsic.env.var("ZEO_TEST_ENV_VAR", intrinsic.mem.slice_mut(&mut small_buf)) {
                Option.Some(_) => { return 11; }
                Option.None => {}
            }

            return 42;
        }
    `;
        const build = ws.programCommand(source, true);
        succeed(build);
        const run = context.exec(ws.executable(), ["hello", "world"], {
            runtime: true,
            env: { ["ZEO_TEST_ENV_VAR"]: "zeo1", ["ZEO_TEST_ENV_MISSING_12345"]: undefined },
        });
        assert.equal(run.status, 42);
    },
    fs_open_read_write_size_exists_close(context) {
        const ws = context.workspace();
        const file_path = ws.path("sample.txt");
        const missing_path = ws.path("missing.txt");
        const file_path_lit = JSON.stringify(file_path).slice(1, -1);
        const missing_path_lit = JSON.stringify(missing_path).slice(1, -1);
        const source = `
        fn main() -> i32 {
            if intrinsic.fs.exists("${missing_path_lit}") {
                return 1;
            }
            match intrinsic.fs.open_read("${missing_path_lit}") {
                Result.Ok(f) => { intrinsic.fs.close(move f); return 2; }
                Result.Err(err) => {
                    match err {
                        IoError.NotFound => {}
                        _ => { return 3; }
                    }
                }
            }

            match intrinsic.fs.open_write("${file_path_lit}") {
                Result.Ok(f) => {
                    var file = move f;
                    defer intrinsic.fs.close(move file);
                    const payload = intrinsic.text.bytes("hello zeo fs");
                    match intrinsic.fs.write(&mut file, payload) {
                        Result.Ok(w) => { if w != 12 { return 4; } }
                        Result.Err(_) => { return 5; }
                    }
                }
                Result.Err(_) => { return 6; }
            }

            if !intrinsic.fs.exists("${file_path_lit}") {
                return 7;
            }

            match intrinsic.fs.open_read("${file_path_lit}") {
                Result.Ok(f) => {
                    var file = move f;
                    defer intrinsic.fs.close(move file);
                    match intrinsic.fs.size(&file) {
                        Result.Ok(sz) => { if sz != 12 { return 8; } }
                        Result.Err(_) => { return 9; }
                    }
                    var storage: [u8; 32] = [0; 32];
                    var alloc = intrinsic.mem.fixed(&mut storage);
                    defer intrinsic.mem.end(move alloc);
                    var buf = intrinsic.mem.allocate_or_panic(&mut alloc, 32, 0);
                    defer intrinsic.mem.release(move buf);
                    match intrinsic.fs.read(&mut file, intrinsic.mem.slice_mut(&mut buf)) {
                        Result.Ok(n) => {
                            if n != 12 { return 10; }
                            const view = intrinsic.mem.slice(&buf);
                            if view[0] != 104 || view[11] != 115 { return 11; }
                        }
                        Result.Err(_) => { return 12; }
                    }
                }
                Result.Err(_) => { return 13; }
            }

            return 42;
        }
    `;
        ws.runProgram(source);
    },
    fs_file_enforces_close_noncopy_send_and_not_sync(context) {
        const ws = context.workspace();
        for (const bad of [
            'fn main() -> i32 { match intrinsic.fs.open_read("x") { Result.Ok(f) => { return 0; } Result.Err(_) => { return 0; } } }',
            'fn main() -> i32 { match intrinsic.fs.open_read("x") { Result.Ok(f) => { const g = f; intrinsic.fs.close(move g); return 0; } Result.Err(_) => { return 0; } } }',
            "fn check_sync(f: &File) -> void { intrinsic.thread.require_sync(f); } fn main() -> i32 { return 0; }",
        ]) {
            const out = ws.programCommand(bad, false);
            reject(out);
        }
        const send_ok = `
        fn check_send(f: File) -> void {
            intrinsic.thread.require_send(&f);
            intrinsic.fs.close(move f);
        }
        fn main() -> i32 { return 0; }
    `;
        const out = ws.programCommand(send_ok, false);
        succeed(out);
    },
    time_monotonic_ns_and_sleep_ms(context) {
        const ws = context.workspace();
        const source = `
        fn main() -> i32 {
            const t0 = intrinsic.time.monotonic_ns();
            intrinsic.time.sleep_ms(15);
            const t1 = intrinsic.time.monotonic_ns();
            if t1 <= t0 {
                return 1;
            }
            if t1 - t0 < 5000000 {
                return 2;
            }
            return 42;
        }
    `;
        ws.runProgram(source);
    },
};

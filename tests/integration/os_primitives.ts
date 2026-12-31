import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { write, succeed, reject, root, suffix } from "./support.ts";
import { runListener } from "./listeners.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    fs_dir_stat_random_bytes_and_udp_work_end_to_end(context) {
        const tmp = context.workspace().directory;
        const data_dir = join(tmp, "beam_dir");
        mkdirSync(data_dir, { recursive: true });
        writeFileSync(
            join(data_dir, "alpha.beam"),
            Buffer.from("FOR1\u0000\u0000\u0000\u0004BEAM", "latin1"),
        );
        writeFileSync(join(data_dir, "beta.txt"), Buffer.from("hello", "latin1"));
        const src = join(tmp, "main.zeo");
        const exe = join(tmp, process.platform === "win32" ? "app.exe" : "app");
        const dir_str = data_dir.replaceAll("\\", "/");
        const file_str = join(data_dir, "alpha.beam").replaceAll("\\", "/");
        const code = `use intrinsic;

fn main() -> i32 {
    if !intrinsic.fs.is_dir("${dir_str}") { return 1; }
    if intrinsic.fs.is_file("${dir_str}") { return 2; }
    if !intrinsic.fs.is_file("${file_str}") { return 3; }
    if intrinsic.fs.is_dir("${file_str}") { return 4; }

    match intrinsic.fs.stat_size("${file_str}") {
        Result.Ok(sz) => {
            if sz != 12 { return 5; }
        }
        Result.Err(_) => return 6,
    }

    var storage: [u8; 512] = [0; 512];
    var alloc = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move alloc);

    {
        var listing_buf = intrinsic.mem.allocate_or_panic(&mut alloc, 256, 0);
        defer intrinsic.mem.release(move listing_buf);
        const listing_len: usize = match intrinsic.fs.read_dir("${dir_str}", intrinsic.mem.slice_mut(&mut listing_buf)) {
            Result.Ok(n) => n,
            Result.Err(_) => return 7,
        };
        if listing_len < 19 { return 8; }
        const listing = intrinsic.mem.slice(&listing_buf);
        var found_alpha: bool = false;
        var i: usize = 0;
        while i + 10 <= listing_len {
            if listing[i] == 97 && listing[i + 1] == 108 && listing[i + 2] == 112 && listing[i + 3] == 104 && listing[i + 4] == 97 && listing[i + 5] == 46 && listing[i + 6] == 98 && listing[i + 7] == 101 && listing[i + 8] == 97 && listing[i + 9] == 109 {
                found_alpha = true;
            }
            i += 1;
        }
        if !found_alpha { return 9; }
    }

    {
        var r = intrinsic.mem.allocate_or_panic(&mut alloc, 64, 0);
        defer intrinsic.mem.release(move r);
        match intrinsic.os.random_bytes(intrinsic.mem.slice_mut(&mut r)) {
            Result.Ok => {}
            Result.Err(_) => return 10,
        }
        const s = intrinsic.mem.slice(&r);
        var same: bool = true;
        for j in 0..32 {
            if s[j] != s[j + 32] {
                same = false;
            }
        }
        if same { return 12; }
    }

    var srv = match intrinsic.net.udp_bind("127.0.0.1", 0) {
        Result.Ok(s) => move s,
        Result.Err(_) => return 13,
    };
    const port: u16 = intrinsic.net.udp_port(&srv);
    if port == 0 || intrinsic.net.udp_fd(&srv) == 0 {
        intrinsic.net.close_udp(move srv);
        return 14;
    }
    match intrinsic.net.set_nonblocking(&srv, false) {
        Result.Ok => {}
        Result.Err(_) => {
            intrinsic.net.close_udp(move srv);
            return 15;
        }
    }

    var cli = match intrinsic.net.udp_bind("127.0.0.1", 0) {
        Result.Ok(s) => move s,
        Result.Err(_) => {
            intrinsic.net.close_udp(move srv);
            return 16;
        }
    };
    {
        var msg_buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4, 0);
        defer intrinsic.mem.release(move msg_buf);
        {
            const m = intrinsic.mem.slice_mut(&mut msg_buf);
            m[0] = 112;
            m[1] = 105;
            m[2] = 110;
            m[3] = 103;
        }
        match intrinsic.net.udp_send_to(&mut cli, "127.0.0.1", port, intrinsic.mem.slice(&msg_buf)) {
            Result.Ok(sent) => {
                if sent != 4 {
                    intrinsic.net.close_udp(move cli);
                    intrinsic.net.close_udp(move srv);
                    return 17;
                }
            }
            Result.Err(_) => {
                intrinsic.net.close_udp(move cli);
                intrinsic.net.close_udp(move srv);
                return 18;
            }
        }
    }

    var recv_buf = intrinsic.mem.allocate_or_panic(&mut alloc, 16, 0);
    defer intrinsic.mem.release(move recv_buf);
    match intrinsic.net.udp_recv(&mut srv, intrinsic.mem.slice_mut(&mut recv_buf)) {
        Result.Ok(got) => {
            const rb = intrinsic.mem.slice(&recv_buf);
            if got != 4 || rb[0] != 112 || rb[1] != 105 || rb[2] != 110 || rb[3] != 103 {
                intrinsic.net.close_udp(move cli);
                intrinsic.net.close_udp(move srv);
                return 19;
            }
        }
        Result.Err(_) => {
            intrinsic.net.close_udp(move cli);
            intrinsic.net.close_udp(move srv);
            return 20;
        }
    }

    intrinsic.net.close_udp(move cli);
    intrinsic.net.close_udp(move srv);
    return 0;
}
`;
        write(src, code);
        const built = context.zeo(["build", src, "-o", exe]);
        succeed(built);
        const run = runListener(context, exe, "udp");
        succeed(run);
    },
    cpu_count_current_exe_and_mmap_read_work_end_to_end(context) {
        const tmp = context.workspace().directory;
        const data_path = join(tmp, "payload.bin");
        const empty_path = join(tmp, "empty.bin");
        writeFileSync(data_path, Buffer.from("BEAM-MMAP", "latin1"));
        writeFileSync(empty_path, Buffer.from("", "latin1"));
        const src = join(tmp, "main.zeo");
        const exe = join(tmp, process.platform === "win32" ? "app.exe" : "app");
        const data_str = data_path.replaceAll("\\", "/");
        const empty_str = empty_path.replaceAll("\\", "/");
        const missing_str = join(tmp, "missing.bin").replaceAll("\\", "/");
        const code = `use intrinsic;

fn main() -> i32 {
    const cpus: usize = intrinsic.os.cpu_count();
    if cpus < 1 { return 1; }

    var exe_buf_storage: [u8; 4096] = [0; 4096];
    var alloc = intrinsic.mem.fixed(&mut exe_buf_storage);
    defer intrinsic.mem.end(move alloc);

    {
        var small_buf = intrinsic.mem.allocate_or_panic(&mut alloc, 1, 0);
        defer intrinsic.mem.release(move small_buf);
        match intrinsic.os.current_exe(intrinsic.mem.slice_mut(&mut small_buf)) {
            Result.Ok(_) => return 2,
            Result.Err(err) => match err {
                IoError.InvalidInput => {}
                _ => return 3,
            },
        }
    }

    {
        var exe_buf = intrinsic.mem.allocate_or_panic(&mut alloc, 4000, 0);
        defer intrinsic.mem.release(move exe_buf);
        const exe_len: usize = match intrinsic.os.current_exe(intrinsic.mem.slice_mut(&mut exe_buf)) {
            Result.Ok(n) => n,
            Result.Err(_) => return 4,
        };
        if exe_len == 0 { return 5; }
    }

    match intrinsic.fs.mmap_read("${missing_str}") {
        Result.Ok(m) => {
            intrinsic.fs.unmap(move m);
            return 6;
        }
        Result.Err(err) => match err {
            IoError.NotFound => {}
            _ => return 7,
        },
    }

    match intrinsic.fs.mmap_read("${data_str}") {
        Result.Ok(mapped) => {
            defer intrinsic.fs.unmap(move mapped);
            intrinsic.thread.require_send(&mapped);
            intrinsic.thread.require_sync(&mapped);
            if intrinsic.fs.mapped_len(&mapped) != 9 { return 8; }
            const view = intrinsic.fs.mapped_slice(&mapped);
            if intrinsic.mem.len(view) != 9 { return 9; }
            if view[0] != 66 || view[4] != 45 || view[8] != 80 { return 10; }
        }
        Result.Err(_) => return 11,
    }

    match intrinsic.fs.mmap_read("${empty_str}") {
        Result.Ok(empty_map) => {
            defer intrinsic.fs.unmap(move empty_map);
            if intrinsic.fs.mapped_len(&empty_map) != 0 { return 12; }
            const empty_view = intrinsic.fs.mapped_slice(&empty_map);
            if intrinsic.mem.len(empty_view) != 0 { return 13; }
            unsafe {
                if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(empty_view)) { return 15; }
            }
        }
        Result.Err(_) => return 14,
    }

    return 42;
}
`;
        write(src, code);
        const built = context.zeo(["build", src, "-o", exe]);
        succeed(built);
        const run = context.run(exe);
        assert.equal(
            run.status,
            42,
            `app exited with ${JSON.stringify(run.status)}
stdout: ${run.stdout}
stderr: ${run.stderr}`,
        );
    },
    dlopen_dlsym_dlclose_and_raw_to_callback_work_end_to_end(context) {
        const tmp = context.workspace().directory;
        const lib_src = join(tmp, "plugin.zeo");
        const lib_ext = process.platform === "win32" ? "dll" : process.platform === "darwin" ? "dylib" : "so";
        const lib_out = join(tmp, `plugin.${lib_ext}`);
        write(
            lib_src,
            `export C fn add_one(x: i32) -> i32 { return x + 1; }
`,
        );
        const lib_build = context.zeo(["build", lib_src, "-o", lib_out, "--kind", "shared-library"]);
        succeed(lib_build);
        const lib_str = lib_out.replaceAll("\\", "/");
        const missing_str = join(tmp, `missing.${lib_ext}`).replaceAll("\\", "/");
        const app_src = join(tmp, "app.zeo");
        const app_exe = join(tmp, `app${suffix}`);
        const app_code = `use intrinsic;

fn close_lib(lib: DynLib) -> void {
    intrinsic.os.dlclose(move lib);
}

fn main() -> i32 {
    unsafe {
        match intrinsic.os.dlopen("${missing_str}") {
            Result.Ok(missing) => {
                close_lib(move missing);
                return 1;
            }
            Result.Err(_) => {}
        }
        match intrinsic.os.dlopen("${lib_str}") {
            Result.Ok(lib) => {
                defer close_lib(move lib);
                intrinsic.thread.require_send(&lib);
                intrinsic.thread.require_sync(&lib);
                match intrinsic.os.dlsym(&lib, "no_such_symbol_xyz") {
                    Option.Some(_) => return 3,
                    Option.None => {}
                }
                match intrinsic.os.dlsym(&lib, "add_one") {
                    Option.Some(sym) => {
                        const cb = intrinsic.mem.raw_to_callback(Callback<i32, i32>, sym);
                        return cb(41);
                    }
                    Option.None => return 4,
                }
            }
            Result.Err(_) => return 2,
        }
    }
}
`;
        write(app_src, app_code);
        const app_build = context.zeo(["build", app_src, "-o", app_exe]);
        succeed(app_build);
        const run = context.run(app_exe);
        assert.equal(
            run.status,
            42,
            `app exited with ${JSON.stringify(run.status)}
stdout: ${run.stdout}
stderr: ${run.stderr}`,
        );
    },
    mapped_file_and_dynlib_enforce_ownership_borrows_unsafe_and_wasm(context) {
        for (const [bad_source, expected_err] of [
            [
                `fn main() -> i32 {
            match intrinsic.fs.mmap_read("x") {
                Result.Ok(m) => { return 0; }
                Result.Err(_) => { return 1; }
            }
        }`,
                "unreleased resource owner",
            ],
            [
                `fn main() -> i32 {
            match intrinsic.fs.mmap_read("x") {
                Result.Ok(m) => {
                    const s = intrinsic.fs.mapped_slice(&m);
                    intrinsic.fs.unmap(move m);
                    if intrinsic.mem.len(s) > 0 { return 1; }
                    return 0;
                }
                Result.Err(_) => { return 1; }
            }
        }`,
                "borrow",
            ],
            [
                `fn main() -> i32 {
            unsafe {
                match intrinsic.os.dlopen("plugin.so") {
                    Result.Ok(lib) => { return 0; }
                    Result.Err(_) => { return 1; }
                }
            }
        }`,
                "unreleased resource owner",
            ],
            [
                `fn main() -> i32 {
            match intrinsic.os.dlopen("plugin.so") {
                Result.Ok(lib) => { intrinsic.os.dlclose(move lib); return 0; }
                Result.Err(_) => { return 1; }
            }
        }`,
                "intrinsic.os.dlopen requires an unsafe block",
            ],
            [
                `fn look(lib: &DynLib) -> usize {
            match intrinsic.os.dlsym(lib, "sym") {
                Option.Some(_) => return 1,
                Option.None => return 0,
            }
        }
        fn main() -> i32 { return 0; }`,
                "intrinsic.os.dlsym requires an unsafe block",
            ],
        ]) {
            const work = context.workspace();
            const output = work.programCommand(bad_source, false);
            reject(output);
            const stderr = output.stderr;
            assert.ok(
                stderr.includes(expected_err),
                `expected stderr containing '${expected_err}' for:
${bad_source}
actual stderr:
${stderr}`,
            );
        }
        const ws = context.workspace();
        write(
            ws.path("package.toml"),
            `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[targets.app]
kind = 'executable'
root-module = 'app'
platform = 'wasm32-freestanding'
`,
        );
        mkdirSync(ws.path("src/app"), { recursive: true });
        for (const [wasm_source, expected] of [
            [
                "use intrinsic; fn take(m: MappedFile) -> void { intrinsic.fs.unmap(move m); } fn main() -> i32 { return 0; }",
                "intrinsic.fs.MappedFile is not supported on WASM targets",
            ],
            [
                "use intrinsic; fn take(d: DynLib) -> void { intrinsic.os.dlclose(move d); } fn main() -> i32 { return 0; }",
                "intrinsic.os.DynLib is not supported on WASM targets",
            ],
            [
                "use intrinsic; fn main() -> i32 { const _ = intrinsic.os.cpu_count(); return 0; }",
                "intrinsic.os is not supported on WASM targets",
            ],
            [
                'use intrinsic; fn main() -> i32 { unsafe { match intrinsic.os.dlopen("a") { Result.Ok(d) => { intrinsic.os.dlclose(move d); return 0; } Result.Err(_) => return 1, } } }',
                "intrinsic.os is not supported on WASM targets",
            ],
        ]) {
            write(ws.path("src/app/main.zeo"), wasm_source);
            const output = ws.zeo(["check", "package.toml", "--target", "app"]);
            reject(output);
            const stderr = output.stderr;
            assert.ok(
                stderr.includes(expected),
                `wasm32-freestanding stderr did not contain '${expected}': ${stderr}`,
            );
        }
    },
};

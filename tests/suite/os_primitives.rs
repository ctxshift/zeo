use crate::common;

#[test]
fn fs_dir_stat_random_bytes_and_udp_work_end_to_end() {
    let tmp = common::next_temp_dir("zeo-os-primitives");
    let data_dir = tmp.join("beam_dir");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(data_dir.join("alpha.beam"), b"FOR1\x00\x00\x00\x04BEAM").unwrap();
    std::fs::write(data_dir.join("beta.txt"), b"hello").unwrap();

    let src = tmp.join("main.zeo");
    let exe = tmp.join(if cfg!(windows) { "app.exe" } else { "app" });

    let dir_str = data_dir.to_str().unwrap().replace('\\', "/");
    let file_str = data_dir
        .join("alpha.beam")
        .to_str()
        .unwrap()
        .replace('\\', "/");

    let code = format!(
        r#"use std;

fn main() -> i32 {{
    if !std.fs.is_dir("{dir_str}") {{ return 1; }}
    if std.fs.is_file("{dir_str}") {{ return 2; }}
    if !std.fs.is_file("{file_str}") {{ return 3; }}
    if std.fs.is_dir("{file_str}") {{ return 4; }}

    match std.fs.stat_size("{file_str}") {{
        Result.Ok(sz) => {{
            if sz != 12 {{ return 5; }}
        }}
        Result.Err(_) => return 6,
    }}

    var storage: [u8; 512] = [0; 512];
    var alloc = std.mem.fixed(&mut storage);
    defer std.mem.end(move alloc);

    {{
        var listing_buf = std.mem.allocate_or_panic(&mut alloc, 256, 0);
        defer std.mem.release(move listing_buf);
        const listing_len: usize = match std.fs.read_dir("{dir_str}", std.mem.slice_mut(&mut listing_buf)) {{
            Result.Ok(n) => n,
            Result.Err(_) => return 7,
        }};
        if listing_len < 19 {{ return 8; }}
        const listing = std.mem.slice(&listing_buf);
        var found_alpha: bool = false;
        var i: usize = 0;
        while i + 10 <= listing_len {{
            if listing[i] == 97 && listing[i + 1] == 108 && listing[i + 2] == 112 && listing[i + 3] == 104 && listing[i + 4] == 97 && listing[i + 5] == 46 && listing[i + 6] == 98 && listing[i + 7] == 101 && listing[i + 8] == 97 && listing[i + 9] == 109 {{
                found_alpha = true;
            }}
            i += 1;
        }}
        if !found_alpha {{ return 9; }}
    }}

    {{
        var r = std.mem.allocate_or_panic(&mut alloc, 64, 0);
        defer std.mem.release(move r);
        match std.os.random_bytes(std.mem.slice_mut(&mut r)) {{
            Result.Ok => {{}}
            Result.Err(_) => return 10,
        }}
        const s = std.mem.slice(&r);
        var same: bool = true;
        for j in 0..32 {{
            if s[j] != s[j + 32] {{
                same = false;
            }}
        }}
        if same {{ return 12; }}
    }}

    var srv = match std.net.udp_bind("127.0.0.1", 0) {{
        Result.Ok(s) => move s,
        Result.Err(_) => return 13,
    }};
    const port: u16 = std.net.udp_port(&srv);
    if port == 0 || std.net.udp_fd(&srv) == 0 {{
        std.net.close_udp(move srv);
        return 14;
    }}
    match std.net.set_nonblocking(&srv, false) {{
        Result.Ok => {{}}
        Result.Err(_) => {{
            std.net.close_udp(move srv);
            return 15;
        }}
    }}

    var cli = match std.net.udp_bind("127.0.0.1", 0) {{
        Result.Ok(s) => move s,
        Result.Err(_) => {{
            std.net.close_udp(move srv);
            return 16;
        }}
    }};
    {{
        var msg_buf = std.mem.allocate_or_panic(&mut alloc, 4, 0);
        defer std.mem.release(move msg_buf);
        {{
            const m = std.mem.slice_mut(&mut msg_buf);
            m[0] = 112;
            m[1] = 105;
            m[2] = 110;
            m[3] = 103;
        }}
        match std.net.udp_send_to(&mut cli, "127.0.0.1", port, std.mem.slice(&msg_buf)) {{
            Result.Ok(sent) => {{
                if sent != 4 {{
                    std.net.close_udp(move cli);
                    std.net.close_udp(move srv);
                    return 17;
                }}
            }}
            Result.Err(_) => {{
                std.net.close_udp(move cli);
                std.net.close_udp(move srv);
                return 18;
            }}
        }}
    }}

    var recv_buf = std.mem.allocate_or_panic(&mut alloc, 16, 0);
    defer std.mem.release(move recv_buf);
    match std.net.udp_recv(&mut srv, std.mem.slice_mut(&mut recv_buf)) {{
        Result.Ok(got) => {{
            const rb = std.mem.slice(&recv_buf);
            if got != 4 || rb[0] != 112 || rb[1] != 105 || rb[2] != 110 || rb[3] != 103 {{
                std.net.close_udp(move cli);
                std.net.close_udp(move srv);
                return 19;
            }}
        }}
        Result.Err(_) => {{
            std.net.close_udp(move cli);
            std.net.close_udp(move srv);
            return 20;
        }}
    }}

    std.net.close_udp(move cli);
    std.net.close_udp(move srv);
    return 0;
}}
"#
    );
    std::fs::write(&src, code).unwrap();

    let built = common::zeo_bin()
        .args(["build", src.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "zeo build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let run = std::process::Command::new(&exe).output().unwrap();
    assert!(
        run.status.success(),
        "app exited with {:?}\nstdout: {}\nstderr: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn cpu_count_current_exe_and_mmap_read_work_end_to_end() {
    let tmp = common::next_temp_dir("zeo-os-mmap");
    let data_path = tmp.join("payload.bin");
    let empty_path = tmp.join("empty.bin");
    std::fs::write(&data_path, b"BEAM-MMAP").unwrap();
    std::fs::write(&empty_path, b"").unwrap();

    let src = tmp.join("main.zeo");
    let exe = tmp.join(if cfg!(windows) { "app.exe" } else { "app" });

    let data_str = data_path.to_str().unwrap().replace('\\', "/");
    let empty_str = empty_path.to_str().unwrap().replace('\\', "/");
    let missing_str = tmp.join("missing.bin").to_str().unwrap().replace('\\', "/");

    let code = format!(
        r#"use std;

fn main() -> i32 {{
    const cpus: usize = std.os.cpu_count();
    if cpus < 1 {{ return 1; }}

    var exe_buf_storage: [u8; 4096] = [0; 4096];
    var alloc = std.mem.fixed(&mut exe_buf_storage);
    defer std.mem.end(move alloc);

    {{
        var small_buf = std.mem.allocate_or_panic(&mut alloc, 1, 0);
        defer std.mem.release(move small_buf);
        match std.os.current_exe(std.mem.slice_mut(&mut small_buf)) {{
            Result.Ok(_) => return 2,
            Result.Err(err) => match err {{
                IoError.InvalidInput => {{}}
                _ => return 3,
            }},
        }}
    }}

    {{
        var exe_buf = std.mem.allocate_or_panic(&mut alloc, 4000, 0);
        defer std.mem.release(move exe_buf);
        const exe_len: usize = match std.os.current_exe(std.mem.slice_mut(&mut exe_buf)) {{
            Result.Ok(n) => n,
            Result.Err(_) => return 4,
        }};
        if exe_len == 0 {{ return 5; }}
    }}

    match std.fs.mmap_read("{missing_str}") {{
        Result.Ok(m) => {{
            std.fs.unmap(move m);
            return 6;
        }}
        Result.Err(err) => match err {{
            IoError.NotFound => {{}}
            _ => return 7,
        }},
    }}

    match std.fs.mmap_read("{data_str}") {{
        Result.Ok(mapped) => {{
            defer std.fs.unmap(move mapped);
            std.thread.require_send(&mapped);
            std.thread.require_sync(&mapped);
            if std.fs.mapped_len(&mapped) != 9 {{ return 8; }}
            const view = std.fs.mapped_slice(&mapped);
            if std.mem.len(view) != 9 {{ return 9; }}
            if view[0] != 66 || view[4] != 45 || view[8] != 80 {{ return 10; }}
        }}
        Result.Err(_) => return 11,
    }}

    match std.fs.mmap_read("{empty_str}") {{
        Result.Ok(empty_map) => {{
            defer std.fs.unmap(move empty_map);
            if std.fs.mapped_len(&empty_map) != 0 {{ return 12; }}
            const empty_view = std.fs.mapped_slice(&empty_map);
            if std.mem.len(empty_view) != 0 {{ return 13; }}
        }}
        Result.Err(_) => return 14,
    }}

    return 42;
}}
"#
    );
    std::fs::write(&src, code).unwrap();

    let built = common::zeo_bin()
        .args(["build", src.to_str().unwrap(), "-o", exe.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "zeo build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );

    let run = std::process::Command::new(&exe).output().unwrap();
    assert_eq!(
        run.status.code(),
        Some(42),
        "app exited with {:?}\nstdout: {}\nstderr: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn dlopen_dlsym_dlclose_and_raw_to_callback_work_end_to_end() {
    let tmp = common::next_temp_dir("zeo-os-dlopen");
    let lib_src = tmp.join("plugin.zeo");
    let lib_ext = if cfg!(windows) {
        "dll"
    } else if cfg!(target_os = "macos") {
        "dylib"
    } else {
        "so"
    };
    let lib_out = tmp.join(format!("plugin.{lib_ext}"));
    std::fs::write(
        &lib_src,
        "export C fn add_one(x: i32) -> i32 { return x + 1; }\n",
    )
    .unwrap();

    let lib_build = common::zeo_bin()
        .args([
            "build",
            lib_src.to_str().unwrap(),
            "-o",
            lib_out.to_str().unwrap(),
            "--kind",
            "shared-library",
        ])
        .output()
        .unwrap();
    assert!(
        lib_build.status.success(),
        "shared-library build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&lib_build.stdout),
        String::from_utf8_lossy(&lib_build.stderr)
    );

    let lib_str = lib_out.to_str().unwrap().replace('\\', "/");
    let missing_str = tmp
        .join(format!("missing.{lib_ext}"))
        .to_str()
        .unwrap()
        .replace('\\', "/");

    let app_src = tmp.join("app.zeo");
    let app_exe = tmp.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let app_code = format!(
        r#"use std;

fn close_lib(lib: DynLib) -> void {{
    std.os.dlclose(move lib);
}}

fn main() -> i32 {{
    unsafe {{
        match std.os.dlopen("{missing_str}") {{
            Result.Ok(missing) => {{
                close_lib(move missing);
                return 1;
            }}
            Result.Err(_) => {{}}
        }}
        match std.os.dlopen("{lib_str}") {{
            Result.Ok(lib) => {{
                defer close_lib(move lib);
                std.thread.require_send(&lib);
                std.thread.require_sync(&lib);
                match std.os.dlsym(&lib, "no_such_symbol_xyz") {{
                    Option.Some(_) => return 3,
                    Option.None => {{}}
                }}
                match std.os.dlsym(&lib, "add_one") {{
                    Option.Some(sym) => {{
                        const cb = std.mem.raw_to_callback(Callback<i32, i32>, sym);
                        return cb(41);
                    }}
                    Option.None => return 4,
                }}
            }}
            Result.Err(_) => return 2,
        }}
    }}
}}
"#
    );
    std::fs::write(&app_src, app_code).unwrap();

    let app_build = common::zeo_bin()
        .args([
            "build",
            app_src.to_str().unwrap(),
            "-o",
            app_exe.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        app_build.status.success(),
        "app build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&app_build.stdout),
        String::from_utf8_lossy(&app_build.stderr)
    );

    let run = std::process::Command::new(&app_exe).output().unwrap();
    assert_eq!(
        run.status.code(),
        Some(42),
        "app exited with {:?}\nstdout: {}\nstderr: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mapped_file_and_dynlib_enforce_ownership_borrows_unsafe_and_wasm() {
    for (bad_source, expected_err) in [
        // Unclosed MappedFile
        (
            r#"fn main() -> i32 {
            match std.fs.mmap_read("x") {
                Result.Ok(m) => { return 0; }
                Result.Err(_) => { return 1; }
            }
        }"#,
            "unreleased resource owner",
        ),
        // Unmapping while mapped_slice borrow is still live
        (
            r#"fn main() -> i32 {
            match std.fs.mmap_read("x") {
                Result.Ok(m) => {
                    const s = std.fs.mapped_slice(&m);
                    std.fs.unmap(move m);
                    if std.mem.len(s) > 0 { return 1; }
                    return 0;
                }
                Result.Err(_) => { return 1; }
            }
        }"#,
            "borrow",
        ),
        // Unclosed DynLib
        (
            r#"fn main() -> i32 {
            unsafe {
                match std.os.dlopen("plugin.so") {
                    Result.Ok(lib) => { return 0; }
                    Result.Err(_) => { return 1; }
                }
            }
        }"#,
            "unreleased resource owner",
        ),
        // dlopen outside unsafe
        (
            r#"fn main() -> i32 {
            match std.os.dlopen("plugin.so") {
                Result.Ok(lib) => { std.os.dlclose(move lib); return 0; }
                Result.Err(_) => { return 1; }
            }
        }"#,
            "std.os.dlopen requires an unsafe block",
        ),
        // dlsym outside unsafe
        (
            r#"fn look(lib: &DynLib) -> usize {
            match std.os.dlsym(lib, "sym") {
                Option.Some(_) => return 1,
                Option.None => return 0,
            }
        }
        fn main() -> i32 { return 0; }"#,
            "std.os.dlsym requires an unsafe block",
        ),
    ] {
        let work = common::Workspace::new("zeo-os-reject");
        let output = work.program_command(bad_source, false);
        assert!(
            !output.status.success(),
            "unexpectedly accepted invalid os primitive program: {bad_source}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(expected_err),
            "expected stderr containing '{expected_err}' for:\n{bad_source}\nactual stderr:\n{stderr}"
        );
    }

    let ws = common::Workspace::new("zeo-os-wasm-reject");
    std::fs::write(
        ws.0.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\nplatform = 'wasm32-freestanding'\n",
    )
    .unwrap();
    std::fs::create_dir_all(ws.0.join("src/app")).unwrap();
    for (wasm_source, expected) in [
        (
            "use std; fn take(m: MappedFile) -> void { std.fs.unmap(move m); } fn main() -> i32 { return 0; }",
            "std.fs.MappedFile is not supported on WASM targets",
        ),
        (
            "use std; fn take(d: DynLib) -> void { std.os.dlclose(move d); } fn main() -> i32 { return 0; }",
            "std.os.DynLib is not supported on WASM targets",
        ),
        (
            "use std; fn main() -> i32 { const _ = std.os.cpu_count(); return 0; }",
            "std.os is not supported on WASM targets",
        ),
        (
            "use std; fn main() -> i32 { unsafe { match std.os.dlopen(\"a\") { Result.Ok(d) => { std.os.dlclose(move d); return 0; } Result.Err(_) => return 1, } } }",
            "std.os is not supported on WASM targets",
        ),
    ] {
        std::fs::write(ws.0.join("src/app/main.zeo"), wasm_source).unwrap();
        let output = ws.zeo(&["check", "package.toml", "--target", "app"]);
        assert!(
            !output.status.success(),
            "wasm32-freestanding unexpectedly accepted: {wasm_source}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(expected),
            "wasm32-freestanding stderr did not contain '{expected}': {stderr}"
        );
    }
}

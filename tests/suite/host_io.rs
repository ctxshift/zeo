use crate::common;
use common::{Workspace, zeo_bin};
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn env_args_and_var_capture() {
    let ws = Workspace::new("zeo-host-env");
    let source = r#"
        fn main() -> i32 {
            if std.env.arg_count() != 3 {
                return 1;
            }
            var storage: [u8; 64] = [0; 64];
            var alloc = std.mem.fixed(&mut storage);
            defer std.mem.end(move alloc);
            var buf = std.mem.allocate_or_panic(&mut alloc, 64, 0);
            defer std.mem.release(move buf);

            match std.env.arg_at(1, std.mem.slice_mut(&mut buf)) {
                Option.Some(len) => {
                    if len != 5 { return 2; }
                    const view = std.mem.slice(&buf);
                    if view[0] != 104 || view[4] != 111 { return 3; }
                }
                Option.None => { return 4; }
            }

            match std.env.arg_at(99, std.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 5; }
                Option.None => {}
            }

            var small_storage: [u8; 2] = [0; 2];
            var small_alloc = std.mem.fixed(&mut small_storage);
            defer std.mem.end(move small_alloc);
            var small_buf = std.mem.allocate_or_panic(&mut small_alloc, 2, 0);
            defer std.mem.release(move small_buf);
            match std.env.arg_at(1, std.mem.slice_mut(&mut small_buf)) {
                Option.Some(_) => { return 6; }
                Option.None => {}
            }

            match std.env.var("ZEO_TEST_ENV_VAR", std.mem.slice_mut(&mut buf)) {
                Option.Some(len) => {
                    if len != 4 { return 7; }
                    const view = std.mem.slice(&buf);
                    if view[0] != 122 || view[1] != 101 || view[2] != 111 || view[3] != 49 {
                        return 8;
                    }
                }
                Option.None => { return 9; }
            }

            match std.env.var("ZEO_TEST_ENV_MISSING_12345", std.mem.slice_mut(&mut buf)) {
                Option.Some(_) => { return 10; }
                Option.None => {}
            }

            match std.env.var("ZEO_TEST_ENV_VAR", std.mem.slice_mut(&mut small_buf)) {
                Option.Some(_) => { return 11; }
                Option.None => {}
            }

            return 42;
        }
    "#;
    let build = ws.program_command(source, true);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(ws.executable())
        .args(["hello", "world"])
        .env("ZEO_TEST_ENV_VAR", "zeo1")
        .env_remove("ZEO_TEST_ENV_MISSING_12345")
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(42));
}

#[test]
fn io_stdout_stderr_and_stdin() {
    let ws = Workspace::new("zeo-host-io");
    let source = r#"
        fn main() -> i32 {
            var storage: [u8; 64] = [0; 64];
            var alloc = std.mem.fixed(&mut storage);
            defer std.mem.end(move alloc);
            var buf = std.mem.allocate_or_panic(&mut alloc, 64, 0);
            defer std.mem.release(move buf);

            var n: usize = 0;
            match std.io.stdin_read(std.mem.slice_mut(&mut buf)) {
                Result.Ok(count) => { n = count; }
                Result.Err(_) => { return 1; }
            }
            if n != 5 { return 2; }
            const sub = std.mem.subslice(std.mem.slice(&buf), 0, n);
            match std.io.stdout_write(sub) {
                Result.Ok(w) => { if w != 5 { return 3; } }
                Result.Err(_) => { return 4; }
            }
            const err_bytes = std.text.bytes("err!");
            match std.io.stderr_write(err_bytes) {
                Result.Ok(w) => { if w != 4 { return 5; } }
                Result.Err(_) => { return 6; }
            }
            return 42;
        }
    "#;
    let build = ws.program_command(source, true);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let mut child = Command::new(ws.executable())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"ping!").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(42));
    assert_eq!(out.stdout, b"ping!");
    assert_eq!(out.stderr, b"err!");
}

#[test]
fn fs_open_read_write_size_exists_close() {
    let ws = Workspace::new("zeo-host-fs");
    let file_path = ws.0.join("sample.txt");
    let missing_path = ws.0.join("missing.txt");
    let file_path_lit = file_path.to_string_lossy().replace('\\', "\\\\");
    let missing_path_lit = missing_path.to_string_lossy().replace('\\', "\\\\");

    let source = format!(
        r#"
        fn main() -> i32 {{
            if std.fs.exists("{missing_path_lit}") {{
                return 1;
            }}
            match std.fs.open_read("{missing_path_lit}") {{
                Result.Ok(f) => {{ std.fs.close(move f); return 2; }}
                Result.Err(err) => {{
                    match err {{
                        IoError.NotFound => {{}}
                        _ => {{ return 3; }}
                    }}
                }}
            }}

            match std.fs.open_write("{file_path_lit}") {{
                Result.Ok(f) => {{
                    var file = move f;
                    defer std.fs.close(move file);
                    const payload = std.text.bytes("hello zeo fs");
                    match std.fs.write(&mut file, payload) {{
                        Result.Ok(w) => {{ if w != 12 {{ return 4; }} }}
                        Result.Err(_) => {{ return 5; }}
                    }}
                }}
                Result.Err(_) => {{ return 6; }}
            }}

            if !std.fs.exists("{file_path_lit}") {{
                return 7;
            }}

            match std.fs.open_read("{file_path_lit}") {{
                Result.Ok(f) => {{
                    var file = move f;
                    defer std.fs.close(move file);
                    match std.fs.size(&file) {{
                        Result.Ok(sz) => {{ if sz != 12 {{ return 8; }} }}
                        Result.Err(_) => {{ return 9; }}
                    }}
                    var storage: [u8; 32] = [0; 32];
                    var alloc = std.mem.fixed(&mut storage);
                    defer std.mem.end(move alloc);
                    var buf = std.mem.allocate_or_panic(&mut alloc, 32, 0);
                    defer std.mem.release(move buf);
                    match std.fs.read(&mut file, std.mem.slice_mut(&mut buf)) {{
                        Result.Ok(n) => {{
                            if n != 12 {{ return 10; }}
                            const view = std.mem.slice(&buf);
                            if view[0] != 104 || view[11] != 115 {{ return 11; }}
                        }}
                        Result.Err(_) => {{ return 12; }}
                    }}
                }}
                Result.Err(_) => {{ return 13; }}
            }}

            return 42;
        }}
    "#
    );
    ws.run_program(&source);
}

#[test]
fn fs_file_enforces_close_noncopy_send_and_not_sync() {
    let ws = Workspace::new("zeo-host-fs-rules");
    for bad in [
        "fn main() -> i32 { match std.fs.open_read(\"x\") { Result.Ok(f) => { return 0; } Result.Err(_) => { return 0; } } }",
        "fn main() -> i32 { match std.fs.open_read(\"x\") { Result.Ok(f) => { const g = f; std.fs.close(move g); return 0; } Result.Err(_) => { return 0; } } }",
        "fn check_sync(f: &File) -> void { std.thread.require_sync(f); } fn main() -> i32 { return 0; }",
    ] {
        let out = ws.program_command(bad, false);
        assert!(!out.status.success(), "unexpectedly accepted: {bad}");
    }

    let send_ok = r"
        fn check_send(f: File) -> void {
            std.thread.require_send(&f);
            std.fs.close(move f);
        }
        fn main() -> i32 { return 0; }
    ";
    let out = ws.program_command(send_ok, false);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn time_monotonic_ns_and_sleep_ms() {
    let ws = Workspace::new("zeo-host-time");
    let source = r"
        fn main() -> i32 {
            const t0 = std.time.monotonic_ns();
            std.time.sleep_ms(15);
            const t1 = std.time.monotonic_ns();
            if t1 <= t0 {
                return 1;
            }
            if t1 - t0 < 5000000 {
                return 2;
            }
            return 42;
        }
    ";
    ws.run_program(source);
}

#[test]
fn wasm_targets_reject_host_os_modules() {
    let cases = [
        (
            "use std; fn main() -> i32 { const _ = std.env.arg_count(); return 0; }",
            "std.env is not supported on WASM targets",
        ),
        (
            "use std; fn main() -> i32 { const _ = std.io.stdout_write(std.text.bytes(\"a\")); return 0; }",
            "std.io is not supported on WASM targets",
        ),
        (
            "use std; fn main() -> i32 { if std.fs.exists(\"a\") { return 1; } return 0; }",
            "std.fs is not supported on WASM targets",
        ),
        (
            "use std; fn main() -> i32 { const _ = std.time.monotonic_ns(); return 0; }",
            "std.time is not supported on WASM targets",
        ),
        (
            "use std; fn take(f: File) -> void { std.fs.close(move f); } fn main() -> i32 { return 0; }",
            "std.fs.File is not supported on WASM targets",
        ),
    ];

    let trial = common::wasi::Trial::new();
    for (source, expected) in cases {
        trial.source(source);
        let check = zeo_bin()
            .current_dir(&trial.0)
            .args(["check", "package.toml", "--target", "app"])
            .output()
            .unwrap();
        assert!(
            !check.status.success(),
            "wasm32-wasip3 unexpectedly accepted: {source}"
        );
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            stderr.contains(expected),
            "platform wasm32-wasip3 stderr did not contain '{expected}': {stderr}"
        );
    }

    let ws = Workspace::new("zeo-host-wasm-freestanding-reject");
    std::fs::write(
        ws.0.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\nplatform = 'wasm32-freestanding'\n",
    )
    .unwrap();
    std::fs::create_dir_all(ws.0.join("src/app")).unwrap();
    for (source, expected) in cases {
        std::fs::write(ws.0.join("src/app/main.zeo"), source).unwrap();
        let check = zeo_bin()
            .current_dir(&ws.0)
            .args(["check", "package.toml", "--target", "app"])
            .output()
            .unwrap();
        assert!(
            !check.status.success(),
            "wasm32-freestanding unexpectedly accepted: {source}"
        );
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            stderr.contains(expected),
            "platform wasm32-freestanding stderr did not contain '{expected}': {stderr}"
        );
    }
}

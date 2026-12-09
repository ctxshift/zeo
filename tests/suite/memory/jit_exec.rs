use super::{MemoryExt, Workspace, common};

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn jit_exec_alloc_write_protect_and_invoke_native_stub() {
    #[cfg(target_arch = "x86_64")]
    let stub = [0xb8, 0x2a, 0x00, 0x00, 0x00, 0xc3]; // mov eax, 42; ret
    #[cfg(target_arch = "aarch64")]
    let stub = [0x40, 0x05, 0x80, 0x52, 0xc0, 0x03, 0x5f, 0xd6]; // mov w0, #42; ret
    let writes: Vec<_> = stub
        .iter()
        .enumerate()
        .map(|(offset, byte)| format!("intrinsic.mem.raw_write(raw, {offset}, {byte});"))
        .collect();
    let source = r"
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                const slice = intrinsic.mem.exec_slice_mut(&mut buf);
                unsafe {
                    const empty = intrinsic.mem.subslice_mut(move slice, 4096, 0);
                    if intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice_mut(&empty)) {
                        intrinsic.mem.free_exec(move buf);
                        return 3;
                    }
                    const slice = intrinsic.mem.exec_slice_mut(&mut buf);
                    const raw = intrinsic.mem.raw_slice_mut(&slice);
                    STUB_WRITES
                }
                match intrinsic.mem.protect_exec(&mut buf) {
                    Result.Ok => {}
                    Result.Err(_) => {
                        intrinsic.mem.free_exec(move buf);
                        return 2;
                    }
                }
                const ptr = intrinsic.mem.exec_ptr(&buf);
                var result: i32 = 0;
                unsafe {
                    const cb = intrinsic.mem.raw_to_callback(Callback<i32>, ptr);
                    result = cb();
                }
                intrinsic.mem.free_exec(move buf);
                return result;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    "
    .replace("STUB_WRITES", &writes.join("\n"));

    let workspace = Workspace::new("zeo-jit-exec");
    let emitted = workspace.emit(&source);
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let c_output = std::fs::read_to_string(workspace.0.join("output.c")).unwrap();
    assert!(
        c_output.contains("(void *)"),
        "expected raw_to_callback to emit (cb_type)(void *)ptr cast:\n{c_output}"
    );
    workspace.run_program(&source);
}

#[test]
fn jit_exec_alloc_zero_returns_err() {
    let source = r"
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(0) {
            Result.Ok(b) => {
                intrinsic.mem.free_exec(move b);
                return 1;
            }
            Result.Err(_) => {
                return 42;
            }
        }
    }
    ";
    Workspace::new("zeo-jit-exec-zero").run_program(source);
}

#[test]
fn jit_exec_free_exec_cleanup_obligation_noncopy_and_local() {
    // Missing free_exec fails resource cleanup check
    let missing_free = r"
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    ";
    let output = Workspace::new("zeo-jit-exec-cleanup").program_command(missing_free, false);
    assert!(
        !output.status.success(),
        "expected cleanup obligation error"
    );

    // Calling free_exec without move fails
    let missing_move = r"
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                intrinsic.mem.free_exec(buf);
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    ";
    let output = Workspace::new("zeo-jit-exec-move").program_command(missing_move, false);
    assert!(!output.status.success(), "expected move error");

    // ExecBuffer is local (non-Send, non-Sync)
    for check in ["require_send", "require_sync"] {
        let local_src = format!(
            r"
            fn main() -> i32 {{
                match intrinsic.mem.alloc_exec(4096) {{
                    Result.Ok(b) => {{
                        var buf = move b;
                        intrinsic.thread.{check}(&buf);
                        intrinsic.mem.free_exec(move buf);
                        return 0;
                    }}
                    Result.Err(_) => {{
                        return 1;
                    }}
                }}
            }}
            "
        );
        let output = Workspace::new("zeo-jit-exec-local").program_command(&local_src, false);
        assert!(!output.status.success(), "expected {check} failure");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("thread-affine") || stderr.contains("concurrent shared access"),
            "{stderr}"
        );
    }
}

#[test]
fn jit_exec_raw_to_callback_requires_unsafe_and_callback_type() {
    // Requires unsafe
    let no_unsafe = r"
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                const ptr = intrinsic.mem.exec_ptr(&buf);
                const cb = intrinsic.mem.raw_to_callback(Callback<i32>, ptr);
                intrinsic.mem.free_exec(move buf);
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    ";
    let output = Workspace::new("zeo-jit-exec-unsafe").program_command(no_unsafe, false);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("unsafe"), "{stderr}");

    // Requires Callback<A..., R> type argument
    let bad_type = r"
    fn main() -> i32 {
        match intrinsic.mem.alloc_exec(4096) {
            Result.Ok(b) => {
                var buf = move b;
                const ptr = intrinsic.mem.exec_ptr(&buf);
                unsafe {
                    const cb = intrinsic.mem.raw_to_callback(i32, ptr);
                }
                intrinsic.mem.free_exec(move buf);
                return 0;
            }
            Result.Err(_) => {
                return 1;
            }
        }
    }
    ";
    let output = Workspace::new("zeo-jit-exec-bad-type").program_command(bad_type, false);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Callback"), "{stderr}");
}

#[test]
fn jit_exec_rejected_on_wasm_targets() {
    let cases = [
        (
            "exec_buffer_type",
            "fn f(b: ExecBuffer) -> i32 { intrinsic.mem.free_exec(move b); return 0; }\nexport C fn ping() -> i32 { return 0; }\n",
        ),
        (
            "alloc_exec",
            "export C fn ping() -> i32 { match intrinsic.mem.alloc_exec(4096) { Result.Ok(b) => { intrinsic.mem.free_exec(move b); return 0; } Result.Err(_) => { return 1; } } }\n",
        ),
        (
            "raw_to_callback",
            "export C fn ping() -> i32 { unsafe { const p = intrinsic.mem.raw_from_addr(0); const cb = intrinsic.mem.raw_to_callback(Callback<i32>, p); return cb(); } }\n",
        ),
    ];

    for (name, source) in cases {
        let workspace = Workspace::new(&format!("zeo-jit-wasm-{name}"));
        let src_path = workspace.source(source);
        for (platform, kind) in [
            ("wasm32-freestanding", "shared-library"),
            ("wasm64-freestanding", "shared-library"),
        ] {
            let output = common::zeo_bin()
                .args(["emit-c", src_path.to_str().unwrap(), "-o"])
                .arg(workspace.0.join("out.c"))
                .args(["--platform", platform, "--kind", kind])
                .output()
                .unwrap();
            assert!(
                !output.status.success(),
                "expected {name} to be rejected on {platform}"
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("WASM"),
                "expected WASM diagnostic for {name} on {platform}, got: {stderr}"
            );
        }
    }
}

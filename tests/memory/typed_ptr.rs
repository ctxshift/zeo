use super::{MemoryExt, Workspace};

#[test]
fn typed_ptr_repr_c_read_write_offset_cast_and_raw_roundtrip() {
    let source = r#"
    repr(C) struct Pair {
        pub first: u32,
        pub second: u32,
    }

    repr(C) struct Node {
        pub tag: u32,
        pub next: RawPtr<Pair>,
    }

    fn main() -> i32 {
        var storage: [u8; 64] = [0; 64];
        var allocator = std.mem.fixed(&mut storage);
        var buffer = std.mem.allocate_or_panic(&mut allocator, 64, 0);
        const base_raw = std.mem.raw(&mut buffer);
        unsafe {
            const null_p = std.mem.raw_ptr_null(Pair);
            if !std.mem.raw_ptr_is_null(null_p) {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 1;
            }

            const base_addr = std.mem.raw_addr(base_raw);
            const rem = base_addr % 8;
            var aligned_addr: usize = base_addr;
            if rem != 0 {
                aligned_addr = base_addr + (8 - rem);
            }

            const p0 = std.mem.raw_ptr_from_addr(Pair, aligned_addr);
            if std.mem.raw_ptr_is_null(p0) {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 2;
            }
            if std.mem.raw_ptr_addr(p0) != aligned_addr {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 3;
            }

            const p1 = std.mem.raw_ptr_offset(p0, 1);
            if std.mem.raw_ptr_addr(p1) != aligned_addr + 8 {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 4;
            }
            const back = std.mem.raw_ptr_offset(p1, -1);
            if std.mem.raw_ptr_addr(back) != aligned_addr {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 5;
            }

            std.mem.raw_ptr_write(p0, new Pair { first: 10, second: 20 });
            std.mem.raw_ptr_write(p1, new Pair { first: 30, second: 40 });

            const r0 = std.mem.raw_ptr_read(p0);
            const r1 = std.mem.raw_ptr_read(p1);
            if r0.first != 10 || r0.second != 20 || r1.first != 30 || r1.second != 40 {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 6;
            }

            const u32_ptr = std.mem.raw_ptr_cast(u32, p1);
            const second_u32_ptr = std.mem.raw_ptr_offset(u32_ptr, 1);
            if std.mem.raw_ptr_read(u32_ptr) != 30 || std.mem.raw_ptr_read(second_u32_ptr) != 40 {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 7;
            }

            const as_raw = std.mem.raw_ptr_to_raw(p1);
            const back_from_raw = std.mem.raw_ptr_from_raw(Pair, as_raw);
            if std.mem.raw_ptr_read(back_from_raw).second != 40 {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 8;
            }

            const node = new Node { tag: 7, next: p0 };
            if node.tag != 7 || std.mem.raw_ptr_read(node.next).first != 10 {
                std.mem.release(move buffer);
                std.mem.end(move allocator);
                return 9;
            }
        }
        std.mem.release(move buffer);
        std.mem.end(move allocator);
        return 42;
    }
    "#;

    let workspace = Workspace::new("zeo-typed-ptr");
    let emitted = workspace.emit(source);
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let c_output = std::fs::read_to_string(workspace.0.join("output.c")).unwrap();
    assert!(
        c_output.contains("*zeo_type_"),
        "expected RawPtr<T> to lower to T * typedef in C:\n{c_output}"
    );
    workspace.run_program(source);
}

#[test]
fn typed_ptr_ops_require_unsafe() {
    let prefix = "fn main() -> i32 { var storage: [u8; 32] = [0; 32]; var allocator = std.mem.fixed(&mut storage); var buffer = std.mem.allocate_or_panic(&mut allocator, 32, 0); const raw = std.mem.raw(&mut buffer); var ptr: RawPtr<u32> = unsafe { std.mem.raw_ptr_null(u32) }; ";
    let suffix = " std.mem.release(move buffer); std.mem.end(move allocator); return 0; }";
    for snippet in [
        "const p = std.mem.raw_ptr_from_addr(u32, 0);",
        "const a = std.mem.raw_ptr_addr(ptr);",
        "const p = std.mem.raw_ptr_null(u32);",
        "const b = std.mem.raw_ptr_is_null(ptr);",
        "const v = std.mem.raw_ptr_read(ptr);",
        "std.mem.raw_ptr_write(ptr, 1);",
        "const p = std.mem.raw_ptr_offset(ptr, 1);",
        "const p = std.mem.raw_ptr_cast(u8, ptr);",
        "const r = std.mem.raw_ptr_to_raw(ptr);",
        "const p = std.mem.raw_ptr_from_raw(u32, raw);",
    ] {
        let source = format!("{prefix}{snippet}{suffix}");
        let output = Workspace::new("zeo-typed-ptr").program_command(&source, false);
        assert!(
            !output.status.success(),
            "expected unsafe error for: {snippet}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("unsafe"), "{stderr}");
    }
}

#[test]
fn typed_ptr_is_local_non_send_and_non_sync() {
    for check in ["require_send", "require_sync"] {
        let source = format!(
            "fn main() -> i32 {{ unsafe {{ const p = std.mem.raw_ptr_null(u32); std.thread.{check}(&p); }} return 0; }}"
        );
        let output = Workspace::new("zeo-typed-ptr").program_command(&source, false);
        assert!(!output.status.success(), "expected {check} failure");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("thread-affine") || stderr.contains("concurrent shared access"),
            "{stderr}"
        );
    }
}

#[test]
fn typed_ptr_rejects_resource_read_write() {
    let source = r#"
    fn main() -> i32 {
        unsafe {
            const p = std.mem.raw_ptr_null(Buffer);
            const b = std.mem.raw_ptr_read(p);
            std.mem.release(move b);
        }
        return 0;
    }
    "#;
    let output = Workspace::new("zeo-typed-ptr").program_command(source, false);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("copyable value type"), "{stderr}");
}

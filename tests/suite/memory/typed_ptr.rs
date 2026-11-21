use super::{MemoryExt, Workspace};

#[test]
fn typed_ptr_repr_c_read_write_offset_cast_and_raw_roundtrip() {
    let source = r"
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
        var allocator = intrinsic.mem.fixed(&mut storage);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 64, 0);
        const base_raw = intrinsic.mem.raw(&mut buffer);
        unsafe {
            const null_p = intrinsic.mem.raw_ptr_null(Pair);
            if !intrinsic.mem.raw_ptr_is_null(null_p) {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 1;
            }

            const base_addr = intrinsic.mem.raw_addr(base_raw);
            const rem = base_addr % 8;
            var aligned_addr: usize = base_addr;
            if rem != 0 {
                aligned_addr = base_addr + (8 - rem);
            }

            const p0 = intrinsic.mem.raw_ptr_from_addr(Pair, aligned_addr);
            if intrinsic.mem.raw_ptr_is_null(p0) {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 2;
            }
            if intrinsic.mem.raw_ptr_addr(p0) != aligned_addr {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 3;
            }

            const p1 = intrinsic.mem.raw_ptr_offset(p0, 1);
            if intrinsic.mem.raw_ptr_addr(p1) != aligned_addr + 8 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 4;
            }
            const back = intrinsic.mem.raw_ptr_offset(p1, -1);
            if intrinsic.mem.raw_ptr_addr(back) != aligned_addr {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 5;
            }

            intrinsic.mem.raw_ptr_write(p0, Pair { first: 10, second: 20 });
            intrinsic.mem.raw_ptr_write(p1, Pair { first: 30, second: 40 });

            const r0 = intrinsic.mem.raw_ptr_read(p0);
            const r1 = intrinsic.mem.raw_ptr_read(p1);
            if r0.first != 10 || r0.second != 20 || r1.first != 30 || r1.second != 40 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 6;
            }

            const u32_ptr = intrinsic.mem.raw_ptr_cast(u32, p1);
            const second_u32_ptr = intrinsic.mem.raw_ptr_offset(u32_ptr, 1);
            if intrinsic.mem.raw_ptr_read(u32_ptr) != 30 || intrinsic.mem.raw_ptr_read(second_u32_ptr) != 40 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 7;
            }

            const as_raw = intrinsic.mem.raw_ptr_to_raw(p1);
            const back_from_raw = intrinsic.mem.raw_ptr_from_raw(Pair, as_raw);
            if intrinsic.mem.raw_ptr_read(back_from_raw).second != 40 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 8;
            }

            const node = Node { tag: 7, next: p0 };
            if node.tag != 7 || intrinsic.mem.raw_ptr_read(node.next).first != 10 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 9;
            }
        }
        intrinsic.mem.release(move buffer);
        intrinsic.mem.end(move allocator);
        return 42;
    }
    ";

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
    let prefix = "fn main() -> i32 { var storage: [u8; 32] = [0; 32]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0); const raw = intrinsic.mem.raw(&mut buffer); var ptr: RawPtr<u32> = unsafe { intrinsic.mem.raw_ptr_null(u32) }; ";
    let suffix =
        " intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 0; }";
    for snippet in [
        "const p = intrinsic.mem.raw_ptr_from_addr(u32, 0);",
        "const a = intrinsic.mem.raw_ptr_addr(ptr);",
        "const p = intrinsic.mem.raw_ptr_null(u32);",
        "const b = intrinsic.mem.raw_ptr_is_null(ptr);",
        "const v = intrinsic.mem.raw_ptr_read(ptr);",
        "intrinsic.mem.raw_ptr_write(ptr, 1);",
        "const p = intrinsic.mem.raw_ptr_offset(ptr, 1);",
        "const p = intrinsic.mem.raw_ptr_cast(u8, ptr);",
        "const r = intrinsic.mem.raw_ptr_to_raw(ptr);",
        "const p = intrinsic.mem.raw_ptr_from_raw(u32, raw);",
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
            "fn main() -> i32 {{ unsafe {{ const p = intrinsic.mem.raw_ptr_null(u32); intrinsic.thread.{check}(&p); }} return 0; }}"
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
    let source = r"
    fn main() -> i32 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(Buffer);
            const b = intrinsic.mem.raw_ptr_read(p);
            intrinsic.mem.release(move b);
        }
        return 0;
    }
    ";
    let output = Workspace::new("zeo-typed-ptr").program_command(source, false);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("copyable value type"), "{stderr}");
}

#[test]
fn typed_ptr_deref_field_and_index_in_place() {
    let source = r"
    repr(C) struct Pair {
        pub first: u32,
        pub second: u32,
    }

    struct Ordinary {
        pub a: u64,
        pub b: u64,
    }

    fn main() -> i32 {
        var storage: [u8; 128] = [0; 128];
        var allocator = intrinsic.mem.fixed(&mut storage);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 128, 0);
        const base_raw = intrinsic.mem.raw(&mut buffer);

        var vec_backing = [intrinsic.region.storage(Pair); 2];
        var vec = intrinsic.storage.fixed(&mut vec_backing);
        match intrinsic.storage.push(&mut vec, Pair { first: 11, second: 22 }) {
            Result.Ok => {}
            Result.Err(_) => { intrinsic.storage.end(move vec); intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 1; }
        }
        match intrinsic.storage.push(&mut vec, Pair { first: 33, second: 44 }) {
            Result.Ok => {}
            Result.Err(_) => { intrinsic.storage.end(move vec); intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 2; }
        }

        unsafe {
            const base_addr = intrinsic.mem.raw_addr(base_raw);
            const rem = base_addr % 8;
            var aligned_addr: usize = base_addr;
            if rem != 0 {
                aligned_addr = base_addr + (8 - rem);
            }

            const p = intrinsic.mem.raw_ptr_from_addr(Pair, aligned_addr);
            (*p).first = 10;
            (*p).second = 20;
            if (*p).first != 10 || (*p).second != 20 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 3;
            }

            p[1] = Pair { first: 30, second: 40 };
            p[1].first = 35;
            if p[1].first != 35 || p[1].second != 40 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 4;
            }

            const p1 = intrinsic.mem.raw_ptr_offset(p, 1);
            const neg: isize = -1;
            if p1[neg].first != 10 || p1[-1].second != 20 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 5;
            }

            const ord = intrinsic.mem.raw_ptr_from_addr(Ordinary, aligned_addr + 32);
            (*ord).a = 100;
            (*ord).b = 200;
            if (*ord).a != 100 || (*ord).b != 200 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 6;
            }

            const u32_p = intrinsic.mem.raw_ptr_cast(u32, p);
            *u32_p = 77;
            if *u32_p != 77 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 7;
            }

            intrinsic.storage.copy_to_raw(&vec, p);
            if p[0].first != 11 || p[0].second != 22 || p[1].first != 33 || p[1].second != 44 {
                intrinsic.storage.end(move vec);
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 8;
            }
        }

        while intrinsic.storage.len(&vec) > 0 {
            match intrinsic.storage.pop(&mut vec) {
                Option.Some(_) => {}
                Option.None => {}
            }
        }
        intrinsic.storage.end(move vec);

        var slice_mut = intrinsic.mem.slice_mut(&mut buffer);
        unsafe {
            const mp = intrinsic.mem.slice_mut_as_raw_ptr(u8, &mut slice_mut);
            mp[0] = 99;
        }
        const slice_ro = intrinsic.mem.slice(&buffer);
        unsafe {
            const rp = intrinsic.mem.slice_as_raw_ptr(u8, slice_ro);
            if rp[0] != 99 {
                intrinsic.mem.release(move buffer);
                intrinsic.mem.end(move allocator);
                return 9;
            }
        }

        intrinsic.mem.release(move buffer);
        intrinsic.mem.end(move allocator);
        return 42;
    }
    ";

    let workspace = Workspace::new("zeo-typed-ptr-ergo");
    let emitted = workspace.emit(source);
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let c_output = std::fs::read_to_string(workspace.0.join("output.c")).unwrap();
    assert!(
        c_output.contains(")->"),
        "expected (*ptr).field to lower to -> in C:\n{c_output}"
    );
    workspace.run_program(source);
}

#[test]
fn typed_ptr_deref_index_and_storage_require_unsafe() {
    let prefix = r"
    repr(C) struct Pair { pub first: u32, pub second: u32 }
    fn main() -> i32 {
        var storage: [u8; 32] = [0; 32];
        var allocator = intrinsic.mem.fixed(&mut storage);
        var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0);
        var slice_mut = intrinsic.mem.slice_mut(&mut buffer);
        const slice_ro = intrinsic.mem.slice(&buffer);
        var vec_backing = [intrinsic.region.storage(u32); 1];
        var vec = intrinsic.storage.fixed(&mut vec_backing);
        var ptr: RawPtr<u32> = unsafe { intrinsic.mem.raw_ptr_null(u32) };
        var pair_ptr: RawPtr<Pair> = unsafe { intrinsic.mem.raw_ptr_null(Pair) };
    ";
    let suffix = r"
        intrinsic.storage.end(move vec);
        intrinsic.mem.release(move buffer);
        intrinsic.mem.end(move allocator);
        return 0;
    }
    ";
    for snippet in [
        "const x = *ptr;",
        "*ptr = 1;",
        "const f = (*pair_ptr).first;",
        "(*pair_ptr).first = 1;",
        "const x = ptr[0];",
        "ptr[0] = 1;",
        "const rp = intrinsic.mem.slice_as_raw_ptr(u8, slice_ro);",
        "const mp = intrinsic.mem.slice_mut_as_raw_ptr(u8, &mut slice_mut);",
        "intrinsic.storage.copy_to_raw(&vec, ptr);",
    ] {
        let source = format!("{prefix}{snippet}{suffix}");
        let output = Workspace::new("zeo-typed-ptr-unsafe").program_command(&source, false);
        assert!(
            !output.status.success(),
            "expected unsafe error for: {snippet}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("unsafe"), "{stderr}");
    }
}

#[test]
fn typed_ptr_index_rejects_non_index_type() {
    let source = r"
    fn main() -> i32 {
        unsafe {
            const p = intrinsic.mem.raw_ptr_null(u32);
            const idx: i32 = 0;
            const v = p[idx];
            _ = v;
        }
        return 0;
    }
    ";
    let output = Workspace::new("zeo-typed-ptr-idx").program_command(source, false);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("usize or isize"), "{stderr}");
}

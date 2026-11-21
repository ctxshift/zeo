use super::Workspace;

#[test]
fn raw_addr_roundtrip_and_word_sized_ops() {
    Workspace::new("zeo-raw-ops").run_program(
        r"
        fn main() -> i32 {
            var storage: [u8; 64] = [0; 64];
            var allocator = intrinsic.mem.fixed(&mut storage);
            var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 64, 0);
            const base = intrinsic.mem.raw(&mut buffer);
            unsafe {
                const base_addr = intrinsic.mem.raw_addr(base);
                const rem = base_addr % 8;
                var aligned_addr: usize = base_addr;
                if rem != 0 {
                    aligned_addr = base_addr + (8 - rem);
                }
                const ptr = intrinsic.mem.raw_from_addr(aligned_addr);
                if intrinsic.mem.raw_addr(ptr) != aligned_addr {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 1;
                }
                intrinsic.mem.raw_write_u32(ptr, 0, 305419896);
                intrinsic.mem.raw_write_u64(ptr, 8, 123456789012345);
                const sentinel: usize = aligned_addr + 16;
                intrinsic.mem.raw_write_usize(ptr, 16, sentinel);

                if intrinsic.mem.raw_read_u32(ptr, 0) != 305419896 {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 2;
                }
                if intrinsic.mem.raw_read_u64(ptr, 8) != 123456789012345 {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 3;
                }
                if intrinsic.mem.raw_read_usize(ptr, 16) != sentinel {
                    intrinsic.mem.release(move buffer);
                    intrinsic.mem.end(move allocator);
                    return 4;
                }
            }
            intrinsic.mem.release(move buffer);
            intrinsic.mem.end(move allocator);
            return 42;
        }
        ",
    );
}

#[test]
fn raw_addr_and_word_ops_require_unsafe() {
    let prefix = "fn main() -> i32 { var storage: [u8; 32] = [0; 32]; var allocator = intrinsic.mem.fixed(&mut storage); var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0); const ptr = intrinsic.mem.raw(&mut buffer); ";
    let suffix =
        " intrinsic.mem.release(move buffer); intrinsic.mem.end(move allocator); return 0; }";
    for snippet in [
        "const a = intrinsic.mem.raw_addr(ptr);",
        "const p = intrinsic.mem.raw_from_addr(0);",
        "const x = intrinsic.mem.raw_read_usize(ptr, 0);",
        "intrinsic.mem.raw_write_usize(ptr, 0, 1);",
        "const x = intrinsic.mem.raw_read_u64(ptr, 0);",
        "intrinsic.mem.raw_write_u64(ptr, 0, 1);",
        "const x = intrinsic.mem.raw_read_u32(ptr, 0);",
        "intrinsic.mem.raw_write_u32(ptr, 0, 1);",
    ] {
        let source = format!("{prefix}{snippet}{suffix}");
        let output = Workspace::new("zeo-raw-ops").program_command(&source, false);
        assert!(
            !output.status.success(),
            "expected unsafe error for: {snippet}"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("unsafe"), "{stderr}");
    }
}

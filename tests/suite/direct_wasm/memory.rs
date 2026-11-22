use super::{Workspace, instantiate};

#[test]
fn direct_wasm_fixed_buffer_lifetime_and_capacity() {
    let source = r"
use intrinsic;
export C fn exercise(capacity: usize) -> u8 {
    var bytes: [u8; 16] = [0; 16];
    var allocator = intrinsic.mem.fixed(&mut bytes);
    defer intrinsic.mem.end(move allocator);
    var first = intrinsic.mem.allocate_or_panic(&mut allocator, 16, 9);
    intrinsic.mem.release(move first);
    var second = intrinsic.mem.allocate_or_panic(&mut allocator, capacity, 42);
    defer intrinsic.mem.release(move second);
    unsafe { return intrinsic.mem.raw_read(intrinsic.mem.raw(&mut second), 0); }
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("wasm-fixed-buffer");
        let (mut store, _, instance) = instantiate(&ws, source, backend, false);
        let exercise = instance
            .get_typed_func::<i32, i32>(&store, "exercise")
            .unwrap();
        assert_eq!(exercise.call(&mut store, 16).unwrap(), 42);
        assert!(exercise.call(&mut store, 17).is_err());
    }
}

// The offsets below are the wasm32 C ABI for a u8 followed by u64 and u16[3].
// Two adjacent records exercise the tail padding in the stride as well.
#[test]
fn direct_wasm_reads_and_writes_nested_host_storage() {
    let source = r"
use intrinsic;
struct Row { flag: u8, stamp: u64, words: [u16; 3], }
export C fn change(raw: RawPtr<Row>, index: usize) -> u16 {
    unsafe {
        raw[1].words[index] = 9029;
        return raw[0].words[index];
    }
}
export C fn bytes() -> usize { return intrinsic.mem.size_of(Row); }
fn mark(raw: RawPtr<u32>, digit: u32) -> usize {
    unsafe { raw[1] = raw[1] * 10 + digit; }
    return 0;
}
export C fn order(raw: RawPtr<u32>) -> u32 {
    unsafe {
        raw[mark(raw, 2)] = intrinsic.num.assert_exact(u32, mark(raw, 1));
        raw[mark(raw, 4)] += intrinsic.num.assert_exact(u32, mark(raw, 3));
        return raw[1];
    }
}
export C fn narrow(raw: RawPtr<Option<i8>>) -> i32 {
    unsafe {
        match raw[0] {
            Option.Some(x) => return intrinsic.num.assert_exact(i32, x),
            Option.None => return 0,
        }
    }
}
";
    for backend in ["direct-wasm", "c"] {
        if backend == "c" && crate::common::wasi::installed_tools().is_none() {
            continue;
        }
        let ws = Workspace::new("direct-wasm-memory-layout");
        let (mut store, _, instance) = instantiate(&ws, source, backend, true);
        let bytes = instance.get_typed_func::<(), i32>(&store, "bytes").unwrap();
        assert_eq!(bytes.call(&mut store, ()).unwrap(), 24);
        let mem = instance.get_memory(&store, "memory").unwrap();
        let base = 256;
        mem.write(&mut store, base + 18, &[0xfe, 0xff]).unwrap();
        let change = instance
            .get_typed_func::<(i32, i32), i32>(&store, "change")
            .unwrap();
        assert_eq!(change.call(&mut store, (256, 1)).unwrap(), 65534);
        let mut written = [0; 2];
        mem.read(&store, base + 24 + 18, &mut written).unwrap();
        assert_eq!(written, 9029u16.to_le_bytes());
        let order = instance
            .get_typed_func::<i32, i32>(&store, "order")
            .unwrap();
        assert_eq!(order.call(&mut store, 512).unwrap(), 1234);
        mem.write(&mut store, 768, &[1, 0, 0, 0, 0xd2, 0xab, 0xcd, 0xef])
            .unwrap();
        let narrow = instance
            .get_typed_func::<i32, i32>(&store, "narrow")
            .unwrap();
        assert_eq!(narrow.call(&mut store, 768).unwrap(), -46);
        assert!(change.call(&mut store, (256, 3)).is_err());
    }
}

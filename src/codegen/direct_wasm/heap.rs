//! First-fit allocator for freestanding Wasm linear memory.
//!
//! Each owned region starts on a fresh Wasm page. The singly linked list stays
//! in address order even if the host or a foreign allocator also grows memory.
//! A block stores its payload length, free flag, and successor in an aligned
//! header. Payloads and headers both have 16-byte alignment.
use super::Arch;
use wasm_encoder::{BlockType, Function, Instruction as I, MemArg};

const HEADER: i32 = 16;

fn field(offset: u64) -> MemArg {
    MemArg {
        offset,
        align: 2,
        memory_index: 0,
    }
}

fn emit(code: &mut Function, instructions: &[I<'_>]) {
    for instruction in instructions {
        code.instruction(instruction);
    }
}

/// Allocate `size` bytes using the list rooted at `*head_addr`. Return zero
/// when the request cannot fit, including a failed `memory.grow`.
pub(super) fn alloc(arch: Arch) -> Function {
    const SIZE: u32 = 0;
    const LINK: u32 = 1; // Initially head_addr, then &previous.next.
    const BLOCK: u32 = 2;
    const NEXT: u32 = 3;
    const CAPACITY: u32 = 4;
    const PAGES: u32 = 5;
    const REMAINDER: u32 = 6;
    let header = if arch == Arch::Wasm64 { 32 } else { HEADER };
    let mut f = Function::new([(5, arch.ptr_val_type())]);
    // Leave room for alignment rounding and a header; zero-sized allocations
    // still have distinct, aligned addresses and may be released.
    emit(
        &mut f,
        &[
            I::LocalGet(SIZE),
            arch.ptr_const(i64::from(-header - 16).cast_unsigned()),
            arch.ptr_gt_u(),
            I::If(BlockType::Empty),
            arch.ptr_const(0u32),
            I::Return,
            I::End,
            I::LocalGet(SIZE),
            arch.ptr_eqz(),
            if arch == Arch::Wasm64 {
                I::I64ExtendI32U
            } else {
                I::Nop
            },
            I::LocalGet(SIZE),
            arch.ptr_add(),
            arch.ptr_const(i64::from(15).cast_unsigned()),
            arch.ptr_add(),
            arch.ptr_const(i64::from(-16).cast_unsigned()),
            arch.ptr_and(),
            I::LocalSet(SIZE),
            I::LocalGet(LINK),
            arch.ptr_load(field(0)),
            I::LocalSet(BLOCK),
            I::Loop(BlockType::Empty),
        ],
    );
    // At the end of the list, append fresh pages. All existing memory,
    // including host-grown pages, stays untouched.
    emit(
        &mut f,
        &[
            I::LocalGet(BLOCK),
            arch.ptr_eqz(),
            I::If(BlockType::Empty),
            I::LocalGet(SIZE),
            arch.ptr_const(i64::from(header - 1).cast_unsigned()),
            arch.ptr_add(),
            arch.ptr_const(i64::from(16).cast_unsigned()),
            arch.ptr_shr_u(),
            arch.ptr_const(1u32),
            arch.ptr_add(),
            I::LocalTee(PAGES),
            I::MemoryGrow(0),
            I::LocalTee(BLOCK),
            arch.ptr_const(i64::from(-1).cast_unsigned()),
            arch.ptr_eq(),
            I::If(BlockType::Empty),
            arch.ptr_const(0u32),
            I::Return,
            I::End,
            I::LocalGet(BLOCK),
            arch.ptr_const(i64::from(16).cast_unsigned()),
            arch.ptr_shl(),
            I::LocalSet(BLOCK),
            I::LocalGet(LINK),
            I::LocalGet(BLOCK),
            arch.ptr_store(field(0)),
            I::LocalGet(BLOCK),
            I::LocalGet(PAGES),
            arch.ptr_const(i64::from(16).cast_unsigned()),
            arch.ptr_shl(),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_sub(),
            arch.ptr_store(field(0)),
            I::LocalGet(BLOCK),
            I::I32Const(1),
            I::I32Store(field(u64::from(arch.ptr_bytes()))),
            I::End,
            I::LocalGet(BLOCK),
            I::I32Load(field(u64::from(arch.ptr_bytes()))),
            I::If(BlockType::Empty),
        ],
    );
    // Join adjacent free successors before checking fit. Host-owned pages
    // create gaps in the chain and must never be included in a merge.
    emit(
        &mut f,
        &[
            I::Block(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::LocalGet(BLOCK),
            arch.ptr_load(field(0)),
            I::LocalSet(CAPACITY),
            I::LocalGet(BLOCK),
            arch.ptr_load(field(u64::from(2 * arch.ptr_bytes()))),
            I::LocalTee(NEXT),
            arch.ptr_eqz(),
            I::BrIf(1),
            I::LocalGet(NEXT),
            I::I32Load(field(u64::from(arch.ptr_bytes()))),
            I::I32Eqz,
            I::BrIf(1),
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            arch.ptr_add(),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_add(),
            I::LocalGet(NEXT),
            arch.ptr_ne(),
            I::BrIf(1),
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_add(),
            I::LocalGet(NEXT),
            arch.ptr_load(field(0)),
            arch.ptr_add(),
            arch.ptr_store(field(0)),
            I::LocalGet(BLOCK),
            I::LocalGet(NEXT),
            arch.ptr_load(field(u64::from(2 * arch.ptr_bytes()))),
            arch.ptr_store(field(u64::from(2 * arch.ptr_bytes()))),
            I::Br(0),
            I::End,
            I::End,
        ],
    );
    // Split only when the remainder can hold a header and a nonempty payload.
    emit(
        &mut f,
        &[
            I::LocalGet(CAPACITY),
            I::LocalGet(SIZE),
            arch.ptr_ge_u(),
            I::If(BlockType::Empty),
        ],
    );
    split(&mut f, arch, header, BLOCK, SIZE, CAPACITY, REMAINDER);
    emit(
        &mut f,
        &[
            I::LocalGet(BLOCK),
            I::I32Const(0),
            I::I32Store(field(u64::from(arch.ptr_bytes()))),
            I::LocalGet(BLOCK),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_add(),
            I::Return,
            I::End,
            I::End,
            I::LocalGet(BLOCK),
            arch.ptr_const(2 * arch.ptr_bytes()),
            arch.ptr_add(),
            I::LocalTee(LINK),
            arch.ptr_load(field(0)),
            I::LocalSet(BLOCK),
            I::Br(0),
            I::End,
            I::Unreachable,
            I::End,
        ],
    );
    f
}

fn split(
    f: &mut Function,
    arch: Arch,
    header: i32,
    block: u32,
    size: u32,
    capacity: u32,
    remainder: u32,
) {
    emit(
        f,
        &[
            I::LocalGet(capacity),
            I::LocalGet(size),
            arch.ptr_sub(),
            arch.ptr_const(i64::from(header + 16).cast_unsigned()),
            arch.ptr_ge_u(),
            I::If(BlockType::Empty),
            I::LocalGet(block),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_add(),
            I::LocalGet(size),
            arch.ptr_add(),
            I::LocalSet(remainder),
            I::LocalGet(remainder),
            I::LocalGet(capacity),
            I::LocalGet(size),
            arch.ptr_sub(),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_sub(),
            arch.ptr_store(field(0)),
            I::LocalGet(remainder),
            I::I32Const(1),
            I::I32Store(field(u64::from(arch.ptr_bytes()))),
            I::LocalGet(remainder),
            I::LocalGet(block),
            arch.ptr_load(field(u64::from(2 * arch.ptr_bytes()))),
            arch.ptr_store(field(u64::from(2 * arch.ptr_bytes()))),
            I::LocalGet(block),
            I::LocalGet(remainder),
            arch.ptr_store(field(u64::from(2 * arch.ptr_bytes()))),
            I::LocalGet(block),
            I::LocalGet(size),
            arch.ptr_store(field(0)),
            I::End,
        ],
    );
}

/// Resize a live block without moving it. Probe contiguous free successors before
/// updating any list links, so a failed request leaves their storage available.
pub(super) fn resize_in_place(arch: Arch) -> Function {
    const BLOCK: u32 = 0; // parameter starts as the data pointer
    const SIZE: u32 = 1;
    const CAPACITY: u32 = 2;
    const CURSOR: u32 = 3;
    const NEXT: u32 = 4;
    const REMAINDER: u32 = 5;
    let header = if arch == Arch::Wasm64 { 32 } else { HEADER };
    let mut f = Function::new([(4, arch.ptr_val_type())]);
    emit(
        &mut f,
        &[
            I::LocalGet(SIZE),
            arch.ptr_const(i64::from(-header - 16).cast_unsigned()),
            arch.ptr_gt_u(),
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(SIZE),
            arch.ptr_eqz(),
            if arch == Arch::Wasm64 {
                I::I64ExtendI32U
            } else {
                I::Nop
            },
            I::LocalGet(SIZE),
            arch.ptr_add(),
            arch.ptr_const(i64::from(15).cast_unsigned()),
            arch.ptr_add(),
            arch.ptr_const(i64::from(-16).cast_unsigned()),
            arch.ptr_and(),
            I::LocalSet(SIZE),
            I::LocalGet(BLOCK),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_sub(),
            I::LocalTee(BLOCK),
            I::LocalTee(CURSOR),
            arch.ptr_load(field(0)),
            I::LocalSet(CAPACITY),
            I::Block(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::LocalGet(CAPACITY),
            I::LocalGet(SIZE),
            arch.ptr_ge_u(),
            I::BrIf(1),
            I::LocalGet(CURSOR),
            arch.ptr_load(field(u64::from(2 * arch.ptr_bytes()))),
            I::LocalTee(NEXT),
            arch.ptr_eqz(),
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(NEXT),
            I::I32Load(field(u64::from(arch.ptr_bytes()))),
            I::I32Eqz,
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            arch.ptr_add(),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_add(),
            I::LocalGet(NEXT),
            arch.ptr_ne(),
            I::I32Or,
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(CAPACITY),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_add(),
            I::LocalGet(NEXT),
            I::LocalTee(CURSOR),
            arch.ptr_load(field(0)),
            arch.ptr_add(),
            I::LocalSet(CAPACITY),
            I::Br(0),
            I::End,
            I::End,
            I::LocalGet(BLOCK),
            I::LocalGet(CURSOR),
            arch.ptr_load(field(u64::from(2 * arch.ptr_bytes()))),
            arch.ptr_store(field(u64::from(2 * arch.ptr_bytes()))),
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            arch.ptr_store(field(0)),
        ],
    );
    split(&mut f, arch, header, BLOCK, SIZE, CAPACITY, REMAINDER);
    emit(&mut f, &[I::I32Const(1), I::End]);
    f
}

pub(super) fn free(arch: Arch) -> Function {
    let header = if arch == Arch::Wasm64 { 32 } else { HEADER };
    let mut f = Function::new([]);
    emit(
        &mut f,
        &[
            I::LocalGet(0),
            arch.ptr_eqz(),
            I::I32Eqz,
            I::If(BlockType::Empty),
            I::LocalGet(0),
            arch.ptr_const(i64::from(header).cast_unsigned()),
            arch.ptr_sub(),
            I::I32Const(1),
            I::I32Store(field(u64::from(arch.ptr_bytes()))),
            I::End,
            I::End,
        ],
    );
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::ValType;
    use wasm_encoder::{
        CodeSection, ExportKind, ExportSection, FunctionSection, MemorySection, MemoryType, Module,
        TypeSection,
    };
    use wasmi::{Engine, Linker, Store};

    #[test]
    fn reuse_alignment_oom_and_host_growth() {
        const HEAD: i32 = 1024;
        let mut types = TypeSection::new();
        types.ty().function([ValType::I32; 2], [ValType::I32]);
        types.ty().function([ValType::I32], []);
        let mut functions = FunctionSection::new();
        functions.function(0).function(1).function(0);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1,
            maximum: Some(5),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut exports = ExportSection::new();
        exports
            .export("alloc", ExportKind::Func, 0)
            .export("free", ExportKind::Func, 1)
            .export("resize", ExportKind::Func, 2)
            .export("memory", ExportKind::Memory, 0);
        let mut code = CodeSection::new();
        code.function(&alloc(Arch::Wasm32))
            .function(&free(Arch::Wasm32))
            .function(&resize_in_place(Arch::Wasm32));
        let mut module = Module::new();
        module
            .section(&types)
            .section(&functions)
            .section(&memories)
            .section(&exports)
            .section(&code);
        let engine = Engine::default();
        let module = wasmi::Module::new(&engine, module.finish().as_slice()).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let allocate = instance
            .get_typed_func::<(i32, i32), i32>(&store, "alloc")
            .unwrap();
        let release = instance.get_typed_func::<i32, ()>(&store, "free").unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();

        let resize = instance
            .get_typed_func::<(i32, i32), i32>(&store, "resize")
            .unwrap();
        let original = allocate.call(&mut store, (4096, HEAD)).unwrap();
        assert_eq!(resize.call(&mut store, (original, 31)).unwrap(), 1);
        let neighbor = allocate.call(&mut store, (4000, HEAD)).unwrap();
        assert_eq!(neighbor, original + 32 + HEADER);
        assert_eq!(resize.call(&mut store, (original, 2048)).unwrap(), 0);
        release.call(&mut store, neighbor).unwrap();
        assert_eq!(resize.call(&mut store, (original, 4096)).unwrap(), 1);
        release.call(&mut store, original).unwrap();

        let empty = allocate.call(&mut store, (0, HEAD)).unwrap();
        assert_ne!(empty, 0);
        assert_eq!(empty % 16, 0);
        let left = allocate.call(&mut store, (64, HEAD)).unwrap();
        let right = allocate.call(&mut store, (64, HEAD)).unwrap();
        let fence = allocate.call(&mut store, (64, HEAD)).unwrap();
        assert!(empty < left && left < right && right < fence);
        release.call(&mut store, left).unwrap();
        release.call(&mut store, right).unwrap();
        assert_eq!(allocate.call(&mut store, (128, HEAD)).unwrap(), left);
        let host = usize::try_from(memory.grow(&mut store, 1).unwrap()).unwrap() * 65536;
        memory.write(&mut store, host, &[0xa5; 16]).unwrap();
        let big = allocate.call(&mut store, (90_000, HEAD)).unwrap();
        assert!(usize::try_from(big).unwrap() > host + 65535);
        assert_eq!(allocate.call(&mut store, (200_000, HEAD)).unwrap(), 0);
        assert_eq!(allocate.call(&mut store, (-1, HEAD)).unwrap(), 0);
        for address in [0, big, fence, left, empty] {
            release.call(&mut store, address).unwrap();
        }
        assert_eq!(allocate.call(&mut store, (92_000, HEAD)).unwrap(), big);
        let mut marker = [0; 16];
        memory.read(&store, host, &mut marker).unwrap();
        assert_eq!(marker, [0xa5; 16]);
    }
}

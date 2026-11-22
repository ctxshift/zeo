//! First-fit allocator for freestanding wasm32 linear memory.
//!
//! Each owned region starts on a fresh Wasm page. The singly linked list stays
//! in address order even if the host or a foreign allocator also grows memory.
//! A block stores its payload length, free flag, and successor in a 16-byte
//! header. Payloads and headers both have 16-byte alignment.
use wasm_encoder::{BlockType, Function, Instruction as I, MemArg, ValType};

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
pub(super) fn alloc() -> Function {
    const SIZE: u32 = 0;
    const LINK: u32 = 1; // Initially head_addr, then &previous.next.
    const BLOCK: u32 = 2;
    const NEXT: u32 = 3;
    const CAPACITY: u32 = 4;
    const PAGES: u32 = 5;
    const REMAINDER: u32 = 6;
    let mut f = Function::new([(5, ValType::I32)]);
    // Leave room for alignment rounding and a header; zero-sized allocations
    // still have distinct, aligned addresses and may be released.
    emit(
        &mut f,
        &[
            I::LocalGet(SIZE),
            I::I32Const(-32),
            I::I32GtU,
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(SIZE),
            I::I32Eqz,
            I::LocalGet(SIZE),
            I::I32Add,
            I::I32Const(15),
            I::I32Add,
            I::I32Const(-16),
            I::I32And,
            I::LocalSet(SIZE),
            I::LocalGet(LINK),
            I::I32Load(field(0)),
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
            I::I32Eqz,
            I::If(BlockType::Empty),
            I::LocalGet(SIZE),
            I::I32Const(HEADER - 1),
            I::I32Add,
            I::I32Const(16),
            I::I32ShrU,
            I::I32Const(1),
            I::I32Add,
            I::LocalTee(PAGES),
            I::MemoryGrow(0),
            I::LocalTee(BLOCK),
            I::I32Const(-1),
            I::I32Eq,
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(BLOCK),
            I::I32Const(16),
            I::I32Shl,
            I::LocalSet(BLOCK),
            I::LocalGet(LINK),
            I::LocalGet(BLOCK),
            I::I32Store(field(0)),
            I::LocalGet(BLOCK),
            I::LocalGet(PAGES),
            I::I32Const(16),
            I::I32Shl,
            I::I32Const(HEADER),
            I::I32Sub,
            I::I32Store(field(0)),
            I::LocalGet(BLOCK),
            I::I32Const(1),
            I::I32Store(field(4)),
            I::End,
            I::LocalGet(BLOCK),
            I::I32Load(field(4)),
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
            I::I32Load(field(0)),
            I::LocalSet(CAPACITY),
            I::LocalGet(BLOCK),
            I::I32Load(field(8)),
            I::LocalTee(NEXT),
            I::I32Eqz,
            I::BrIf(1),
            I::LocalGet(NEXT),
            I::I32Load(field(4)),
            I::I32Eqz,
            I::BrIf(1),
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            I::I32Add,
            I::I32Const(HEADER),
            I::I32Add,
            I::LocalGet(NEXT),
            I::I32Ne,
            I::BrIf(1),
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            I::I32Const(HEADER),
            I::I32Add,
            I::LocalGet(NEXT),
            I::I32Load(field(0)),
            I::I32Add,
            I::I32Store(field(0)),
            I::LocalGet(BLOCK),
            I::LocalGet(NEXT),
            I::I32Load(field(8)),
            I::I32Store(field(8)),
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
            I::I32GeU,
            I::If(BlockType::Empty),
        ],
    );
    split(&mut f, BLOCK, SIZE, CAPACITY, REMAINDER);
    emit(
        &mut f,
        &[
            I::LocalGet(BLOCK),
            I::I32Const(0),
            I::I32Store(field(4)),
            I::LocalGet(BLOCK),
            I::I32Const(HEADER),
            I::I32Add,
            I::Return,
            I::End,
            I::End,
            I::LocalGet(BLOCK),
            I::I32Const(8),
            I::I32Add,
            I::LocalTee(LINK),
            I::I32Load(field(0)),
            I::LocalSet(BLOCK),
            I::Br(0),
            I::End,
            I::Unreachable,
            I::End,
        ],
    );
    f
}

fn split(f: &mut Function, block: u32, size: u32, capacity: u32, remainder: u32) {
    emit(
        f,
        &[
            I::LocalGet(capacity),
            I::LocalGet(size),
            I::I32Sub,
            I::I32Const(HEADER + 16),
            I::I32GeU,
            I::If(BlockType::Empty),
            I::LocalGet(block),
            I::I32Const(HEADER),
            I::I32Add,
            I::LocalGet(size),
            I::I32Add,
            I::LocalSet(remainder),
            I::LocalGet(remainder),
            I::LocalGet(capacity),
            I::LocalGet(size),
            I::I32Sub,
            I::I32Const(HEADER),
            I::I32Sub,
            I::I32Store(field(0)),
            I::LocalGet(remainder),
            I::I32Const(1),
            I::I32Store(field(4)),
            I::LocalGet(remainder),
            I::LocalGet(block),
            I::I32Load(field(8)),
            I::I32Store(field(8)),
            I::LocalGet(block),
            I::LocalGet(remainder),
            I::I32Store(field(8)),
            I::LocalGet(block),
            I::LocalGet(size),
            I::I32Store(field(0)),
            I::End,
        ],
    );
}

/// Resize a live block without moving it. Probe contiguous free successors before
/// updating any list links, so a failed request leaves their storage available.
pub(super) fn resize_in_place() -> Function {
    const BLOCK: u32 = 0; // parameter starts as the data pointer
    const SIZE: u32 = 1;
    const CAPACITY: u32 = 2;
    const CURSOR: u32 = 3;
    const NEXT: u32 = 4;
    const REMAINDER: u32 = 5;
    let mut f = Function::new([(4, ValType::I32)]);
    emit(
        &mut f,
        &[
            I::LocalGet(SIZE),
            I::I32Const(-32),
            I::I32GtU,
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(SIZE),
            I::I32Eqz,
            I::LocalGet(SIZE),
            I::I32Add,
            I::I32Const(15),
            I::I32Add,
            I::I32Const(-16),
            I::I32And,
            I::LocalSet(SIZE),
            I::LocalGet(BLOCK),
            I::I32Const(HEADER),
            I::I32Sub,
            I::LocalTee(BLOCK),
            I::LocalTee(CURSOR),
            I::I32Load(field(0)),
            I::LocalSet(CAPACITY),
            I::Block(BlockType::Empty),
            I::Loop(BlockType::Empty),
            I::LocalGet(CAPACITY),
            I::LocalGet(SIZE),
            I::I32GeU,
            I::BrIf(1),
            I::LocalGet(CURSOR),
            I::I32Load(field(8)),
            I::LocalTee(NEXT),
            I::I32Eqz,
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(NEXT),
            I::I32Load(field(4)),
            I::I32Eqz,
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            I::I32Add,
            I::I32Const(HEADER),
            I::I32Add,
            I::LocalGet(NEXT),
            I::I32Ne,
            I::I32Or,
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Return,
            I::End,
            I::LocalGet(CAPACITY),
            I::I32Const(HEADER),
            I::I32Add,
            I::LocalGet(NEXT),
            I::LocalTee(CURSOR),
            I::I32Load(field(0)),
            I::I32Add,
            I::LocalSet(CAPACITY),
            I::Br(0),
            I::End,
            I::End,
            I::LocalGet(BLOCK),
            I::LocalGet(CURSOR),
            I::I32Load(field(8)),
            I::I32Store(field(8)),
            I::LocalGet(BLOCK),
            I::LocalGet(CAPACITY),
            I::I32Store(field(0)),
        ],
    );
    split(&mut f, BLOCK, SIZE, CAPACITY, REMAINDER);
    emit(&mut f, &[I::I32Const(1), I::End]);
    f
}

pub(super) fn free() -> Function {
    let mut f = Function::new([]);
    emit(
        &mut f,
        &[
            I::LocalGet(0),
            I::If(BlockType::Empty),
            I::LocalGet(0),
            I::I32Const(HEADER),
            I::I32Sub,
            I::I32Const(1),
            I::I32Store(field(4)),
            I::End,
            I::End,
        ],
    );
    f
}

#[cfg(test)]
mod tests {
    use super::*;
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
        code.function(&alloc())
            .function(&free())
            .function(&resize_in_place());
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

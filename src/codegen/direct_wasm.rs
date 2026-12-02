//! Experimental freestanding backend for checked Zeo functions.
use crate::check::{Program, Type};
mod heap;
mod lower;

// Internal call operands are replaced with module-local function indices at encoding.
const HEAP_ALLOC: u32 = u32::MAX;
const HEAP_FREE: u32 = u32::MAX - 1;
const HEAP_RESIZE_IN_PLACE: u32 = u32::MAX - 2;
mod object;
mod statics;

#[derive(Clone, Copy)]
enum DataRef {
    Slice(u32, u32),
    Static(usize),
}
use crate::config::{ArtifactKind, Platform};
use crate::syntax::Boundary;
use lower::Body;
use std::collections::{BTreeMap, BTreeSet};
use wasm_encoder::{
    CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection, FunctionSection,
    ImportSection, Instruction as I, MemorySection, MemoryType, Module, TypeSection, ValType,
};

pub(crate) fn check_target(platform: Platform, kind: ArtifactKind) -> Result<(), String> {
    if platform == Platform::Wasm32Freestanding && kind == ArtifactKind::SharedLibrary {
        Ok(())
    } else {
        Err("direct-wasm requires a wasm32-freestanding shared-library target".into())
    }
}

fn index(n: usize) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| "direct-wasm module exceeds wasm32 limits".into())
}

fn packed_variant(types: &crate::aggregate::Types, ty: Type) -> bool {
    let word = |t| {
        lower::pointer(types, t)
            || matches!(
                t,
                Type::Void
                    | Type::Bool
                    | Type::Integer(crate::arithmetic::integer::Integer { bits: 1..=32, .. })
            )
    };
    types.option_parts(ty).is_some_and(word)
        || types
            .result_parts(ty)
            .is_some_and(|(ok, err)| word(ok) && word(err))
}

fn layout(types: &crate::aggregate::Types, ty: Type) -> Result<Option<ValType>, String> {
    match ty {
        Type::Bool => Ok(Some(ValType::I32)),
        Type::Float(f) => Ok(Some(if f.bits() == 32 {
            ValType::F32
        } else {
            ValType::F64
        })),
        Type::Integer(i) if matches!(i.bits, 8 | 16 | 32) => Ok(Some(ValType::I32)),
        Type::Integer(i) if i.bits == 64 => Ok(Some(ValType::I64)),
        Type::Void => Ok(None),
        _ if lower::pointer(types, ty) || lower::memory::by_address(types, ty) => {
            Ok(Some(ValType::I32))
        }
        _ if matches!(
            types.memory_kind(ty),
            Some(
                crate::memory::Kind::Slice
                    | crate::memory::Kind::SliceMut
                    | crate::memory::Kind::Text
            )
        ) || packed_variant(types, ty) =>
        {
            Ok(Some(ValType::I64))
        }
        _ => Err(format!(
            "direct-wasm does not support type {}",
            types.name(ty)
        )),
    }
}

// Linear addresses below this offset stay unused, including the null pointer.
const DATA_START: u32 = 1024;
const STACK_BYTES: u32 = 8 * 1024 * 1024;
#[derive(Default)]
struct Literals {
    bytes: Vec<u8>,
    offsets: BTreeMap<Vec<u8>, u32>,
}
impl Literals {
    fn offset(&mut self, bytes: &[u8]) -> Result<u32, String> {
        if let Some(offset) = self.offsets.get(bytes) {
            return Ok(*offset);
        }
        let offset = index(self.bytes.len())?;
        offset
            .checked_add(index(bytes.len().max(1))?)
            .ok_or("wasm32 literal pool is too large")?;
        if bytes.is_empty() {
            self.bytes.push(0);
        } else {
            self.bytes.extend(bytes);
        }
        self.offsets.insert(bytes.to_vec(), offset);
        Ok(offset)
    }
}

pub(crate) fn emit(program: &Program, runtime_checks: bool) -> Result<Vec<u8>, String> {
    encode(program, runtime_checks, None, None)
}

pub(crate) fn emit_playground(program: &Program) -> Result<Vec<u8>, String> {
    const MEMORY_LIMIT_PAGES: u64 = 512; // 32 MiB
    encode(program, true, None, Some(MEMORY_LIMIT_PAGES))
}

#[cfg(feature = "host")]
pub(crate) struct LinkedObject {
    pub bytes: Vec<u8>,
    pub options: zeo_build::LinkOptions,
}

#[cfg(feature = "host")]
pub(crate) fn emit_object(program: &Program, runtime_checks: bool) -> Result<LinkedObject, String> {
    let mut options = zeo_build::LinkOptions::default();
    let bytes = encode(program, runtime_checks, Some(&mut options), None)?;
    Ok(LinkedObject { bytes, options })
}

fn encode(
    program: &Program,
    runtime_checks: bool,
    mut options: Option<&mut zeo_build::LinkOptions>,
    maximum_memory_pages: Option<u64>,
) -> Result<Vec<u8>, String> {
    let mut object = options.is_some().then(object::Metadata::default);
    let mut pending: Vec<_> = program
        .functions
        .iter()
        .enumerate()
        .filter_map(|(id, f)| (f.boundary == Some(Boundary::Export)).then_some(id))
        .collect();
    let mut literals = Literals::default();
    let mut reachable = BTreeSet::new();
    let mut bodies = BTreeMap::new();
    let mut heap_calls = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !reachable.insert(id) {
            continue;
        }
        let f = &program.functions[id];
        if f.task.is_some() {
            return Err("direct-wasm does not support tasks".into());
        }
        if f.boundary != Some(Boundary::Import) {
            let body = Body::lower(f, &program.types, &mut literals, runtime_checks)
                .map_err(|e| format!("{e} in {}", f.symbol))?;
            pending.extend(body.instructions.iter().filter_map(|i| match i {
                I::Call(target @ (HEAP_ALLOC | HEAP_FREE | HEAP_RESIZE_IN_PLACE)) => {
                    heap_calls.insert(*target);
                    None
                }
                I::Call(target) => Some(*target as usize),
                _ => None,
            }));
            bodies.insert(id, body);
        }
    }
    let mut ordered: Vec<_> = reachable.into_iter().collect();
    ordered.sort_by_key(|&id| program.functions[id].boundary != Some(Boundary::Import));
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut funcs = FunctionSection::new();
    let mut exports = ExportSection::new();
    let mut indices = BTreeMap::new();
    for (slot, id) in ordered.iter().copied().enumerate() {
        let slot = index(slot)?;
        indices.insert(id, slot);
        let f = &program.functions[id];
        if let Some(object) = &mut object {
            object.symbol(f.boundary, slot, &f.symbol);
        }
        if f.boundary.is_some()
            && f.parameters
                .iter()
                .map(|(_, ty)| *ty)
                .chain([f.result])
                .any(|ty| {
                    !lower::pointer(&program.types, ty)
                        && !matches!(
                            ty,
                            Type::Void
                                | Type::Float(_)
                                | Type::Integer(crate::arithmetic::integer::Integer {
                                    bits: 8 | 16 | 32 | 64,
                                    ..
                                })
                        )
                })
        {
            return Err(format!(
                "direct-wasm supports only scalar boundary signatures ({})",
                f.symbol
            ));
        }
        let sret = lower::memory::by_address(&program.types, f.result);
        let mut params = Vec::new();
        if sret {
            params.push(ValType::I32);
        }
        for (_, ty) in &f.parameters {
            params.extend(layout(&program.types, *ty)?);
        }
        types.ty().function(
            params,
            if sret {
                None
            } else {
                layout(&program.types, f.result)?
            },
        );
        if f.boundary == Some(Boundary::Import) {
            if maximum_memory_pages.is_some() {
                return Err("playground programs cannot import host functions".into());
            }
            imports.import("env", &f.symbol, EntityType::Function(slot));
            if let Some(options) = &mut options {
                options.host_imports.push(f.symbol.clone());
            }
        } else {
            funcs.function(slot);
            if f.boundary == Some(Boundary::Export) {
                if f.symbol == "memory" {
                    return Err("direct-wasm reserves the memory export".into());
                }
                exports.export(&f.symbol, ExportKind::Func, slot);
            }
        }
    }
    for &helper in &heap_calls {
        let slot = types.len();
        let (name, params, result) = if helper == HEAP_ALLOC {
            (
                "zeo.heap.alloc",
                &[ValType::I32, ValType::I32][..],
                Some(ValType::I32),
            )
        } else if helper == HEAP_RESIZE_IN_PLACE {
            (
                "zeo.heap.resize_in_place",
                &[ValType::I32, ValType::I32][..],
                Some(ValType::I32),
            )
        } else {
            ("zeo.heap.free", &[ValType::I32][..], None)
        };
        types.ty().function(params.iter().copied(), result);
        funcs.function(slot);
        indices.insert(helper as usize, slot);
        if let Some(metadata) = &mut object {
            metadata.symbol(None, slot, name);
        }
    }
    let uses_stack = bodies.values().any(|body| {
        body.instructions
            .iter()
            .any(|i| matches!(i, I::GlobalSet(0) | I::GlobalGet(0)))
    });
    let stack_global = wasm_encoder::GlobalType {
        val_type: ValType::I32,
        mutable: true,
        shared: false,
    };
    // In object files the stack global must use the linker's resolved global index.
    let stack_symbol = types.len();
    let pool_symbol = stack_symbol + u32::from(uses_stack);
    if uses_stack && let Some(metadata) = &mut object {
        metadata.stack();
        imports.import("env", "__stack_pointer", stack_global);
    }
    if uses_stack && let Some(options) = options {
        options.stack_first_bytes = Some(STACK_BYTES);
    }
    let data_start = if uses_stack && object.is_none() {
        STACK_BYTES
    } else {
        DATA_START
    };
    let has_head = heap_calls.contains(&HEAP_ALLOC);
    let pool = (!literals.offsets.is_empty()).then_some(literals.bytes.as_slice());
    let state_symbol = pool_symbol + u32::from(pool.is_some());
    let data_end = data_start
        .checked_add(index(literals.bytes.len())?)
        .ok_or("wasm32 data overflow")?;
    let state_address = data_end
        .checked_next_multiple_of(8)
        .ok_or("wasm32 heap state overflow")?;
    let mut state = statics::StaticData::new(has_head);
    let mut code = CodeSection::new();
    for id in ordered {
        if let Some(body) = bodies.remove(&id) {
            let mut function = wasm_encoder::Function::new_with_locals_types(body.locals);
            let mut relocations = Vec::new();
            for (position, mut instruction) in body.instructions.into_iter().enumerate() {
                if let Some(DataRef::Static(id)) = body.data_refs.get(&position) {
                    let offset = state.offset(program, *id)?;
                    if object.is_some() {
                        relocations.push(object::address(&mut function, state_symbol, offset)?);
                    } else {
                        let address = state_address
                            .checked_add(offset)
                            .ok_or("wasm32 static address overflow")?;
                        function.instruction(&I::I32Const(address.cast_signed()));
                    }
                    continue;
                }
                if let Some(&DataRef::Slice(offset, length)) = body.data_refs.get(&position) {
                    if object.is_some() {
                        relocations.push(object::literal_slice(
                            &mut function,
                            pool_symbol,
                            offset,
                            length,
                        )?);
                    } else {
                        let address = data_start
                            .checked_add(offset)
                            .ok_or("wasm32 literal pool is too large")?;
                        let packed = (u64::from(length) << 32) | u64::from(address);
                        function.instruction(&I::I64Const(packed.cast_signed()));
                    }
                    continue;
                }
                if object.is_some() && matches!(instruction, I::GlobalGet(0) | I::GlobalSet(0)) {
                    relocations.push(object::stack_pointer(
                        &mut function,
                        matches!(instruction, I::GlobalSet(0)),
                        stack_symbol,
                    ));
                    continue;
                }
                if let I::Call(target) = &mut instruction {
                    if *target == HEAP_ALLOC {
                        if object.is_some() {
                            relocations.push(object::address(&mut function, state_symbol, 0)?);
                        } else {
                            function.instruction(&I::I32Const(state_address.cast_signed()));
                        }
                    }
                    *target = indices[&(*target as usize)];
                    if object.is_some() {
                        relocations.push(object::call(&mut function, *target));
                        continue;
                    }
                }
                function.instruction(&instruction);
            }
            code.function(&function);
            if let Some(object) = &mut object {
                object.add_relocations(relocations, code.byte_len() - function.byte_len())?;
            }
        }
    }
    for helper in heap_calls {
        code.function(&match helper {
            HEAP_ALLOC => heap::alloc(),
            HEAP_FREE => heap::free(),
            HEAP_RESIZE_IN_PLACE => heap::resize_in_place(),
            _ => unreachable!(),
        });
    }
    let memory = MemoryType {
        minimum: u64::from(if state.bytes.is_empty() {
            data_end
        } else {
            state_address
                .checked_add(index(state.bytes.len())?)
                .ok_or("wasm32 static data overflow")?
        })
        .div_ceil(65536),
        maximum: maximum_memory_pages,
        memory64: false,
        shared: false,
        page_size_log2: None,
    };
    if memory
        .maximum
        .is_some_and(|maximum| memory.minimum > maximum)
    {
        return Err("program exceeds the playground linear memory limit".into());
    }
    if let Some(object) = object {
        imports.import("env", "__linear_memory", EntityType::Memory(memory));
        return object.finish(&types, &imports, &funcs, &code, pool, &state.bytes);
    }
    let mut memories = MemorySection::new();
    memories.memory(memory);
    exports.export("memory", ExportKind::Memory, 0);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&funcs)
        .section(&memories);
    if uses_stack {
        let mut globals = wasm_encoder::GlobalSection::new();
        globals.global(
            stack_global,
            &ConstExpr::i32_const(STACK_BYTES.cast_signed()),
        );
        module.section(&globals);
    }
    module.section(&exports).section(&code);
    if !literals.bytes.is_empty() || !state.bytes.is_empty() {
        let mut data = DataSection::new();
        data.active(
            0,
            &ConstExpr::i32_const(data_start.cast_signed()),
            literals.bytes,
        );
        if !state.bytes.is_empty() {
            data.active(
                0,
                &ConstExpr::i32_const(state_address.cast_signed()),
                state.bytes,
            );
        }
        module.section(&data);
    }
    Ok(module.finish())
}

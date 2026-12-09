//! Experimental freestanding backend for checked Zeo functions.
use crate::check::{Program, Type};
mod arch;
use arch::Arch;
mod fma;
mod heap;
const FMA_F32: u32 = u32::MAX - 3;
const FMA_F64: u32 = u32::MAX - 4;
const FMA_BITS: u32 = u32::MAX - 5;
mod lower;

// Internal call operands are replaced with module-local function indices at encoding.
const HEAP_ALLOC: u32 = u32::MAX;
const HEAP_FREE: u32 = u32::MAX - 1;
const HEAP_RESIZE_IN_PLACE: u32 = u32::MAX - 2;
mod object;
mod optimize;
mod statics;

#[derive(Clone, Copy)]
enum RelocRef {
    Literal(u32),
    Static(usize),
    FuncPtr(usize),
    Callback(crate::aggregate::Key),
}
use crate::config::{ArtifactKind, Platform};
use crate::syntax::Boundary;
use lower::Body;
use std::collections::{BTreeMap, BTreeSet};
use wasm_encoder::{
    CodeSection, ConstExpr, DataSection, ElementSection, Elements, EntityType, ExportKind,
    ExportSection, FunctionSection, ImportSection, Instruction as I, MemorySection, MemoryType,
    Module, RefType, TableSection, TableType, TypeSection, ValType,
};

pub(crate) fn check_target(platform: Platform, kind: ArtifactKind) -> Result<(), String> {
    if platform.is_freestanding_wasm() && kind == ArtifactKind::SharedLibrary {
        Ok(())
    } else {
        Err("direct-wasm requires a wasm32-freestanding or wasm64-freestanding shared-library target".into())
    }
}

fn index(n: usize) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| "direct-wasm module exceeds WebAssembly encoding limits".into())
}

fn packed_variant(arch: Arch, types: &crate::aggregate::Types, ty: Type) -> bool {
    let word = |t| {
        (arch == Arch::Wasm32
            && (lower::pointer(types, t) || lower::memory::is_spin_guard(types, t)))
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

fn layout(
    arch: Arch,
    types: &crate::aggregate::Types,
    ty: Type,
) -> Result<Option<ValType>, String> {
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
        _ if lower::pointer(types, ty)
            || lower::memory::is_spin_guard(types, ty)
            || lower::memory::by_address(arch, types, ty) =>
        {
            Ok(Some(arch.ptr_val_type()))
        }
        _ if lower::memory::is_slice_like(types, ty) || packed_variant(arch, types, ty) => {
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

pub(crate) fn emit_playground(program: &Program) -> Result<Vec<u8>, String> {
    const MEMORY_LIMIT_PAGES: u64 = 512; // 32 MiB
    encode(
        LoweredProgram::lower(program, Arch::Wasm32, true, OutputKind::Module)?,
        false,
        None,
        Some(MEMORY_LIMIT_PAGES),
    )
}

#[cfg(feature = "host")]
pub(crate) struct LinkedObject {
    pub bytes: Vec<u8>,
    pub options: zeo_build::LinkOptions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputKind {
    Module,
    Object,
}

/// Reachable Wasm bodies and the imports and other module resources they reference.
pub(crate) struct LoweredProgram<'a> {
    program: &'a Program,
    arch: Arch,
    literals: Literals,
    reachable: BTreeSet<usize>,
    bodies: BTreeMap<usize, Body>,
    helpers: BTreeSet<u32>,
    table_functions: BTreeSet<usize>,
    callback_types: BTreeSet<crate::aggregate::Key>,
    static_ids: BTreeSet<usize>,
}

impl<'a> LoweredProgram<'a> {
    /// Lower a checked artifact for its selected freestanding Wasm target.
    #[cfg(feature = "host")]
    pub(crate) fn for_target(
        program: &'a Program,
        platform: Platform,
        runtime_checks: bool,
        kind: OutputKind,
    ) -> Result<Self, String> {
        Self::lower(program, Arch::for_platform(platform)?, runtime_checks, kind)
    }

    /// Return the checked source file for each import the encoder will emit.
    #[cfg(feature = "host")]
    pub(crate) fn import_files(&self) -> impl Iterator<Item = usize> + '_ {
        self.reachable.iter().filter_map(|&id| {
            let function = &self.program.functions[id];
            (function.boundary == Some(Boundary::Import)).then_some(function.file)
        })
    }

    #[cfg(feature = "host")]
    pub(crate) fn emit_module(self) -> Result<Vec<u8>, String> {
        encode(self, false, None, None)
    }

    #[cfg(feature = "host")]
    pub(crate) fn emit_object(self, table64: bool) -> Result<LinkedObject, String> {
        let mut options = zeo_build::LinkOptions::default();
        let bytes = encode(self, table64, Some(&mut options), None)?;
        Ok(LinkedObject { bytes, options })
    }

    fn lower(
        program: &'a Program,
        arch: Arch,
        runtime_checks: bool,
        kind: OutputKind,
    ) -> Result<Self, String> {
        let mut pending: Vec<_> = program
            .functions
            .iter()
            .enumerate()
            .filter_map(|(id, f)| (f.boundary == Some(Boundary::Export)).then_some(id))
            .collect();
        let mut literals = Literals::default();
        let mut reachable = BTreeSet::new();
        let mut bodies = BTreeMap::new();
        let mut helpers = BTreeSet::new();
        let mut table_functions = BTreeSet::new();
        let mut callback_types = BTreeSet::new();
        let mut static_ids = BTreeSet::new();
        let inlining = lower::Inlining::analyze(&program.functions);
        while let Some(id) = pending.pop() {
            if !reachable.insert(id) {
                continue;
            }
            let f = &program.functions[id];
            if f.task.is_some() {
                return Err("direct-wasm does not support tasks".into());
            }
            if f.boundary != Some(Boundary::Import) {
                let body = Body::lower(
                    id,
                    program,
                    &inlining,
                    arch,
                    &mut literals,
                    runtime_checks,
                    kind == OutputKind::Object,
                )
                .map_err(|e| format!("{e} in {}", f.symbol))?;
                pending.extend(body.instructions.iter().filter_map(|i| match i {
                    I::Call(
                        target
                        @ (HEAP_ALLOC | HEAP_FREE | HEAP_RESIZE_IN_PLACE | FMA_F32 | FMA_F64),
                    ) => {
                        helpers.insert(*target);
                        None
                    }
                    I::Call(target) => Some(*target as usize),
                    _ => None,
                }));
                for reference in body.relocs.values() {
                    match *reference {
                        RelocRef::FuncPtr(target) => {
                            table_functions.insert(target);
                            pending.push(target);
                        }
                        RelocRef::Callback(ty) => {
                            callback_types.insert(ty);
                        }
                        RelocRef::Static(id) => {
                            static_ids.insert(id);
                        }
                        RelocRef::Literal(_) => {}
                    }
                }
                bodies.insert(id, body);
            }
        }
        Ok(Self {
            program,
            arch,
            literals,
            reachable,
            bodies,
            helpers,
            table_functions,
            callback_types,
            static_ids,
        })
    }
}

fn encode(
    lowered: LoweredProgram<'_>,
    table64: bool,
    mut options: Option<&mut zeo_build::LinkOptions>,
    maximum_memory_pages: Option<u64>,
) -> Result<Vec<u8>, String> {
    let LoweredProgram {
        program,
        arch,
        literals,
        reachable,
        mut bodies,
        mut helpers,
        table_functions,
        callback_types,
        static_ids,
    } = lowered;
    let mut object = options.is_some().then(object::Metadata::default);
    let mut ordered: Vec<_> = reachable.into_iter().collect();
    ordered.sort_by_key(|&id| program.functions[id].boundary != Some(Boundary::Import));
    let mut types = Signatures::default();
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
                                | Type::Bool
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
        let sret = lower::memory::by_address(arch, &program.types, f.result);
        let mut params = Vec::new();
        if sret {
            params.push(arch.ptr_val_type());
        }
        for (_, ty) in &f.parameters {
            params.extend(layout(arch, &program.types, *ty)?);
        }
        let sig = types.intern(
            params,
            if sret {
                None
            } else {
                layout(arch, &program.types, f.result)?
            },
        );
        if f.boundary == Some(Boundary::Import) {
            if maximum_memory_pages.is_some() {
                return Err("playground programs cannot import host functions".into());
            }
            imports.import("env", &f.symbol, EntityType::Function(sig));
            if let Some(options) = &mut options {
                options.host_imports.push(f.symbol.clone());
            }
        } else {
            funcs.function(sig);
            if f.boundary == Some(Boundary::Export) {
                if f.symbol == "memory" {
                    return Err("direct-wasm reserves the memory export".into());
                }
                exports.export(&f.symbol, ExportKind::Func, slot);
            }
        }
    }
    let mut helper_indices = BTreeMap::new();
    if helpers.contains(&FMA_F32) || helpers.contains(&FMA_F64) {
        helpers.insert(FMA_BITS);
    }
    let mut helper_bodies = BTreeMap::new();
    for &helper in &helpers {
        let slot = index(ordered.len() + helper_indices.len())?;
        let pointer = arch.ptr_val_type();
        let (name, params, result) = match helper {
            HEAP_ALLOC => ("zeo.heap.alloc", vec![pointer; 2], Some(pointer)),
            HEAP_RESIZE_IN_PLACE => (
                "zeo.heap.resize_in_place",
                vec![pointer; 2],
                Some(ValType::I32),
            ),
            HEAP_FREE => ("zeo.heap.free", vec![pointer], None),
            FMA_F32 => {
                helper_bodies.insert(helper, fma::wrapper(arch, true));
                ("zeo.fma.f32", vec![ValType::F32; 3], Some(ValType::F32))
            }
            FMA_F64 => {
                helper_bodies.insert(helper, fma::wrapper(arch, false));
                ("zeo.fma.f64", vec![ValType::F64; 3], Some(ValType::F64))
            }
            FMA_BITS => {
                helper_bodies.insert(helper, fma::bits(arch));
                (
                    "zeo.fma.bits",
                    fma::bits_signature(arch),
                    Some(ValType::I64),
                )
            }
            _ => unreachable!(),
        };
        funcs.function(types.intern(params, result));
        helper_indices.insert(helper, slot);
        if let Some(metadata) = &mut object {
            metadata.symbol(None, slot, name);
        }
    }
    let mut callbacks = BTreeMap::new();
    for key in callback_types {
        let crate::aggregate::Shape::Callback { parameters, result } = program.types.get(key)
        else {
            unreachable!("checked callback type")
        };
        let mut params = Vec::with_capacity(parameters.len());
        for &param in parameters {
            params.extend(layout(arch, &program.types, param)?);
        }
        callbacks.insert(
            key,
            types.intern(params, layout(arch, &program.types, *result)?),
        );
    }
    let types = types.section;
    let mut elements = ElementSection::new();
    let mut table_slots = BTreeMap::new();
    let mut tables = TableSection::new();
    if !table_functions.is_empty() || !callbacks.is_empty() {
        let functions = table_functions
            .iter()
            .map(|id| indices[id])
            .collect::<Vec<_>>();
        let table = TableType {
            element_type: RefType::FUNCREF,
            table64,
            minimum: functions.len() as u64 + u64::from(object.is_none()),
            maximum: None,
            shared: false,
        };
        if object.is_some() {
            imports.import("env", "__indirect_function_table", table);
        } else {
            tables.table(table);
        }
        if !functions.is_empty() {
            let base = if table64 {
                ConstExpr::i64_const(1)
            } else {
                ConstExpr::i32_const(1)
            };
            elements.active(None, &base, Elements::Functions(functions.into()));
        }
        for (slot, id) in table_functions.into_iter().enumerate() {
            table_slots.insert(id, index(slot + 1)?);
        }
    }

    let uses_stack = bodies.values().chain(helper_bodies.values()).any(|body| {
        body.instructions
            .iter()
            .any(|i| matches!(i, I::GlobalSet(0) | I::GlobalGet(0)))
    });
    let stack_global = wasm_encoder::GlobalType {
        val_type: arch.ptr_val_type(),
        mutable: true,
        shared: false,
    };
    let stack_symbol = index(ordered.len() + helper_indices.len())?;
    if uses_stack && let Some(metadata) = &mut object {
        metadata.stack();
        imports.import("env", "__stack_pointer", stack_global);
    }
    if uses_stack && let Some(options) = options {
        options.stack_first_bytes = Some(STACK_BYTES);
    }

    let has_head = helpers.contains(&HEAP_ALLOC);
    let mut static_data = statics::StaticData::new(arch, has_head);
    let static_locs = static_ids
        .into_iter()
        .map(|id| static_data.locate(arch, program, id).map(|loc| (id, loc)))
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let data_start = if object.is_some() {
        0
    } else if uses_stack {
        STACK_BYTES
    } else {
        DATA_START
    };
    let data_end = data_start
        .checked_add(index(literals.bytes.len())?)
        .ok_or("literal pool overflow")?;
    let state_address = if static_data.bytes.is_empty() {
        data_end
    } else {
        data_end
            .checked_next_multiple_of(static_data.align)
            .ok_or("static alignment overflow")?
    };
    let state_end = state_address
        .checked_add(index(static_data.bytes.len())?)
        .ok_or("static data overflow")?;
    let bss_address = if static_data.bss_len == 0 {
        state_end
    } else {
        state_end
            .checked_next_multiple_of(static_data.bss_align)
            .ok_or("static alignment overflow")?
    };
    let memory_end = bss_address
        .checked_add(static_data.bss_len)
        .ok_or("static data overflow")?;
    let pool_symbol = stack_symbol + u32::from(uses_stack);
    let state_symbol = pool_symbol + u32::from(!literals.bytes.is_empty());
    let bss_symbol = state_symbol + u32::from(!static_data.bytes.is_empty());

    let mut code = CodeSection::new();
    let bodies = ordered
        .into_iter()
        .filter_map(|id| bodies.remove(&id).map(Ok))
        .chain(
            helpers
                .into_iter()
                .map(|id| helper_bodies.remove(&id).ok_or(id)),
        );
    for body in bodies {
        match body {
            Ok(body) => {
                let mut function = wasm_encoder::Function::new_with_locals_types(body.locals);
                let mut relocations = Vec::new();
                for (position, instruction) in body.instructions.into_iter().enumerate() {
                    let address = match body.relocs.get(&position) {
                        Some(RelocRef::Static(id)) => {
                            let loc = static_locs[id];
                            let (base, symbol) = match loc.segment {
                                statics::Segment::Data => (state_address, state_symbol),
                                statics::Segment::Bss => (bss_address, bss_symbol),
                            };
                            Some((base, symbol, loc.offset))
                        }
                        Some(&RelocRef::Literal(offset)) => Some((data_start, pool_symbol, offset)),
                        Some(RelocRef::FuncPtr(id)) => {
                            if object.is_some() {
                                relocations.push(object::function_pointer(
                                    arch,
                                    &mut function,
                                    indices[id],
                                ));
                            } else {
                                function.instruction(&arch.ptr_const(table_slots[id]));
                            }
                            continue;
                        }
                        Some(RelocRef::Callback(ty)) => {
                            let type_index = callbacks[ty];
                            if arch == Arch::Wasm64 && !table64 {
                                function.instruction(&I::I32WrapI64);
                            }
                            if object.is_some() {
                                relocations.push(object::indirect_call(&mut function, type_index));
                            } else {
                                function.instruction(&I::CallIndirect {
                                    type_index,
                                    table_index: 0,
                                });
                            }
                            continue;
                        }
                        None => None,
                    };
                    if let Some((base, symbol, offset)) = address {
                        encode_address(
                            arch,
                            &mut function,
                            &mut relocations,
                            object.is_some(),
                            base,
                            symbol,
                            offset,
                        )?;
                        continue;
                    }
                    match instruction {
                        I::GlobalGet(0) | I::GlobalSet(0) if object.is_some() => {
                            relocations.push(object::stack_pointer(
                                &mut function,
                                matches!(instruction, I::GlobalSet(0)),
                                stack_symbol,
                            ));
                        }
                        I::Call(target) => {
                            if target == HEAP_ALLOC {
                                encode_address(
                                    arch,
                                    &mut function,
                                    &mut relocations,
                                    object.is_some(),
                                    state_address,
                                    state_symbol,
                                    0,
                                )?;
                            }
                            let target = helper_indices
                                .get(&target)
                                .copied()
                                .unwrap_or_else(|| indices[&(target as usize)]);
                            if object.is_some() {
                                relocations.push(object::call(&mut function, target));
                            } else {
                                function.instruction(&I::Call(target));
                            }
                        }
                        _ => {
                            function.instruction(&instruction);
                        }
                    }
                }
                code.function(&function);
                if let Some(object) = &mut object {
                    object.add_relocations(relocations, code.byte_len() - function.byte_len())?;
                }
            }
            Err(helper) => {
                code.function(&match helper {
                    HEAP_ALLOC => heap::alloc(arch),
                    HEAP_FREE => heap::free(arch),
                    HEAP_RESIZE_IN_PLACE => heap::resize_in_place(arch),
                    _ => unreachable!(),
                });
            }
        }
    }

    let memory = MemoryType {
        minimum: u64::from(memory_end).div_ceil(65536),
        maximum: maximum_memory_pages,
        memory64: arch == Arch::Wasm64,
        shared: false,
        page_size_log2: None,
    };
    if memory
        .maximum
        .is_some_and(|maximum| memory.minimum > maximum)
    {
        return Err("program exceeds the playground linear memory limit".into());
    }
    let initialized = [
        (
            ".rodata.zeo_literals",
            "zeo.literal_pool",
            1,
            data_start,
            literals.bytes.as_slice(),
        ),
        (
            ".data.zeo_state",
            "zeo.static_data",
            static_data.align,
            state_address,
            static_data.bytes.as_slice(),
        ),
    ];
    if object.is_some() {
        imports.import("env", "__linear_memory", EntityType::Memory(memory));
    }
    let mut module = Module::new();
    module.section(&types).section(&imports).section(&funcs);
    if let Some(object) = object {
        let mut segments = initialized
            .into_iter()
            .filter(|(_, _, _, _, bytes)| !bytes.is_empty())
            .map(|(name, symbol, align, address, bytes)| object::Segment {
                name,
                symbol,
                align,
                address,
                bytes: object::SegmentBytes::Initialized(bytes),
            })
            .collect::<Vec<_>>();
        if static_data.bss_len != 0 {
            segments.push(object::Segment {
                name: ".bss.zeo_bss",
                symbol: "zeo.bss_data",
                align: static_data.bss_align,
                address: bss_address,
                bytes: object::SegmentBytes::Zero(static_data.bss_len),
            });
        }
        return object.finish(arch, module, &elements, &code, &segments);
    }

    let mut memories = MemorySection::new();
    memories.memory(memory);
    exports.export("memory", ExportKind::Memory, 0);
    if !tables.is_empty() {
        module.section(&tables);
    }
    module.section(&memories);
    if uses_stack {
        let mut globals = wasm_encoder::GlobalSection::new();
        globals.global(stack_global, &arch.const_expr(STACK_BYTES));
        module.section(&globals);
    }
    module.section(&exports);
    if !elements.is_empty() {
        module.section(&elements);
    }
    module.section(&code);
    let mut data = DataSection::new();
    for (_, _, _, address, bytes) in initialized {
        if !bytes.is_empty() {
            data.active(0, &arch.const_expr(address), bytes.iter().copied());
        }
    }
    if !data.is_empty() {
        module.section(&data);
    }
    Ok(module.finish())
}

#[derive(Default)]
struct Signatures {
    section: TypeSection,
    indices: BTreeMap<(Vec<ValType>, Option<ValType>), u32>,
}

impl Signatures {
    fn intern(&mut self, params: Vec<ValType>, result: Option<ValType>) -> u32 {
        *self
            .indices
            .entry((params, result))
            .or_insert_with_key(|(params, result)| {
                let id = self.section.len();
                self.section.ty().function(params.iter().copied(), *result);
                id
            })
    }
}

fn encode_address(
    arch: Arch,
    function: &mut wasm_encoder::Function,
    relocations: &mut Vec<object::Relocation>,
    relocatable: bool,
    base: u32,
    symbol: u32,
    offset: u32,
) -> Result<(), String> {
    if relocatable {
        relocations.push(object::address(arch, function, symbol, offset)?);
    } else {
        function.instruction(
            &arch.ptr_const(
                base.checked_add(offset)
                    .ok_or("Wasm static address overflow")?,
            ),
        );
    }
    Ok(())
}

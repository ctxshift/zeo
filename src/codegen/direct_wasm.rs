//! Experimental freestanding backend for checked Zeo functions.
use crate::check::{Program, Type};
mod lower;
mod object;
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

fn layout(types: &crate::aggregate::Types, ty: Type) -> Result<Option<ValType>, String> {
    match ty {
        Type::Bool => Ok(Some(ValType::I32)),
        Type::Integer(i) if i.bits == 32 || (i.bits == 8 && !i.signed) => Ok(Some(ValType::I32)),
        Type::Void => Ok(None),
        _ if types.memory_kind(ty) == Some(crate::memory::Kind::Slice)
            || matches!(types.option_parts(ty), Some(Type::Integer(i)) if i.index && !i.signed && i.bits == 32) =>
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
#[derive(Default)]
struct Literals {
    bytes: Vec<u8>,
    offsets: BTreeMap<Vec<u8>, u32>,
}
impl Literals {
    fn address(&mut self, bytes: &[u8]) -> Result<u32, String> {
        if let Some(address) = self.offsets.get(bytes) {
            return Ok(*address);
        }
        let address = DATA_START
            .checked_add(index(self.bytes.len())?)
            .ok_or("wasm32 literal pool is too large")?;
        address
            .checked_add(index(bytes.len())?)
            .ok_or("wasm32 literal pool is too large")?;
        self.bytes.extend(bytes);
        self.offsets.insert(bytes.to_vec(), address);
        Ok(address)
    }
}

pub(crate) fn emit(program: &Program, runtime_checks: bool) -> Result<Vec<u8>, String> {
    encode(program, runtime_checks, None)
}

pub(crate) fn emit_object(program: &Program, runtime_checks: bool) -> Result<Vec<u8>, String> {
    encode(program, runtime_checks, Some(object::Metadata::default()))
}

fn encode(
    program: &Program,
    runtime_checks: bool,
    mut object: Option<object::Metadata>,
) -> Result<Vec<u8>, String> {
    let mut pending: Vec<_> = program
        .functions
        .iter()
        .enumerate()
        .filter_map(|(id, f)| (f.boundary == Some(Boundary::Export)).then_some(id))
        .collect();
    let mut literals = Literals::default();
    let mut reachable = BTreeSet::new();
    let mut bodies = BTreeMap::new();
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
                I::Call(target) => Some(*target as usize),
                _ => None,
            }));
            bodies.insert(id, body);
        }
    }
    let mut ordered: Vec<_> = reachable.into_iter().collect();
    if object.is_some() && !literals.offsets.is_empty() {
        return Err("direct-wasm mixed linking does not yet support Zeo byte literals".into());
    }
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
                    !matches!(
                        ty,
                        Type::Void
                            | Type::Integer(crate::arithmetic::integer::Integer { bits: 32, .. })
                    )
                })
        {
            return Err(format!(
                "direct-wasm supports only 32-bit integer or void boundary signatures ({})",
                f.symbol
            ));
        }
        let mut params = Vec::new();
        for (_, ty) in &f.parameters {
            params.extend(layout(&program.types, *ty)?);
        }
        types
            .ty()
            .function(params, layout(&program.types, f.result)?);
        if f.boundary == Some(Boundary::Import) {
            imports.import("env", &f.symbol, EntityType::Function(slot));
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
    let mut code = CodeSection::new();
    for id in ordered {
        if let Some(body) = bodies.remove(&id) {
            let mut function = wasm_encoder::Function::new_with_locals_types(body.locals);
            let mut calls = Vec::new();
            for mut instruction in body.instructions {
                if let I::Call(target) = &mut instruction {
                    *target = indices[&(*target as usize)];
                    if object.is_some() {
                        calls.push(object::call(&mut function, *target));
                        continue;
                    }
                }
                function.instruction(&instruction);
            }
            code.function(&function);
            if let Some(object) = &mut object {
                object.add_calls(calls, code.byte_len() - function.byte_len())?;
            }
        }
    }
    let memory = MemoryType {
        minimum: (u64::from(DATA_START) + u64::from(index(literals.bytes.len())?)).div_ceil(65536),
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    };
    if let Some(object) = object {
        imports.import("env", "__linear_memory", EntityType::Memory(memory));
        return object.finish(&types, &imports, &funcs, &code);
    }
    let mut memories = MemorySection::new();
    memories.memory(memory);
    exports.export("memory", ExportKind::Memory, 0);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&funcs)
        .section(&memories)
        .section(&exports)
        .section(&code);
    if !literals.bytes.is_empty() {
        let mut data = DataSection::new();
        data.active(
            0,
            &ConstExpr::i32_const(DATA_START.cast_signed()),
            literals.bytes,
        );
        module.section(&data);
    }
    Ok(module.finish())
}

//! Experimental freestanding backend for checked Zeo functions.
use crate::check::{Expression, ExpressionKind as E, Function, Program, Statement, Type};
use crate::config::{ArtifactKind, Platform};
use crate::syntax::Boundary;
use std::collections::{BTreeMap, BTreeSet};
use wasm_encoder::{
    CodeSection, EntityType, ExportKind, ExportSection, FunctionSection, ImportSection,
    Instruction as I, MemorySection, MemoryType, Module, TypeSection, ValType,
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

fn layout(ty: Type) -> Result<Vec<ValType>, String> {
    match ty {
        Type::Integer(i) if i.bits == 32 => Ok(vec![ValType::I32]),
        Type::Void => Ok(vec![]),
        _ => Err(format!("direct-wasm does not support type {}", ty.name())),
    }
}

struct Body {
    locals: BTreeMap<usize, u32>,
    instructions: Vec<I<'static>>,
}

impl Body {
    fn lower(function: &Function) -> Result<Self, String> {
        let mut body = Self {
            locals: BTreeMap::new(),
            instructions: Vec::new(),
        };
        for (i, (id, _)) in function.parameters.iter().enumerate() {
            body.locals.insert(*id, index(i)?);
        }
        body.statements(&function.body)?;
        if function.result != Type::Void {
            body.instructions.push(I::Unreachable);
        }
        body.instructions.push(I::End);
        Ok(body)
    }

    fn statements(&mut self, statements: &[Statement]) -> Result<(), String> {
        for stmt in statements {
            match stmt {
                Statement::Block(stmts) => self.statements(stmts)?,
                Statement::Return {
                    value,
                    cleanup,
                    tail: false,
                } if cleanup.normal.is_empty() && cleanup.error.is_empty() => {
                    if let Some(expr) = value {
                        self.expr(expr)?;
                    }
                    self.instructions.push(I::Return);
                }
                Statement::Expression(expr) if expr.ty == Type::Void => self.expr(expr)?,
                _ => return Err("direct-wasm does not support this statement or cleanup".into()),
            }
        }
        Ok(())
    }

    fn expr(&mut self, expr: &Expression) -> Result<(), String> {
        layout(expr.ty)?;
        match &expr.kind {
            E::Local(id) => self.instructions.push(I::LocalGet(self.locals[id])),
            E::Integer(n) => self.instructions.push(I::I32Const(
                n.parse::<i32>()
                    .or_else(|_| n.parse::<u32>().map(u32::cast_signed))
                    .map_err(|_| "unsupported wasm32 literal")?,
            )),
            E::Call(id, args) => {
                for arg in args {
                    self.expr(arg)?;
                }
                self.instructions.push(I::Call(index(*id)?));
            }
            E::Void => {}
            _ => return Err("direct-wasm does not support this expression".into()),
        }
        Ok(())
    }
}

pub(crate) fn emit(program: &Program) -> Result<Vec<u8>, String> {
    let mut pending: Vec<_> = program
        .functions
        .iter()
        .enumerate()
        .filter_map(|(id, f)| (f.boundary == Some(Boundary::Export)).then_some(id))
        .collect();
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
            let body = Body::lower(f).map_err(|e| format!("{e} in {}", f.symbol))?;
            pending.extend(body.instructions.iter().filter_map(|i| match i {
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
        let mut params = Vec::new();
        for (_, ty) in &f.parameters {
            params.extend(layout(*ty)?);
        }
        types.ty().function(params, layout(f.result)?);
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
            let mut function = wasm_encoder::Function::new([]);
            for mut instruction in body.instructions {
                if let I::Call(target) = &mut instruction {
                    *target = indices[&(*target as usize)];
                }
                function.instruction(&instruction);
            }
            code.function(&function);
        }
    }
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 1,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    exports.export("memory", ExportKind::Memory, 0);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&funcs)
        .section(&memories)
        .section(&exports)
        .section(&code);
    Ok(module.finish())
}

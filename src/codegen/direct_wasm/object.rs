//! Wasm tool-conventions linking metadata for scalar Zeo objects.
use super::index;
use crate::syntax::Boundary;
use wasm_encoder::{
    CodeSection, ConstExpr, CustomSection, DataSection, DataSymbolDefinition, Encode, Function,
    FunctionSection, ImportSection, Instruction, Module, SymbolTable, TypeSection,
};

pub(super) struct Relocation {
    offset: usize,
    symbol: u32,
    kind: RelocKind,
}

enum RelocKind {
    Call,
    Data(i32),
    Global,
}

#[derive(Default)]
pub(super) struct Metadata {
    symbols: SymbolTable,
    // Offsets into code entries, excluding the section's function-count field.
    relocations: Vec<Relocation>,
}

// R_WASM_FUNCTION_INDEX_LEB requires a five-byte immediate so the linker can
// replace the function index in place even when its encoded width changes.
pub(super) fn call(function: &mut Function, index: u32) -> Relocation {
    function.raw([0x10]);
    let offset = function.byte_len();
    let mut value = index;
    let mut bytes = [0; 5];
    for byte in &mut bytes[..4] {
        *byte = (value & 0x7f) as u8 | 0x80;
        value >>= 7;
    }
    bytes[4] = value.to_le_bytes()[0];
    function.raw(bytes);
    Relocation {
        offset,
        symbol: index,
        kind: RelocKind::Call,
    }
}

pub(super) fn stack_pointer(function: &mut Function, write: bool, symbol: u32) -> Relocation {
    function.raw([if write { 0x24 } else { 0x23 }]); // global.set/get
    let offset = function.byte_len();
    function.raw([0x80, 0x80, 0x80, 0x80, 0]);
    Relocation {
        offset,
        symbol,
        kind: RelocKind::Global,
    }
}

pub(super) fn literal_slice(
    function: &mut Function,
    pool_symbol: u32,
    addend: u32,
    length: u32,
) -> Result<Relocation, String> {
    let relocation = address(function, pool_symbol, addend)?;
    function.instruction(&Instruction::I64ExtendI32U);
    function.instruction(&Instruction::I64Const(i64::from(length) << 32));
    function.instruction(&Instruction::I64Or);
    Ok(relocation)
}

pub(super) fn address(
    function: &mut Function,
    pool_symbol: u32,
    addend: u32,
) -> Result<Relocation, String> {
    function.raw([0x41]); // i32.const
    let offset = function.byte_len();
    function.raw([0x80, 0x80, 0x80, 0x80, 0]);
    Ok(Relocation {
        offset,
        symbol: pool_symbol,
        kind: RelocKind::Data(
            i32::try_from(addend).map_err(|_| "literal offset exceeds wasm32 relocation addend")?,
        ),
    })
}

impl Metadata {
    pub fn stack(&mut self) {
        self.symbols
            .global(SymbolTable::WASM_SYM_UNDEFINED, 0, None);
    }
    pub fn symbol(&mut self, boundary: Option<Boundary>, slot: u32, name: &str) {
        // Maintain exactly one symbol per function, in function-index order.
        // A call's input function index is consequently also its symbol index.
        let (flags, name) = match boundary {
            Some(Boundary::Import) => (SymbolTable::WASM_SYM_UNDEFINED, None),
            Some(Boundary::Export) => (SymbolTable::WASM_SYM_EXPORTED, Some(name)),
            None => (SymbolTable::WASM_SYM_BINDING_LOCAL, Some(name)),
        };
        self.symbols.function(flags, slot, name);
    }

    pub fn add_relocations(
        &mut self,
        relocations: Vec<Relocation>,
        body_start: usize,
    ) -> Result<(), String> {
        for mut relocation in relocations {
            relocation.offset = body_start
                .checked_add(relocation.offset)
                .ok_or("wasm32 code section is too large")?;
            self.relocations.push(relocation);
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        types: &TypeSection,
        imports: &ImportSection,
        functions: &FunctionSection,
        code: &CodeSection,
        pool: Option<&[u8]>,
        state: &[u8],
    ) -> Result<Vec<u8>, String> {
        let mut module = Module::new();
        module.section(types).section(imports).section(functions);
        // reloc.CODE references the zero-based section ordinal, not its Wasm section ID.
        let code_section_ordinal = 3u32;
        module.section(code);
        let mut linking = vec![2]; // Wasm linking metadata version
        let mut data = DataSection::new();
        if let Some(pool) = pool {
            data.active(0, &ConstExpr::i32_const(0), pool.iter().copied());

            self.symbols.data(
                SymbolTable::WASM_SYM_BINDING_LOCAL,
                "zeo.literal_pool",
                Some(DataSymbolDefinition {
                    index: 0,
                    offset: 0,
                    size: index(pool.len())?,
                }),
            );
        }
        if !state.is_empty() {
            let segment = data.len();
            data.active(0, &ConstExpr::i32_const(0), state.iter().copied());
            self.symbols.data(
                SymbolTable::WASM_SYM_BINDING_LOCAL,
                "zeo.static_data",
                Some(DataSymbolDefinition {
                    index: segment,
                    offset: 0,
                    size: index(state.len())?,
                }),
            );
        }
        if !data.is_empty() {
            module.section(&data);
        }
        self.symbols.encode(&mut linking);
        if !data.is_empty() {
            let mut segments = Vec::new();
            data.len().encode(&mut segments);
            if pool.is_some() {
                ".rodata.zeo_literals".encode(&mut segments);
                segments.extend([0, 0]);
            }
            if !state.is_empty() {
                ".data.zeo_state".encode(&mut segments);
                segments.extend([3, 0]);
            }
            linking.push(5); // WASM_SEGMENT_INFO
            segments.encode(&mut linking);
        }
        module.section(&CustomSection {
            name: "linking".into(),
            data: linking.into(),
        });
        if !self.relocations.is_empty() {
            let mut count = Vec::new();
            code.len().encode(&mut count);
            let prefix = index(count.len())?;
            let mut bytes = Vec::new();
            code_section_ordinal.encode(&mut bytes);
            index(self.relocations.len())?.encode(&mut bytes);
            for relocation in self.relocations {
                bytes.push(match relocation.kind {
                    RelocKind::Call => 0,    // R_WASM_FUNCTION_INDEX_LEB
                    RelocKind::Data(_) => 4, // R_WASM_MEMORY_ADDR_SLEB
                    RelocKind::Global => 7,  // R_WASM_GLOBAL_INDEX_LEB
                });
                index(relocation.offset)?
                    .checked_add(prefix)
                    .ok_or("wasm32 code section is too large")?
                    .encode(&mut bytes);
                relocation.symbol.encode(&mut bytes);
                if let RelocKind::Data(addend) = relocation.kind {
                    addend.encode(&mut bytes);
                }
            }
            module.section(&CustomSection {
                name: "reloc.CODE".into(),
                data: bytes.into(),
            });
        }
        Ok(module.finish())
    }
}

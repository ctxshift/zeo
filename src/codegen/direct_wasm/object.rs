//! Wasm tool-conventions linking metadata for scalar Zeo objects.
use super::index;
use crate::syntax::Boundary;
use wasm_encoder::{
    CodeSection, CustomSection, Encode, Function, FunctionSection, ImportSection, LinkingSection,
    Module, SymbolTable, TypeSection,
};

#[derive(Default)]
pub(super) struct Metadata {
    symbols: SymbolTable,
    // Offsets into code entries, excluding the section's function-count field.
    calls: Vec<(u32, u32)>,
}

// R_WASM_FUNCTION_INDEX_LEB requires a five-byte immediate so the linker can
// replace the function index in place even when its encoded width changes.
pub(super) fn call(function: &mut Function, index: u32) -> (usize, u32) {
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
    (offset, index)
}

impl Metadata {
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

    pub fn add_calls(&mut self, calls: Vec<(usize, u32)>, body_start: usize) -> Result<(), String> {
        for (offset, symbol) in calls {
            self.calls.push((index(body_start + offset)?, symbol));
        }
        Ok(())
    }

    pub fn finish(
        self,
        types: &TypeSection,
        imports: &ImportSection,
        functions: &FunctionSection,
        code: &CodeSection,
    ) -> Result<Vec<u8>, String> {
        let mut module = Module::new();
        module.section(types).section(imports).section(functions);
        // reloc.CODE references the zero-based section ordinal, not its Wasm section ID.
        let code_section_ordinal = 3u32;
        module.section(code);
        module.section(LinkingSection::new().symbol_table(&self.symbols));
        if !self.calls.is_empty() {
            let mut count = Vec::new();
            code.len().encode(&mut count);
            let prefix = index(count.len())?;
            let mut bytes = Vec::new();
            code_section_ordinal.encode(&mut bytes);
            index(self.calls.len())?.encode(&mut bytes);
            for (offset, symbol) in self.calls {
                bytes.push(0); // R_WASM_FUNCTION_INDEX_LEB
                offset
                    .checked_add(prefix)
                    .ok_or("wasm32 code section is too large")?
                    .encode(&mut bytes);
                symbol.encode(&mut bytes);
            }
            module.section(&CustomSection {
                name: "reloc.CODE".into(),
                data: bytes.into(),
            });
        }
        Ok(module.finish())
    }
}

//! WebAssembly tool-conventions linking metadata.
use super::{Arch, index};
use crate::syntax::Boundary;
use wasm_encoder::{
    CodeSection, CustomSection, DataCountSection, DataSection, DataSymbolDefinition,
    ElementSection, Encode, Function, Module, SymbolTable,
};

pub(super) struct Relocation {
    offset: usize,
    symbol: u32,
    kind: RelocKind,
}

#[derive(Clone, Copy)]
enum RelocKind {
    Call,
    FuncPtr32,
    Data32(i32),
    Type,
    Global,
    Data64(i64),
    FuncPtr64,
}

#[derive(Default)]
pub(super) struct Metadata {
    symbols: SymbolTable,
    // Offsets into code entries, excluding the section's function-count field.
    relocations: Vec<Relocation>,
}

pub(super) enum SegmentBytes<'a> {
    Initialized(&'a [u8]),
    Zero(u32),
}

pub(super) struct Segment<'a> {
    pub name: &'static str,
    pub symbol: &'static str,
    pub align: u32,
    pub address: u32,
    pub bytes: SegmentBytes<'a>,
}

fn padded(function: &mut Function, opcode: u8, mut value: u32, width: u8) -> usize {
    function.raw([opcode]);
    let offset = function.byte_len();
    for _ in 1..width {
        function.raw([(value.to_le_bytes()[0] & 0x7f) | 0x80]);
        value >>= 7;
    }
    function.raw([value.to_le_bytes()[0]]);
    offset
}

pub(super) fn call(function: &mut Function, index: u32) -> Relocation {
    let offset = padded(function, 0x10, index, 5);
    Relocation {
        offset,
        symbol: index,
        kind: RelocKind::Call,
    }
}

pub(super) fn indirect_call(function: &mut Function, type_index: u32) -> Relocation {
    let offset = padded(function, 0x11, type_index, 5);
    function.raw([0]); // table index
    Relocation {
        offset,
        symbol: type_index,
        kind: RelocKind::Type,
    }
}

pub(super) fn stack_pointer(function: &mut Function, write: bool, symbol: u32) -> Relocation {
    let offset = padded(function, if write { 0x24 } else { 0x23 }, 0, 5);
    Relocation {
        offset,
        symbol,
        kind: RelocKind::Global,
    }
}

fn pointer_immediate(arch: Arch, function: &mut Function) -> usize {
    match arch {
        Arch::Wasm32 => padded(function, 0x41, 0, 5),
        Arch::Wasm64 => padded(function, 0x42, 0, 10),
    }
}

pub(super) fn function_pointer(arch: Arch, function: &mut Function, symbol: u32) -> Relocation {
    let offset = pointer_immediate(arch, function);
    let kind = match arch {
        Arch::Wasm32 => RelocKind::FuncPtr32,
        Arch::Wasm64 => RelocKind::FuncPtr64,
    };
    Relocation {
        offset,
        symbol,
        kind,
    }
}

pub(super) fn address(
    arch: Arch,
    function: &mut Function,
    symbol: u32,
    addend: u32,
) -> Result<Relocation, String> {
    let kind = match arch {
        Arch::Wasm32 => RelocKind::Data32(
            i32::try_from(addend).map_err(|_| "data offset exceeds wasm32 relocation addend")?,
        ),
        Arch::Wasm64 => RelocKind::Data64(i64::from(addend)),
    };
    let offset = pointer_immediate(arch, function);
    Ok(Relocation {
        offset,
        symbol,
        kind,
    })
}

impl Metadata {
    pub fn stack(&mut self) {
        self.symbols
            .global(SymbolTable::WASM_SYM_UNDEFINED, 0, None);
    }

    pub fn symbol(&mut self, boundary: Option<Boundary>, slot: u32, name: &str) {
        // Function symbols come first, in function-index order.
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
                .ok_or("Wasm code section is too large")?;
            self.relocations.push(relocation);
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        arch: Arch,
        mut module: Module,
        elements: &ElementSection,
        code: &CodeSection,
        segments: &[Segment<'_>],
    ) -> Result<Vec<u8>, String> {
        let has_elem = !elements.is_empty();
        let has_datacount = !segments.is_empty();
        if has_elem {
            module.section(elements);
        }
        if has_datacount {
            module.section(&DataCountSection {
                count: index(segments.len())?,
            });
        }
        let code_section_ordinal = 3 + u32::from(has_elem) + u32::from(has_datacount);
        module.section(code);

        let mut data = DataSection::new();
        let mut segment_info = Vec::new();
        index(segments.len())?.encode(&mut segment_info);
        for segment in segments {
            let id = data.len();
            let address = arch.const_expr(segment.address);
            let size = match segment.bytes {
                SegmentBytes::Initialized(bytes) => {
                    data.active(0, &address, bytes.iter().copied());
                    index(bytes.len())?
                }
                SegmentBytes::Zero(size) => {
                    // WebAssembly linking v2 has no SHT_NOBITS segment form: objects materialize
                    // the .bss.* byte length here (like LLVM), and wasm-ld strips it to O(1)
                    // when memory is defined or bulk-memory is enabled.
                    data.active(0, &address, std::iter::repeat_n(0, size as usize));
                    size
                }
            };
            self.symbols.data(
                SymbolTable::WASM_SYM_BINDING_LOCAL,
                segment.symbol,
                Some(DataSymbolDefinition {
                    index: id,
                    offset: 0,
                    size,
                }),
            );
            segment.name.encode(&mut segment_info);
            segment.align.trailing_zeros().encode(&mut segment_info);
            segment_info.push(0); // segment flags
        }

        let mut linking = vec![2]; // linking metadata version
        self.symbols.encode(&mut linking);
        if !data.is_empty() {
            module.section(&data);
            linking.push(5); // WASM_SEGMENT_INFO
            segment_info.encode(&mut linking);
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
                let kind = match relocation.kind {
                    RelocKind::Call => 0,
                    RelocKind::FuncPtr32 => 1,
                    RelocKind::Data32(_) => 4,
                    RelocKind::Type => 6,
                    RelocKind::Global => 7,
                    RelocKind::Data64(_) => 15,
                    RelocKind::FuncPtr64 => 18,
                };
                bytes.push(kind);
                index(relocation.offset)?
                    .checked_add(prefix)
                    .ok_or("Wasm code section is too large")?
                    .encode(&mut bytes);
                relocation.symbol.encode(&mut bytes);
                match relocation.kind {
                    RelocKind::Data32(addend) => addend.encode(&mut bytes),
                    RelocKind::Data64(addend) => addend.encode(&mut bytes),
                    _ => {}
                }
            }
            module.section(&CustomSection {
                name: "reloc.CODE".into(),
                data: bytes.into(),
            });
        }
        let mut features = vec!["atomics", "bulk-memory", "mutable-globals", "sign-ext"];
        if arch == Arch::Wasm64 {
            features.push("memory64");
        }
        let mut bytes = Vec::new();
        index(features.len())?.encode(&mut bytes);
        for feature in features {
            bytes.push(b'+');
            feature.encode(&mut bytes);
        }
        module.section(&CustomSection {
            name: "target_features".into(),
            data: bytes.into(),
        });
        Ok(module.finish())
    }
}

//! Initial bytes and offsets for the writable data segment. The first word is
//! reserved for allocator state when the module allocates heap storage.
use super::{Program, Type, index};
use crate::check::{ExpressionKind, Statement};
use std::collections::BTreeMap;

pub(super) struct StaticData {
    pub bytes: Vec<u8>,
    offsets: BTreeMap<usize, u32>,
}

impl StaticData {
    pub fn new(heap: bool) -> Self {
        Self {
            bytes: vec![0; if heap { 4 } else { 0 }],
            offsets: BTreeMap::new(),
        }
    }

    pub fn offset(&mut self, program: &Program, id: usize) -> Result<u32, String> {
        if let Some(offset) = self.offsets.get(&id) {
            return Ok(*offset);
        }
        let item = &program.statics[id];
        let [
            Statement::Return {
                value: Some(init), ..
            },
        ] = program.functions[item.initializer].body.as_slice()
        else {
            return Err(format!(
                "unsupported direct-wasm initializer for {}",
                item.name
            ));
        };
        let (bits, size) = match (&init.kind, item.ty) {
            (ExpressionKind::Bool(b), Type::Bool) => (u64::from(*b), 1),
            (ExpressionKind::PointerSentinel(address), _)
                if program.types.memory_kind(item.ty) == Some(crate::memory::Kind::RawPointer) =>
            {
                (*address, 4)
            }
            (ExpressionKind::Integer(s), Type::Integer(n))
                if matches!(n.bits, 8 | 16 | 32 | 64) =>
            {
                let bits = s
                    .parse::<u64>()
                    .or_else(|_| s.parse::<i64>().map(i64::cast_unsigned))
                    .map_err(|_| format!("invalid static integer in {}", item.name))?;
                (bits, usize::from(n.bits / 8))
            }
            _ => {
                return Err(format!(
                    "unsupported direct-wasm static initializer for {}",
                    item.name
                ));
            }
        };
        let offset = self
            .bytes
            .len()
            .checked_next_multiple_of(size)
            .ok_or("wasm32 static offset overflow")?;
        let offset32 = index(offset)?;
        self.bytes.resize(offset, 0);
        self.bytes.extend_from_slice(&bits.to_le_bytes()[..size]);
        self.offsets.insert(id, offset32);
        Ok(offset32)
    }
}

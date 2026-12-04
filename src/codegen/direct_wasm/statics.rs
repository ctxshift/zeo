//! Allocate referenced global initializers in writable data or zero-fill storage.
use super::lower::memory::{field_offset, storage_layout, variant_payload_offset};
use super::{Arch, Program, index};
use crate::aggregate::Shape;
use crate::check::{Expression, ExpressionKind as E, Statement, Type};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) enum Segment {
    Data,
    Bss,
}

#[derive(Clone, Copy)]
pub(super) struct StaticLoc {
    pub segment: Segment,
    pub offset: u32,
}

pub(super) struct StaticData {
    pub bytes: Vec<u8>,
    pub bss_len: u32,
    pub align: u32,
    pub bss_align: u32,
    offsets: BTreeMap<usize, StaticLoc>,
}

impl StaticData {
    pub fn new(arch: Arch, heap: bool) -> Self {
        Self {
            bytes: vec![0; if heap { arch.ptr_bytes() as usize } else { 0 }],
            bss_len: 0,
            align: 16,
            bss_align: 16,
            offsets: BTreeMap::new(),
        }
    }

    pub fn locate(
        &mut self,
        arch: Arch,
        program: &Program,
        id: usize,
    ) -> Result<StaticLoc, String> {
        if let Some(&loc) = self.offsets.get(&id) {
            return Ok(loc);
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
        let layout = storage_layout(arch, &program.types, item.ty)?;
        let align = u32::try_from(layout.align).map_err(|_| "static alignment overflow")?;
        let size = u32::try_from(layout.size).map_err(|_| "static size overflow")?;
        let zero = is_all_zero(init);
        let base = if zero {
            self.bss_len
        } else {
            index(self.bytes.len())?
        };
        let offset = base
            .checked_next_multiple_of(align)
            .ok_or("static alignment overflow")?;
        let end = offset.checked_add(size).ok_or("static size overflow")?;
        let segment = if zero {
            self.bss_len = end;
            self.bss_align = self.bss_align.max(align);
            Segment::Bss
        } else {
            self.align = self.align.max(align);
            self.bytes.resize(end as usize, 0);
            initialize(
                arch,
                program,
                init,
                &mut self.bytes[offset as usize..end as usize],
            )
            .map_err(|e| format!("{e} in static {}", item.name))?;
            Segment::Data
        };
        let loc = StaticLoc { segment, offset };
        self.offsets.insert(id, loc);
        Ok(loc)
    }
}

fn is_all_zero(expr: &Expression) -> bool {
    match &expr.kind {
        E::Bool(false) | E::Float(0) | E::PointerSentinel(0) => true,
        E::Integer(value) => value == "0",
        E::Interior(_, args) => is_all_zero(&args[0]),
        E::Aggregate(fields) => fields.iter().all(|(_, value)| is_all_zero(value)),
        E::Repeat(value, count) => *count == 0 || is_all_zero(value),
        E::Variant(tag, value) => *tag == 0 && value.as_deref().is_none_or(is_all_zero),
        _ => false,
    }
}

fn initialize(
    arch: Arch,
    program: &Program,
    expr: &Expression,
    bytes: &mut [u8],
) -> Result<(), String> {
    if is_all_zero(expr) {
        return Ok(());
    }
    let types = &program.types;
    let (bits, size) = match (&expr.kind, expr.ty) {
        (E::Bool(value), _) => (u64::from(*value), 1),
        (E::Float(bits), Type::Float(format)) => (*bits, usize::from(format.bits() / 8)),
        (E::PointerSentinel(bits), _) => (*bits, arch.ptr_bytes() as usize),
        (E::Integer(value), Type::Integer(integer)) => (
            value
                .parse::<u64>()
                .or_else(|_| value.parse::<i64>().map(i64::cast_unsigned))
                .map_err(|_| "invalid direct-wasm static integer")?,
            usize::from(integer.bits / 8),
        ),
        (E::Interior(_, args), _) => return initialize(arch, program, &args[0], bytes),
        (E::Aggregate(fields), Type::Aggregate(key)) => {
            for (field, value) in fields {
                let offset = if let Shape::Array { element, .. } = types.get(key) {
                    let stride = storage_layout(arch, types, *element)?.size;
                    stride
                        .checked_mul(*field as u64)
                        .ok_or("static array offset overflow")?
                } else {
                    field_offset(arch, types, expr.ty, *field)?
                };
                initialize(
                    arch,
                    program,
                    value,
                    &mut bytes[usize::try_from(offset).map_err(|_| "static offset overflow")?..],
                )?;
            }
            return Ok(());
        }
        (E::Repeat(value, count), _) => {
            let stride = usize::try_from(storage_layout(arch, types, value.ty)?.size)
                .map_err(|_| "static array stride overflow")?;
            let (first, rest) = bytes.split_at_mut(stride);
            initialize(arch, program, value, first)?;
            for slot in rest.chunks_exact_mut(stride).take(count - 1) {
                slot.copy_from_slice(first);
            }
            return Ok(());
        }
        (E::Variant(tag, value), _) => {
            bytes[..4].copy_from_slice(&index(*tag)?.to_le_bytes());
            if let Some(value) = value {
                let offset = variant_payload_offset(arch, types, expr.ty)?;
                initialize(
                    arch,
                    program,
                    value,
                    &mut bytes[usize::try_from(offset).map_err(|_| "static offset overflow")?..],
                )?;
            }
            return Ok(());
        }
        _ => return Err("unsupported direct-wasm static initializer".into()),
    };
    bytes[..size].copy_from_slice(&bits.to_le_bytes()[..size]);
    Ok(())
}

//! Freestanding Wasm C ABI storage for addressable places, including nested records and arrays.
use super::{
    Arch, E, Expression, I, Lowerer, Mem, MemArg, RelocRef, Type, Types, ValType, index, visit,
};
use crate::aggregate::Shape;
use crate::memory::Kind;
use crate::memory::objects::Kind as ObjectKind;
use wasm_encoder::BlockType;

#[derive(Clone, Copy)]
pub(crate) struct StorageLayout {
    pub size: u64,
    pub align: u64,
}

// Word indices in the C vector descriptor.
pub(super) mod vector {
    pub const DATA: u64 = 0;
    pub const CAPACITY: u64 = 1;
    pub const LENGTH: u64 = 2;
    pub const HEAP: u64 = 3;
}

pub(super) fn layout_size(arch: Arch, size: u64) -> Result<u64, String> {
    if arch == Arch::Wasm32 && size > u64::from(u32::MAX) {
        return Err("direct-wasm layout exceeds wasm32 address space".into());
    }
    Ok(size)
}

fn aligned(arch: Arch, size: u64, align: u64) -> Result<u64, String> {
    layout_size(
        arch,
        size.checked_next_multiple_of(align)
            .ok_or("direct-wasm layout alignment overflow")?,
    )
}

fn fields_layout(
    arch: Arch,
    types: &Types,
    fields: impl Iterator<Item = Type>,
    stop: Option<usize>,
    packed: bool,
    alignment: u64,
) -> Result<StorageLayout, String> {
    let mut size = 0u64;
    let mut align = alignment;
    for (i, ty) in fields.enumerate() {
        let field = storage_layout(arch, types, ty)?;
        let field_align = if packed { 1 } else { field.align };
        align = align.max(field_align);
        size = aligned(arch, size, field_align)?;
        if Some(i) == stop {
            return Ok(StorageLayout { size, align });
        }
        size = size
            .checked_add(field.size)
            .ok_or("direct-wasm record size overflow")?;
    }
    if stop.is_some() {
        return Err("invalid direct-wasm field index".into());
    }
    Ok(StorageLayout {
        size: aligned(arch, size.max(1), align)?,
        align,
    })
}

fn fields(
    arch: Arch,
    types: &Types,
    ty: Type,
    stop: Option<usize>,
) -> Result<StorageLayout, String> {
    let Type::Aggregate(key) = ty else {
        return Err("expected a record or tuple".into());
    };
    let def = types
        .definitions
        .iter()
        .find(|d| d.key == key)
        .expect("checked type");
    match &def.shape {
        Shape::Record { fields, .. } => {
            let repr = def.representation;
            let packed = repr.is_some_and(|r| r.packed);
            let alignment = repr.and_then(|r| r.alignment).unwrap_or(1) as u64;
            fields_layout(
                arch,
                types,
                fields.iter().map(|f| f.ty),
                stop,
                packed,
                alignment,
            )
        }
        Shape::Tuple(fields) => fields_layout(arch, types, fields.iter().copied(), stop, false, 1),
        _ => Err("expected a record or tuple".into()),
    }
}

pub(in crate::codegen::direct_wasm) fn field_offset(
    arch: Arch,
    types: &Types,
    ty: Type,
    field: usize,
) -> Result<u64, String> {
    Ok(fields(arch, types, ty, Some(field))?.size)
}

// The C representation starts with a u32 tag, followed by the aligned union.
pub(in crate::codegen::direct_wasm) fn variant_payload_offset(
    arch: Arch,
    types: &Types,
    ty: Type,
) -> Result<u64, String> {
    aligned(arch, 4, storage_layout(arch, types, ty)?.align)
}

pub(crate) fn pointer(types: &Types, ty: Type) -> bool {
    matches!(ty, Type::Aggregate(key) if matches!(types.get(key), Shape::Callback { .. }))
        || types.raw_ptr_element(ty).is_some()
        || types.reference_parts(ty).is_some()
        || matches!(
            types.memory_kind(ty),
            Some(Kind::RawPointer | Kind::SendRawPtr)
        )
}

// OwnerStorage<T> has a one-byte occupied flag followed by an aligned union.
pub(super) fn slot_payload_offset(arch: Arch, types: &Types, element: Type) -> Result<u64, String> {
    Ok(storage_layout(arch, types, element)?.align)
}

pub(in crate::codegen::direct_wasm) fn is_slice_like(types: &Types, ty: Type) -> bool {
    types.slice_parts(ty).is_some() || types.memory_kind(ty) == Some(Kind::Text)
}

pub(in crate::codegen::direct_wasm) fn is_spin_guard(types: &Types, ty: Type) -> bool {
    matches!(types.sync_kind(ty), Some(crate::sync::Kind::SpinGuard(_)))
}

pub(in crate::codegen::direct_wasm) fn spinlock_value_offset(
    arch: Arch,
    types: &Types,
    inner: Type,
) -> Result<u64, String> {
    let state_ty = Type::Integer(crate::arithmetic::integer::Integer {
        signed: false,
        bits: 32,
        index: false,
    });
    Ok(fields_layout(
        arch,
        types,
        [state_ty, inner].into_iter(),
        Some(1),
        false,
        1,
    )?
    .size)
}

pub(in crate::codegen::direct_wasm) fn by_address(arch: Arch, types: &Types, ty: Type) -> bool {
    matches!(ty, Type::Aggregate(k) if matches!(types.get(k),
        Shape::Record { .. } | Shape::Array { .. } | Shape::Tuple(_) | Shape::Enumeration { .. }
        | Shape::Interior(_) | Shape::SmallCString(_)
        | Shape::Sync(crate::sync::Kind::SpinLock(_))
        | Shape::Object {kind: ObjectKind::Vector | ObjectKind::Storage, ..}
        | Shape::Memory(Kind::FixedAllocator | Kind::HeapAllocator | Kind::Lease | Kind::LeaseMut
            | Kind::Buffer | Kind::UninitBuffer | Kind::String | Kind::CString | Kind::Arena)))
        && !super::super::packed_variant(arch, types, ty)
        || arch == Arch::Wasm64 && is_slice_like(types, ty)
}

pub(in crate::codegen::direct_wasm) fn storage_layout(
    arch: Arch,
    types: &Types,
    ty: Type,
) -> Result<StorageLayout, String> {
    let scalar = |bytes| StorageLayout {
        size: bytes,
        align: bytes,
    };
    let word = u64::from(arch.ptr_bytes());
    let descriptor = |words| StorageLayout {
        size: word * words,
        align: word,
    };
    let layout = match ty {
        Type::Bool => scalar(1),
        Type::Integer(i) if matches!(i.bits, 8 | 16 | 32 | 64) => scalar(u64::from(i.bits / 8)),
        Type::Float(f) => scalar(u64::from(f.bits() / 8)),
        _ if pointer(types, ty) => scalar(word),
        Type::Aggregate(key) => match types.get(key) {
            Shape::Array { length: 0, .. } => scalar(1),
            Shape::Array { element, length } => {
                let element = storage_layout(arch, types, *element)?;
                StorageLayout {
                    size: element
                        .size
                        .checked_mul(*length as u64)
                        .ok_or("direct-wasm array size overflow")?,
                    align: element.align,
                }
            }
            Shape::Interior(kind) => storage_layout(arch, types, kind.value_type(arch.ptr_bits()))?,
            Shape::Record { .. } | Shape::Tuple(_) => fields(arch, types, ty, None)?,
            Shape::Enumeration { variants, .. } => {
                let mut payload = scalar(1);
                for ty in variants.iter().filter_map(|v| v.payload) {
                    let variant = storage_layout(arch, types, ty)?;
                    payload.size = payload.size.max(variant.size);
                    payload.align = payload.align.max(variant.align);
                }
                let align = payload.align.max(4);
                let end = aligned(arch, 4, payload.align)?
                    .checked_add(payload.size)
                    .ok_or("direct-wasm enum size overflow")?;
                StorageLayout {
                    size: aligned(arch, end, align)?,
                    align,
                }
            }
            Shape::Object {
                kind: ObjectKind::Vector,
                ..
            } => descriptor(4),
            Shape::Object {
                kind: ObjectKind::Storage,
                element,
            } => fields_layout(
                arch,
                types,
                [Type::Bool, *element].into_iter(),
                None,
                false,
                1,
            )?,
            Shape::SmallCString(capacity) => {
                let end = (2 * word)
                    .checked_add(*capacity as u64)
                    .ok_or("direct-wasm SmallCString size overflow")?;
                StorageLayout {
                    size: aligned(arch, end, word)?,
                    align: word,
                }
            }
            Shape::Slice { .. } => descriptor(2),
            Shape::Sync(crate::sync::Kind::SpinLock(inner)) => {
                let state_ty = Type::Integer(crate::arithmetic::integer::Integer {
                    signed: false,
                    bits: 32,
                    index: false,
                });
                fields_layout(arch, types, [state_ty, *inner].into_iter(), None, false, 1)?
            }
            Shape::Sync(crate::sync::Kind::SpinGuard(_)) => scalar(word),
            Shape::Memory(kind) => match kind {
                Kind::Slice | Kind::SliceMut | Kind::Text => descriptor(2),
                Kind::HeapAllocator | Kind::Lease | Kind::LeaseMut => scalar(1),
                Kind::Buffer
                | Kind::UninitBuffer
                | Kind::String
                | Kind::CString
                | Kind::FixedAllocator
                | Kind::Arena => descriptor(3),
                Kind::Region => scalar(word),
                _ => return Err(format!("unsupported wasm32 storage: {}", types.name(ty))),
            },
            _ => return Err(format!("unsupported wasm32 storage: {}", types.name(ty))),
        },
        _ => return Err(format!("unsupported wasm32 storage: {}", types.name(ty))),
    };
    layout_size(arch, layout.size)?;
    layout_size(arch, layout.align)?;
    Ok(layout)
}

impl Lowerer<'_> {
    pub(super) fn word(&self, index: u64) -> MemArg {
        memarg(index * u64::from(self.arch.ptr_bytes()))
    }

    pub(super) fn slice_data(&mut self) {
        self.push(match self.arch {
            Arch::Wasm32 => I::I32WrapI64,
            Arch::Wasm64 => self.arch.ptr_load(self.word(0)),
        });
    }

    pub(super) fn slice_length(&mut self) {
        match self.arch {
            Arch::Wasm32 => self.high_word(),
            Arch::Wasm64 => self.push(self.arch.ptr_load(self.word(1))),
        }
    }

    // Consume a pointer and length, producing the target's slice representation.
    pub(super) fn make_slice(&mut self, ty: Type) -> Result<(), String> {
        if self.arch == Arch::Wasm32 {
            let length = self.temp(ValType::I32)?;
            self.push(I::LocalSet(length));
            self.push(I::I64ExtendI32U);
            self.push(I::LocalGet(length));
            self.pack_slice_length();
        } else {
            let length = self.temp(self.arch.ptr_val_type())?;
            let data = self.temp(self.arch.ptr_val_type())?;
            self.push(I::LocalSet(length));
            self.push(I::LocalSet(data));
            let out = self.reserve(ty)?;
            self.frame_address(out)?;
            self.push(I::LocalGet(data));
            self.push(self.arch.ptr_store(self.word(0)));
            self.frame_address(out)?;
            self.push(I::LocalGet(length));
            self.push(self.arch.ptr_store(self.word(1)));
            self.frame_address(out)?;
        }
        Ok(())
    }

    fn pack_slice_length(&mut self) {
        self.push(I::I64ExtendI32U);
        self.push(I::I64Const(32));
        self.push(I::I64Shl);
        self.push(I::I64Or);
    }

    pub(super) fn literal_slice(&mut self, bytes: &[u8], ty: Type) -> Result<(), String> {
        let offset = self.literals.offset(bytes)?;
        self.relocate(RelocRef::Literal(offset), self.arch.ptr_const(0u32));
        self.push(self.arch.ptr_const(index(bytes.len())?));
        self.make_slice(ty)
    }

    fn empty_slice(&mut self, ty: Type) -> Result<(), String> {
        let (element, _) = self.types.slice_parts(ty).ok_or("expected slice type")?;
        let align = storage_layout(self.arch, self.types, element)?.align;
        if align <= 1 {
            self.literal_slice(&[], ty)
        } else {
            self.push(self.arch.ptr_const(align));
            self.push(self.arch.ptr_const(0u32));
            self.make_slice(ty)
        }
    }

    // Explicit subslice bounds apply in every build profile.
    pub(super) fn subslice(&mut self, args: &[Expression], ty: Type) -> Result<(), String> {
        let (element, _) = self.types.slice_parts(ty).ok_or("expected slice type")?;
        let stride = storage_layout(self.arch, self.types, element)?.size;
        let base = self.snapshot(&args[0])?;
        let start = self.save(&args[1], self.arch.ptr_val_type())?;
        let len = self.save(&args[2], self.arch.ptr_val_type())?;
        self.push(I::LocalGet(start));
        self.push(I::LocalGet(base));
        self.slice_length();
        self.push(self.arch.ptr_gt_u());
        self.trap_if();
        self.push(I::LocalGet(len));
        self.push(I::LocalGet(base));
        self.slice_length();
        self.push(I::LocalGet(start));
        self.push(self.arch.ptr_sub());
        self.push(self.arch.ptr_gt_u());
        self.trap_if();
        self.push(I::LocalGet(base));
        self.slice_data();
        self.push(I::LocalGet(start));
        self.scale(stride);
        self.push(self.arch.ptr_add());
        self.push(I::LocalGet(len));
        self.make_slice(ty)
    }

    pub(super) fn address(&mut self, place: &Expression) -> Result<(), String> {
        match &place.kind {
            E::SliceIndex(slice, offset) => {
                let stride = storage_layout(self.arch, self.types, place.ty)?.size;
                let base = self.snapshot(slice)?;
                let offset = self.save(offset, self.arch.ptr_val_type())?;
                if self.checks {
                    self.push(I::LocalGet(offset));
                    self.push(I::LocalGet(base));
                    self.slice_length();
                    self.push(self.arch.ptr_ge_u());
                    self.trap_if();
                }
                self.push(I::LocalGet(base));
                self.slice_data();
                self.push(I::LocalGet(offset));
                self.scale(stride);
                self.push(self.arch.ptr_add());
            }
            E::Static(id) => self.relocate(RelocRef::Static(*id), self.arch.ptr_const(0u32)),
            E::Deref(base) => self.expr(base)?,
            E::Reference(value, _) => self.address(value)?,
            E::Field(base, field) => {
                self.address(base)?;
                let offset = field_offset(self.arch, self.types, base.ty, *field)?;
                if offset != 0 {
                    self.push(self.arch.ptr_const(offset));
                    self.push(self.arch.ptr_add());
                }
            }
            E::Index(base, offset, site) => {
                self.address(base)?;
                self.scaled_offset(offset, place.ty, Some(site.length))?;
            }
            E::RawPtrIndex(base, offset) => {
                self.expr(base)?;
                self.scaled_offset(offset, place.ty, None)?;
            }
            E::Local(id) => self.local_address(*id)?,
            _ if by_address(self.arch, self.types, place.ty) => self.expr(place)?,
            _ => {
                return Err(format!(
                    "direct-wasm expected an addressable place of type {}",
                    self.types.name(place.ty)
                ));
            }
        }
        Ok(())
    }

    fn scaled_offset(
        &mut self,
        offset: &Expression,
        element: Type,
        count: Option<usize>,
    ) -> Result<(), String> {
        let Type::Integer(i) = offset.ty else {
            return Err("direct-wasm expected integer index".into());
        };
        self.expr(offset)?;
        let wide = i.bits == 64;
        if self.arch == Arch::Wasm64 && !wide {
            self.push(if i.signed {
                I::I64ExtendI32S
            } else {
                I::I64ExtendI32U
            });
        }
        // Check a wider source index before truncating it on memory32.
        let index_arch = if wide { Arch::Wasm64 } else { self.arch };
        if self.checks
            && let Some(count) = count
        {
            let slot = self.temp(index_arch.ptr_val_type())?;
            self.push(I::LocalTee(slot));
            self.push(index_arch.ptr_const(layout_size(self.arch, count as u64)?));
            self.push(index_arch.ptr_ge_u());
            self.trap_if();
            self.push(I::LocalGet(slot));
        }
        if wide && self.arch == Arch::Wasm32 {
            self.push(I::I32WrapI64);
        }
        let stride = storage_layout(self.arch, self.types, element)?.size;
        self.scale(stride);
        self.push(self.arch.ptr_add());
        Ok(())
    }

    pub(super) fn scale(&mut self, stride: u64) {
        if stride > 1 && stride.is_power_of_two() {
            self.push(self.arch.ptr_const(stride.trailing_zeros()));
            self.push(self.arch.ptr_shl());
        } else if stride != 1 {
            self.push(self.arch.ptr_const(stride));
            self.push(self.arch.ptr_mul());
        }
    }

    pub(super) fn read_place(&mut self, place: &Expression) -> Result<(), String> {
        let access = self.place_access(place)?;
        self.load_at(place.ty, access)
    }

    pub(super) fn place_access(&mut self, place: &Expression) -> Result<MemArg, String> {
        if !by_address(self.arch, self.types, place.ty) {
            let mut base = visit::without_reference(place);
            let mut offset = 0u64;
            let mut align = storage_layout(self.arch, self.types, place.ty)?.align;
            loop {
                let (inner, member_offset) = match &base.kind {
                    E::Field(inner, field) => (
                        inner,
                        field_offset(self.arch, self.types, inner.ty, *field)?,
                    ),
                    E::Index(inner, index, _) => {
                        let Type::Aggregate(key) = inner.ty else {
                            break;
                        };
                        let Shape::Array { element, length } = self.types.get(key) else {
                            break;
                        };
                        let Some(index) = self
                            .integer_constant(index)
                            .and_then(|literal| literal.parse::<u64>().ok())
                            .filter(|index| *index < *length as u64)
                        else {
                            break;
                        };
                        let stride = storage_layout(self.arch, self.types, *element)?.size;
                        (
                            inner,
                            index
                                .checked_mul(stride)
                                .ok_or("direct-wasm array offset overflow")?,
                        )
                    }
                    _ => break,
                };
                offset = offset
                    .checked_add(member_offset)
                    .ok_or("direct-wasm place offset overflow")?;
                align = align.min(storage_layout(self.arch, self.types, inner.ty)?.align);
                base = visit::without_reference(inner);
            }
            // A checked field offset stays in the enclosing object. An arbitrary
            // pointer add can wrap, unlike the effective address in a MemArg.
            if self.arch == Arch::Wasm64 || u32::try_from(offset).is_ok() {
                let mut root = base;
                let safe = loop {
                    align = align.min(storage_layout(self.arch, self.types, root.ty)?.align);
                    match &root.kind {
                        E::Field(inner, _) | E::Index(inner, ..) | E::Reference(inner, _) => {
                            root = inner;
                        }
                        E::Static(_) | E::SliceIndex(..) => break true,
                        E::Deref(ptr) => break self.types.reference_parts(ptr.ty).is_some(),
                        E::Local(_) => break by_address(self.arch, self.types, root.ty),
                        _ => break false,
                    }
                };
                if safe {
                    self.address(base)?;
                    return Ok(aligned_memarg(offset, align));
                }
            }
        }
        self.address(place)?;
        Ok(memarg(0))
    }

    pub(super) fn load_value(&mut self, ty: Type) -> Result<(), String> {
        self.load_at(ty, memarg(0))
    }

    pub(super) fn load_at(&mut self, ty: Type, m: MemArg) -> Result<(), String> {
        let instruction = match ty {
            _ if by_address(self.arch, self.types, ty) => return Ok(()),
            _ if pointer(self.types, ty) || is_spin_guard(self.types, ty) => self.arch.ptr_load(m),
            Type::Bool => I::I32Load8U(m),
            Type::Integer(i) => match (i.bits, i.signed) {
                (8, true) => I::I32Load8S(m),
                (8, false) => I::I32Load8U(m),
                (16, true) => I::I32Load16S(m),
                (16, false) => I::I32Load16U(m),
                (32, _) => I::I32Load(m),
                (64, _) => I::I64Load(m),
                _ => return Err("unsupported direct-wasm integer load".into()),
            },
            Type::Float(f) if f.bits() == 32 => I::F32Load(m),
            Type::Float(_) => I::F64Load(m),
            _ if super::super::packed_variant(self.arch, self.types, ty) => {
                return self.load_packed(ty, m);
            }
            _ if is_slice_like(self.types, ty) => I::I64Load(m),
            _ => {
                return Err(format!(
                    "unsupported direct-wasm load of {}",
                    self.types.name(ty)
                ));
            }
        };
        self.push(instruction);
        Ok(())
    }

    pub(super) fn store_value(&mut self, ty: Type) -> Result<(), String> {
        self.store_at(ty, memarg(0))
    }

    pub(super) fn store_at(&mut self, ty: Type, m: MemArg) -> Result<(), String> {
        let instruction = match ty {
            _ if by_address(self.arch, self.types, ty) => {
                self.push(
                    self.arch
                        .ptr_const(storage_layout(self.arch, self.types, ty)?.size),
                );
                I::MemoryCopy {
                    src_mem: 0,
                    dst_mem: 0,
                }
            }
            _ if pointer(self.types, ty) || is_spin_guard(self.types, ty) => self.arch.ptr_store(m),
            Type::Bool => I::I32Store8(m),
            Type::Integer(i) => match i.bits {
                8 => I::I32Store8(m),
                16 => I::I32Store16(m),
                32 => I::I32Store(m),
                64 => I::I64Store(m),
                _ => return Err("unsupported direct-wasm integer store".into()),
            },
            Type::Float(f) if f.bits() == 32 => I::F32Store(m),
            Type::Float(_) => I::F64Store(m),
            _ if super::super::packed_variant(self.arch, self.types, ty) => {
                self.push(I::I64Const(32));
                self.push(I::I64Rotl);
                I::I64Store(m)
            }
            _ if is_slice_like(self.types, ty) => I::I64Store(m),
            _ => {
                return Err(format!(
                    "unsupported direct-wasm store of {}",
                    self.types.name(ty)
                ));
            }
        };
        self.push(instruction);
        Ok(())
    }

    fn load_packed(&mut self, ty: Type, m: MemArg) -> Result<(), String> {
        // C stores the tag first, then the union payload. The local i64 has
        // the tag in its high word. A small union member may have padding or
        // bytes from a previous variant above it; normalize only the active arm.
        self.push(I::I64Load(m));
        self.push(I::I64Const(32));
        self.push(I::I64Rotl);
        let (zero, one) = self.types.result_parts(ty).unwrap_or_else(|| {
            (
                Type::Void,
                self.types
                    .option_parts(ty)
                    .expect("packed Option or Result"),
            )
        });
        let narrow = |ty| {
            matches!(
                ty,
                Type::Bool
                    | Type::Integer(crate::arithmetic::integer::Integer { bits: 8 | 16, .. })
            )
        };
        if !narrow(zero) && !narrow(one) {
            return Ok(());
        }
        let value = self.temp(ValType::I64)?;
        self.push(I::LocalTee(value));
        self.high_word();
        self.push(I::If(wasm_encoder::BlockType::Result(ValType::I64)));
        for (tag, payload) in [(1, one), (0, zero)] {
            if tag == 0 {
                self.push(I::Else);
            }
            self.push(I::LocalGet(value));
            self.push(I::I32WrapI64);
            match payload {
                Type::Void => {
                    self.push(I::Drop);
                    self.push(I::I32Const(0));
                }
                Type::Bool => {
                    self.push(I::I32Const(1));
                    self.push(I::I32And);
                }
                Type::Integer(i) if i.bits < 32 => match (i.bits, i.signed) {
                    (8, true) => self.push(I::I32Extend8S),
                    (16, true) => self.push(I::I32Extend16S),
                    _ => {
                        self.push(I::I32Const((1 << i.bits) - 1));
                        self.push(I::I32And);
                    }
                },
                _ => {}
            }
            self.push(I::I64ExtendI32U);
            if tag == 1 {
                self.push(I::I64Const(1 << 32));
                self.push(I::I64Or);
            }
        }
        self.push(I::End);
        Ok(())
    }

    fn fixed_buffer(
        &mut self,
        args: &[Expression],
        ty: Type,
        initialized: bool,
    ) -> Result<(), String> {
        let allocator = self.save(&args[0], self.arch.ptr_val_type())?;
        let length = self.save(&args[1], self.arch.ptr_val_type())?;
        let fill = initialized
            .then(|| self.save(&args[2], ValType::I32))
            .transpose()?;
        let output = self.reserve(ty)?;
        self.push(I::LocalGet(allocator));
        self.push(I::I32Load8U(self.word(2)));
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(allocator));
        self.push(self.arch.ptr_load(self.word(1)));
        self.push(self.arch.ptr_gt_u());
        self.push(I::I32Or);
        self.trap_if();
        self.push(I::LocalGet(allocator));
        self.push(I::I32Const(1));
        self.push(I::I32Store8(self.word(2)));
        self.frame_address(output)?;
        self.push(I::LocalGet(allocator));
        self.push(self.arch.ptr_store(self.word(0)));
        self.frame_address(output)?;
        self.push(I::LocalGet(allocator));
        self.push(self.arch.ptr_load(self.word(0)));
        self.push(self.arch.ptr_store(self.word(1)));
        self.frame_address(output)?;
        self.push(I::LocalGet(length));
        self.push(self.arch.ptr_store(self.word(2)));
        if let Some(fill) = fill {
            self.push(I::LocalGet(allocator));
            self.push(self.arch.ptr_load(self.word(0)));
            self.push(I::LocalGet(fill));
            self.push(I::LocalGet(length));
            self.push(I::MemoryFill(0));
        }
        self.frame_address(output)
    }

    pub(super) fn pointer_op(
        &mut self,
        op: Mem,
        args: &[Expression],
        ty: Type,
    ) -> Result<(), String> {
        match op {
            Mem::Heap | Mem::Lease => {
                if matches!(op, Mem::Lease) {
                    self.expr(&args[0])?;
                    self.push(I::Drop);
                }
                let handle = self.reserve(ty)?;
                self.frame_address(handle)?;
                self.push(I::I32Const(0));
                self.push(I::I32Store8(memarg(0)));
                self.frame_address(handle)?;
            }
            Mem::HeapAllocate { panic } => self.heap_buffer(args, ty, panic)?,
            Mem::Resize => self.resize_buffer(args, ty)?,
            Mem::Fixed(capacity) => {
                let output = self.reserve(ty)?;
                self.frame_address(output)?;
                self.expr(&args[0])?;
                self.push(self.arch.ptr_store(self.word(0)));
                self.frame_address(output)?;
                self.push(
                    self.arch
                        .ptr_const(layout_size(self.arch, capacity as u64)?),
                );
                self.push(self.arch.ptr_store(self.word(1)));
                self.frame_address(output)?;
                self.push(I::I32Const(0));
                self.push(I::I32Store8(self.word(2)));
                self.frame_address(output)?;
            }
            Mem::Allocate {
                initialized,
                panic: true,
            } => self.fixed_buffer(args, ty, initialized)?,
            Mem::Raw | Mem::ExecPtr => {
                self.expr(&args[0])?;
                self.push(self.arch.ptr_load(self.word(1)));
            }
            Mem::Slice { .. } => {
                self.expr(&args[0])?;
                if self.arch == Arch::Wasm64 {
                    let buffer = self.temp(self.arch.ptr_val_type())?;
                    self.push(I::LocalTee(buffer));
                    self.push(self.arch.ptr_load(self.word(1)));
                    self.push(I::LocalGet(buffer));
                    self.push(self.arch.ptr_load(self.word(2)));
                    self.make_slice(ty)?;
                } else {
                    self.push(I::I64Load(self.word(1)));
                }
            }
            Mem::SliceFromArray { length, .. } => {
                if length == 0 {
                    self.expr(&args[0])?;
                    self.push(I::Drop);
                    self.empty_slice(ty)?;
                } else {
                    self.expr(&args[0])?;
                    self.push(self.arch.ptr_const(layout_size(self.arch, length as u64)?));
                    self.make_slice(ty)?;
                }
            }
            Mem::SliceAsConst | Mem::SliceAsMut => {
                self.expr(&args[0])?;
                if self.arch == Arch::Wasm64 {
                    let src = self.temp(self.arch.ptr_val_type())?;
                    self.push(I::LocalTee(src));
                    self.push(self.arch.ptr_load(self.word(0)));
                    self.push(I::LocalGet(src));
                    self.push(self.arch.ptr_load(self.word(1)));
                    self.make_slice(ty)?;
                } else {
                    self.push(I::I64Load(self.word(0)));
                }
            }
            Mem::SplitAt | Mem::SplitAtMut => {
                let slice_ty = self.types.child(ty, 0);
                let (element, _) = self
                    .types
                    .slice_parts(slice_ty)
                    .ok_or("expected slice type")?;
                let stride = storage_layout(self.arch, self.types, element)?.size;
                let base = self.snapshot(&args[0])?;
                let mid = self.save(&args[1], self.arch.ptr_val_type())?;
                self.push(I::LocalGet(mid));
                self.push(I::LocalGet(base));
                self.slice_length();
                self.push(self.arch.ptr_gt_u());
                self.trap_if();
                let out = self.reserve(ty)?;
                let f0 = field_offset(self.arch, self.types, ty, 0)?;
                self.frame_address(out)?;
                if f0 != 0 {
                    self.push(self.arch.ptr_const(f0));
                    self.push(self.arch.ptr_add());
                }
                self.push(I::LocalGet(base));
                self.slice_data();
                self.push(I::LocalGet(mid));
                self.make_slice(slice_ty)?;
                self.store_value(slice_ty)?;

                let f1 = field_offset(self.arch, self.types, ty, 1)?;
                self.frame_address(out)?;
                if f1 != 0 {
                    self.push(self.arch.ptr_const(f1));
                    self.push(self.arch.ptr_add());
                }
                self.push(I::LocalGet(base));
                self.slice_data();
                self.push(I::LocalGet(mid));
                self.scale(stride);
                self.push(self.arch.ptr_add());
                self.push(I::LocalGet(base));
                self.slice_length();
                self.push(I::LocalGet(mid));
                self.push(self.arch.ptr_sub());
                self.make_slice(slice_ty)?;
                self.store_value(slice_ty)?;

                self.frame_address(out)?;
            }
            Mem::Copy => {
                let dst = self.snapshot(&args[0])?;
                let src = self.snapshot(&args[1])?;
                let (element, _) = self
                    .types
                    .slice_parts(args[0].ty)
                    .ok_or("expected slice type")?;
                let stride = storage_layout(self.arch, self.types, element)?.size;
                self.push(I::LocalGet(src));
                self.slice_length();
                self.push(I::LocalGet(dst));
                self.slice_length();
                self.push(self.arch.ptr_gt_u());
                self.trap_if();
                self.push(I::LocalGet(src));
                self.slice_length();
                self.push(self.arch.ptr_const(0u32));
                self.push(self.arch.ptr_ne());
                self.push(I::If(BlockType::Empty));
                self.push(I::LocalGet(dst));
                self.slice_data();
                self.push(I::LocalGet(src));
                self.slice_data();
                self.push(I::LocalGet(src));
                self.slice_length();
                self.scale(stride);
                self.push(I::MemoryCopy {
                    src_mem: 0,
                    dst_mem: 0,
                });
                self.push(I::End);
            }
            Mem::Fill => {
                let dst = self.snapshot(&args[0])?;
                let (element, _) = self
                    .types
                    .slice_parts(args[0].ty)
                    .ok_or("expected slice type")?;
                let stride = storage_layout(self.arch, self.types, element)?.size;
                if element == crate::aggregate::Types::u8_type() {
                    let val = self.save(&args[1], ValType::I32)?;
                    self.push(I::LocalGet(dst));
                    self.slice_length();
                    self.push(self.arch.ptr_const(0u32));
                    self.push(self.arch.ptr_ne());
                    self.push(I::If(BlockType::Empty));
                    self.push(I::LocalGet(dst));
                    self.slice_data();
                    self.push(I::LocalGet(val));
                    self.push(I::LocalGet(dst));
                    self.slice_length();
                    self.push(I::MemoryFill(0));
                    self.push(I::End);
                } else {
                    let val = self.snapshot(&args[1])?;
                    let ptr = self.temp(self.arch.ptr_val_type())?;
                    let rem = self.temp(self.arch.ptr_val_type())?;
                    self.push(I::LocalGet(dst));
                    self.slice_data();
                    self.push(I::LocalSet(ptr));
                    self.push(I::LocalGet(dst));
                    self.slice_length();
                    self.push(I::LocalSet(rem));
                    self.push(I::Block(BlockType::Empty));
                    self.push(I::Loop(BlockType::Empty));
                    self.push(I::LocalGet(rem));
                    self.push(self.arch.ptr_eqz());
                    self.push(I::BrIf(1));
                    self.push(I::LocalGet(ptr));
                    self.push(I::LocalGet(val));
                    self.store_value(element)?;
                    self.push(I::LocalGet(ptr));
                    self.push(self.arch.ptr_const(stride));
                    self.push(self.arch.ptr_add());
                    self.push(I::LocalSet(ptr));
                    self.push(I::LocalGet(rem));
                    self.push(self.arch.ptr_const(1u32));
                    self.push(self.arch.ptr_sub());
                    self.push(I::LocalSet(rem));
                    self.push(I::Br(0));
                    self.push(I::End);
                    self.push(I::End);
                }
            }
            Mem::SliceFromRaw
            | Mem::SliceMutFromRaw
            | Mem::BorrowSliceRaw
            | Mem::BorrowSliceRawMut => {
                let (data_arg, len_arg) = if matches!(op, Mem::SliceFromRaw | Mem::SliceMutFromRaw)
                {
                    self.expr(&args[0])?;
                    self.push(I::Drop);
                    (&args[1], &args[2])
                } else {
                    (&args[0], &args[1])
                };
                let (element, _) = self.types.slice_parts(ty).ok_or("expected slice type")?;
                let elem_layout = storage_layout(self.arch, self.types, element)?;
                let data = self.save(data_arg, self.arch.ptr_val_type())?;
                let len = self.save(len_arg, self.arch.ptr_val_type())?;
                self.push(I::LocalGet(len));
                self.push(self.arch.ptr_eqz());
                self.push(I::If(BlockType::Result(ValType::I64)));
                self.empty_slice(ty)?;
                self.push(I::Else);
                if self.checks {
                    self.push(I::LocalGet(data));
                    self.push(self.arch.ptr_eqz());
                    self.trap_if();
                    if elem_layout.align > 1 {
                        self.push(I::LocalGet(data));
                        self.push(self.arch.ptr_const(elem_layout.align - 1));
                        self.push(self.arch.ptr_and());
                        self.push(self.arch.ptr_const(0u32));
                        self.push(self.arch.ptr_ne());
                        self.trap_if();
                    }
                    let max_signed = match self.arch {
                        Arch::Wasm32 => u64::from(i32::MAX as u32),
                        Arch::Wasm64 => i64::MAX as u64,
                    };
                    let max_len = max_signed / elem_layout.size;
                    self.push(I::LocalGet(len));
                    self.push(self.arch.ptr_const(max_len));
                    self.push(self.arch.ptr_gt_u());
                    self.trap_if();
                    self.push(I::LocalGet(data));
                    self.push(self.arch.ptr_const(u64::MAX));
                    self.push(I::LocalGet(len));
                    self.scale(elem_layout.size);
                    self.push(self.arch.ptr_sub());
                    self.push(self.arch.ptr_gt_u());
                    self.trap_if();
                }
                self.push(I::LocalGet(data));
                self.push(I::LocalGet(len));
                self.make_slice(ty)?;
                self.push(I::End);
            }
            Mem::BorrowRaw | Mem::BorrowRawMut | Mem::RefFromRaw | Mem::MutFromRaw => {
                let ptr_arg = if matches!(op, Mem::RefFromRaw | Mem::MutFromRaw) {
                    self.expr(&args[0])?;
                    self.push(I::Drop);
                    &args[1]
                } else {
                    &args[0]
                };
                let (element, _) = self
                    .types
                    .reference_parts(ty)
                    .ok_or("expected checked reference result")?;
                if self.checks {
                    let ptr = self.save(ptr_arg, self.arch.ptr_val_type())?;
                    self.push(I::LocalGet(ptr));
                    self.push(self.arch.ptr_eqz());
                    self.trap_if();
                    let align = storage_layout(self.arch, self.types, element)?.align;
                    if align > 1 {
                        self.push(I::LocalGet(ptr));
                        self.push(self.arch.ptr_const(align - 1));
                        self.push(self.arch.ptr_and());
                        self.push(self.arch.ptr_const(0u32));
                        self.push(self.arch.ptr_ne());
                        self.trap_if();
                    }
                    self.push(I::LocalGet(ptr));
                } else {
                    self.expr(ptr_arg)?;
                }
            }
            Mem::Release => self.release_buffer(&args[0])?,
            Mem::End => {
                self.expr(&args[0])?;
                self.push(I::Drop);
            }
            Mem::SizeOf(t) => self.push(
                self.arch
                    .ptr_const(storage_layout(self.arch, self.types, t)?.size),
            ),
            Mem::AlignOf(t) => self.push(
                self.arch
                    .ptr_const(storage_layout(self.arch, self.types, t)?.align),
            ),
            Mem::RawPtrNull | Mem::RawNull => self.push(self.arch.ptr_const(0u32)),
            Mem::RawCopy => {
                let mut operands = Vec::with_capacity(args.len());
                for arg in args {
                    let local = self.temp(self.arch.ptr_val_type())?;
                    self.expr(arg)?;
                    self.push(I::LocalSet(local));
                    operands.push(local);
                }
                self.push(I::LocalGet(operands[2]));
                self.push(self.arch.ptr_const(0u32));
                self.push(self.arch.ptr_ne());
                self.push(I::If(BlockType::Empty));
                for local in operands {
                    self.push(I::LocalGet(local));
                }
                self.push(I::MemoryCopy {
                    src_mem: 0,
                    dst_mem: 0,
                });
                self.push(I::End);
            }
            Mem::RawRead | Mem::RawReadUsize | Mem::RawReadU64 | Mem::RawReadU32 => {
                self.expr(&args[0])?;
                self.expr(&args[1])?;
                self.push(self.arch.ptr_add());
                self.load_value(ty)?;
            }
            Mem::RawWrite | Mem::RawWriteUsize | Mem::RawWriteU64 | Mem::RawWriteU32 => {
                self.expr(&args[0])?;
                self.expr(&args[1])?;
                self.push(self.arch.ptr_add());
                self.expr(&args[2])?;
                self.store_value(args[2].ty)?;
            }
            Mem::RawSlice | Mem::SliceAsRawPtr => {
                self.expr(&args[0])?;
                self.slice_data();
            }
            Mem::RawSliceMut | Mem::SliceMutAsRawPtr => {
                self.expr(&args[0])?;
                if self
                    .types
                    .slice_parts(args[0].ty)
                    .is_some_and(|(_, mutable)| mutable)
                {
                    self.slice_data();
                } else {
                    let (slice, _) = self
                        .types
                        .reference_parts(args[0].ty)
                        .ok_or("expected slice reference")?;
                    self.load_value(slice)?;
                    self.slice_data();
                }
            }
            Mem::RawPtrIsNull | Mem::RawIsNull => {
                self.expr(&args[0])?;
                self.push(self.arch.ptr_eqz());
            }
            Mem::RawPtrRead => {
                self.expr(&args[0])?;
                self.load_value(ty)?;
            }
            Mem::RawPtrWrite => {
                self.expr(&args[0])?;
                self.expr(&args[1])?;
                self.store_value(args[1].ty)?;
            }
            Mem::RawPtrOffset => {
                self.expr(&args[0])?;
                self.scaled_offset(
                    &args[1],
                    self.types.raw_ptr_element(ty).ok_or("expected RawPtr")?,
                    None,
                )?;
            }
            Mem::RawPtrAddr
            | Mem::RawPtrCast
            | Mem::RawPtrFromAddr
            | Mem::RawPtrFromRaw
            | Mem::RawPtrToRaw
            | Mem::RawToCallback
            | Mem::RawFromAddr
            | Mem::RawAddr
            | Mem::RawRef
            | Mem::RawRefMut => self.expr(&args[0])?,
            _ => return Err("unsupported direct-wasm memory operation".into()),
        }
        Ok(())
    }
}

pub(super) fn memarg(offset: u64) -> MemArg {
    MemArg {
        offset,
        align: 0,
        memory_index: 0,
    }
}

pub(super) fn aligned_memarg(offset: u64, align: u64) -> MemArg {
    MemArg {
        align: offset.trailing_zeros().min(align.trailing_zeros()),
        ..memarg(offset)
    }
}

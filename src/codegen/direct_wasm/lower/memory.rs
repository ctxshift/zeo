//! wasm32 C ABI storage for addressable places, including nested records and arrays.
use super::{E, Expression, I, Lowerer, Mem, MemArg, Type, Types, ValType, index};
use crate::aggregate::Shape;
use crate::memory::Kind;
use crate::memory::objects::Kind as ObjectKind;
use wasm_encoder::BlockType;

#[derive(Clone, Copy)]
pub(crate) struct StorageLayout {
    pub size: u32,
    pub align: u32,
}

// wasm32 C descriptor: slot pointer, capacity, initialized length, heap ownership.
pub(super) mod vector {
    use super::StorageLayout;

    pub const DATA: u64 = 0;
    pub const CAPACITY: u64 = 4;
    pub const LENGTH: u64 = 8;
    pub const HEAP: u64 = 12;
    pub const LAYOUT: StorageLayout = StorageLayout { size: 16, align: 4 };
}

fn aligned(size: u32, align: u32) -> Result<u32, String> {
    size.checked_next_multiple_of(align)
        .ok_or_else(|| "direct-wasm layout exceeds wasm32 address space".into())
}

fn fields_layout(
    types: &Types,
    fields: impl Iterator<Item = Type>,
    stop: Option<usize>,
    packed: bool,
    alignment: u32,
) -> Result<StorageLayout, String> {
    let mut size = 0u32;
    let mut align = alignment;
    for (i, ty) in fields.enumerate() {
        let field = storage_layout(types, ty)?;
        let field_align = if packed { 1 } else { field.align };
        align = align.max(field_align);
        size = aligned(size, field_align)?;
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
        size: aligned(size.max(1), align)?,
        align,
    })
}

fn fields(types: &Types, ty: Type, stop: Option<usize>) -> Result<StorageLayout, String> {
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
            let alignment = index(repr.and_then(|r| r.alignment).unwrap_or(1))?;
            if packed && alignment > 1 {
                return Err("direct-wasm does not support packed aligned records".into());
            }
            fields_layout(types, fields.iter().map(|f| f.ty), stop, packed, alignment)
        }
        Shape::Tuple(fields) => fields_layout(types, fields.iter().copied(), stop, false, 1),
        _ => Err("expected a record or tuple".into()),
    }
}

pub(crate) fn field_offset(types: &Types, ty: Type, field: usize) -> Result<u32, String> {
    Ok(fields(types, ty, Some(field))?.size)
}

// The wasm32 C representation starts with a u32 tag, followed by the aligned union.
pub(super) fn variant_payload_offset(types: &Types, ty: Type) -> Result<u32, String> {
    aligned(4, storage_layout(types, ty)?.align)
}

pub(crate) fn pointer(types: &Types, ty: Type) -> bool {
    types.raw_ptr_element(ty).is_some()
        || types.reference_parts(ty).is_some()
        || matches!(
            types.memory_kind(ty),
            Some(Kind::RawPointer | Kind::SendRawPtr)
        )
}

// OwnerStorage<T> has a one-byte occupied flag followed by an aligned union.
pub(super) fn slot_payload_offset(types: &Types, element: Type) -> Result<u32, String> {
    Ok(storage_layout(types, element)?.align)
}

pub(crate) fn by_address(types: &Types, ty: Type) -> bool {
    matches!(ty, Type::Aggregate(k) if matches!(types.get(k),
        Shape::Record { .. } | Shape::Array { .. } | Shape::Tuple(_) | Shape::Enumeration { .. }
        | Shape::Interior(_) | Shape::SmallCString(_)
        | Shape::Object {kind: ObjectKind::Vector | ObjectKind::Storage, ..}
        | Shape::Memory(Kind::FixedAllocator | Kind::HeapAllocator | Kind::Lease | Kind::LeaseMut | Kind::Buffer | Kind::UninitBuffer)))
        && !super::super::packed_variant(types, ty)
}

pub(crate) fn storage_layout(types: &Types, ty: Type) -> Result<StorageLayout, String> {
    let scalar = |bytes| StorageLayout {
        size: bytes,
        align: bytes,
    };
    let layout = match ty {
        Type::Bool => scalar(1),
        Type::Integer(i) if matches!(i.bits, 8 | 16 | 32 | 64) => scalar(u32::from(i.bits / 8)),
        Type::Float(f) => scalar(u32::from(f.bits() / 8)),
        _ if pointer(types, ty) => scalar(4),
        Type::Aggregate(key) => match types.get(key) {
            Shape::Array { length: 0, .. } => scalar(1),
            Shape::Array { element, length } => {
                let element = storage_layout(types, *element)?;
                StorageLayout {
                    size: element
                        .size
                        .checked_mul(index(*length)?)
                        .ok_or("direct-wasm array size overflow")?,
                    align: element.align,
                }
            }
            Shape::Interior(kind) => storage_layout(types, kind.value_type(32))?,
            Shape::Record { .. } | Shape::Tuple(_) => fields(types, ty, None)?,
            Shape::Enumeration { variants, .. } => {
                let mut payload = scalar(1);
                for ty in variants.iter().filter_map(|v| v.payload) {
                    let variant = storage_layout(types, ty)?;
                    payload.size = payload.size.max(variant.size);
                    payload.align = payload.align.max(variant.align);
                }
                let align = payload.align.max(4);
                let end = aligned(4, payload.align)?
                    .checked_add(payload.size)
                    .ok_or("direct-wasm enum size overflow")?;
                StorageLayout {
                    size: aligned(end, align)?,
                    align,
                }
            }
            Shape::Object {
                kind: ObjectKind::Vector,
                ..
            } => vector::LAYOUT,
            Shape::Object {
                kind: ObjectKind::Storage,
                element,
            } => fields_layout(types, [Type::Bool, *element].into_iter(), None, false, 1)?,
            Shape::SmallCString(capacity) => {
                let end = 8u32
                    .checked_add(index(*capacity)?)
                    .ok_or("direct-wasm SmallCString size overflow")?;
                StorageLayout {
                    size: aligned(end, 4)?,
                    align: 4,
                }
            }
            Shape::Memory(kind) => match kind {
                Kind::Slice | Kind::SliceMut | Kind::Text => StorageLayout { size: 8, align: 4 },
                Kind::HeapAllocator | Kind::Lease | Kind::LeaseMut => scalar(1),
                Kind::Buffer
                | Kind::UninitBuffer
                | Kind::String
                | Kind::CString
                | Kind::FixedAllocator
                | Kind::Arena => StorageLayout { size: 12, align: 4 },
                Kind::Region => scalar(4),
                _ => return Err(format!("unsupported wasm32 storage: {}", types.name(ty))),
            },
            _ => return Err(format!("unsupported wasm32 storage: {}", types.name(ty))),
        },
        _ => return Err(format!("unsupported wasm32 storage: {}", types.name(ty))),
    };
    Ok(layout)
}

impl Lowerer<'_> {
    pub(super) fn address(&mut self, place: &Expression) -> Result<(), String> {
        match &place.kind {
            E::SliceIndex(slice, offset) => {
                let base = self.save(slice, ValType::I64)?;
                let offset = self.save(offset, ValType::I32)?;
                if self.checks {
                    self.push(I::LocalGet(offset));
                    self.push(I::LocalGet(base));
                    self.high_word();
                    self.push(I::I32GeU);
                    self.trap_if();
                }
                self.push(I::LocalGet(base));
                self.push(I::I32WrapI64);
                self.push(I::LocalGet(offset));
                self.push(I::I32Add);
            }
            E::Static(id) => {
                self.body.data_refs.insert(
                    self.body.instructions.len(),
                    super::super::DataRef::Static(*id),
                );
                self.push(I::I32Const(0));
            }
            E::Deref(base) => self.expr(base)?,
            E::Reference(value, _) => self.address(value)?,
            E::Field(base, field) => {
                self.address(base)?;
                let offset = field_offset(self.types, base.ty, *field)?;
                if offset != 0 {
                    self.push(I::I32Const(offset.cast_signed()));
                    self.push(I::I32Add);
                }
            }
            E::Index(base, offset, length) => {
                self.address(base)?;
                self.scaled_offset(offset, place.ty, Some(*length))?;
            }
            E::RawPtrIndex(base, offset) => {
                self.expr(base)?;
                self.scaled_offset(offset, place.ty, None)?;
            }
            E::Local(id) => self.local_address(*id)?,
            _ if by_address(self.types, place.ty) => self.expr(place)?,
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
        if self.checks
            && let Some(count) = count
        {
            let slot = self.temp(if wide { ValType::I64 } else { ValType::I32 })?;
            self.push(I::LocalTee(slot));
            if wide {
                self.push(I::I64Const(i64::from(index(count)?)));
                self.push(I::I64GeU);
            } else {
                self.push(I::I32Const(index(count)?.cast_signed()));
                self.push(I::I32GeU);
            }
            self.trap_if();
            self.push(I::LocalGet(slot));
        }
        if wide {
            self.push(I::I32WrapI64);
        }
        let stride = storage_layout(self.types, element)?.size;
        if stride != 1 {
            self.push(I::I32Const(stride.cast_signed()));
            self.push(I::I32Mul);
        }
        self.push(I::I32Add);
        Ok(())
    }

    pub(super) fn load_value(&mut self, ty: Type) -> Result<(), String> {
        let m = MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        };
        let instruction = match ty {
            _ if by_address(self.types, ty) => return Ok(()),
            _ if pointer(self.types, ty) => I::I32Load(m),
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
            _ if super::super::packed_variant(self.types, ty) => return self.load_packed(ty, m),
            _ if matches!(
                self.types.memory_kind(ty),
                Some(Kind::Slice | Kind::SliceMut | Kind::Text)
            ) =>
            {
                I::I64Load(m)
            }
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
        let m = MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        };
        let instruction = match ty {
            _ if by_address(self.types, ty) => {
                self.push(I::I32Const(
                    storage_layout(self.types, ty)?.size.cast_signed(),
                ));
                I::MemoryCopy {
                    src_mem: 0,
                    dst_mem: 0,
                }
            }
            _ if pointer(self.types, ty) => I::I32Store(m),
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
            _ if super::super::packed_variant(self.types, ty) => {
                self.push(I::I64Const(32));
                self.push(I::I64Rotl);
                I::I64Store(m)
            }
            _ if matches!(
                self.types.memory_kind(ty),
                Some(Kind::Slice | Kind::SliceMut | Kind::Text)
            ) =>
            {
                I::I64Store(m)
            }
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
        let allocator = self.save(&args[0], ValType::I32)?;
        let length = self.save(&args[1], ValType::I32)?;
        let fill = initialized
            .then(|| self.save(&args[2], ValType::I32))
            .transpose()?;
        let output = self.reserve(ty)?;
        self.push(I::LocalGet(allocator));
        self.push(I::I32Load8U(memarg(8)));
        self.push(I::LocalGet(length));
        self.push(I::LocalGet(allocator));
        self.push(I::I32Load(memarg(4)));
        self.push(I::I32GtU);
        self.push(I::I32Or);
        self.trap_if();
        self.push(I::LocalGet(allocator));
        self.push(I::I32Const(1));
        self.push(I::I32Store8(memarg(8)));
        self.frame_address(output)?;
        self.push(I::LocalGet(allocator));
        self.push(I::I32Store(memarg(0)));
        self.frame_address(output)?;
        self.push(I::LocalGet(allocator));
        self.push(I::I32Load(memarg(0)));
        self.push(I::I32Store(memarg(4)));
        self.frame_address(output)?;
        self.push(I::LocalGet(length));
        self.push(I::I32Store(memarg(8)));
        if let Some(fill) = fill {
            self.push(I::LocalGet(allocator));
            self.push(I::I32Load(memarg(0)));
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
                self.push(I::I32Store(memarg(0)));
                self.frame_address(output)?;
                self.push(I::I32Const(index(capacity)?.cast_signed()));
                self.push(I::I32Store(memarg(4)));
                self.frame_address(output)?;
                self.push(I::I32Const(0));
                self.push(I::I32Store8(memarg(8)));
                self.frame_address(output)?;
            }
            Mem::Allocate {
                initialized,
                panic: true,
            } => self.fixed_buffer(args, ty, initialized)?,
            Mem::Raw | Mem::ExecPtr => {
                self.expr(&args[0])?;
                self.push(I::I32Load(memarg(4)));
            }
            Mem::Slice { .. } => {
                self.expr(&args[0])?;
                self.push(I::I64Load(memarg(4)));
            }
            Mem::SliceFromRaw => {
                self.expr(&args[0])?;
                self.push(I::Drop);
                let data = self.save(&args[1], ValType::I32)?;
                let len = self.save(&args[2], ValType::I32)?;
                self.push(I::LocalGet(len));
                self.push(I::If(BlockType::Result(ValType::I64)));
                if self.checks {
                    self.push(I::LocalGet(data));
                    self.push(I::I32Eqz);
                    self.trap_if();
                }
                self.push(I::LocalGet(data));
                self.push(I::I64ExtendI32U);
                self.push(I::LocalGet(len));
                self.push(I::I64ExtendI32U);
                self.push(I::I64Const(32));
                self.push(I::I64Shl);
                self.push(I::I64Or);
                self.push(I::Else);
                self.literal_slice(&[])?;
                self.push(I::End);
            }
            Mem::Release => self.release_buffer(&args[0])?,
            Mem::End => {
                self.expr(&args[0])?;
                self.push(I::Drop);
            }
            Mem::SizeOf(t) => self.push(I::I32Const(
                storage_layout(self.types, t)?.size.cast_signed(),
            )),
            Mem::AlignOf(t) => self.push(I::I32Const(
                storage_layout(self.types, t)?.align.cast_signed(),
            )),
            Mem::RawPtrNull | Mem::RawNull => self.push(I::I32Const(0)),
            Mem::RawCopy => {
                let mut operands = Vec::with_capacity(args.len());
                for arg in args {
                    let local = self.temp(ValType::I32)?;
                    self.expr(arg)?;
                    self.push(I::LocalSet(local));
                    operands.push(local);
                }
                self.push(I::LocalGet(operands[2]));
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
                self.push(I::I32Add);
                self.load_value(ty)?;
            }
            Mem::RawWrite | Mem::RawWriteUsize | Mem::RawWriteU64 | Mem::RawWriteU32 => {
                self.expr(&args[0])?;
                self.expr(&args[1])?;
                self.push(I::I32Add);
                self.expr(&args[2])?;
                self.store_value(args[2].ty)?;
            }
            Mem::RawSlice | Mem::SliceAsRawPtr => {
                self.expr(&args[0])?;
                self.push(I::I32WrapI64);
            }
            Mem::RawSliceMut | Mem::SliceMutAsRawPtr => {
                self.expr(&args[0])?;
                self.push(I::I32Load(MemArg {
                    offset: 0,
                    align: 0,
                    memory_index: 0,
                }));
            }
            Mem::RawPtrIsNull | Mem::RawIsNull => {
                self.expr(&args[0])?;
                self.push(I::I32Eqz);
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

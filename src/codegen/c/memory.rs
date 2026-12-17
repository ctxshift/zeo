//! Lower trusted storage primitives without introducing allocation services.
use super::{Emitter, Expression, Type, c_type};
use crate::memory::Operation as Op;

impl Emitter<'_> {
    fn empty_slice_ptr(&self, ty: Type) -> String {
        if matches!(
            self.program.types.memory_kind(ty),
            Some(crate::memory::Kind::Slice | crate::memory::Kind::SliceMut)
        ) {
            "zeo_empty_byte_ptr()".into()
        } else {
            format!("{}_empty()", c_type(ty))
        }
    }

    pub(super) fn search_result(&mut self, ty: Type, call: &str, miss: &str) -> String {
        let offset = self.temporary_c("uintptr_t", call);
        let result = self.temporary(ty, "{0}");
        self.line(&format!(
            "if ({offset} != {miss}) {{ {result}.tag = 1; {result}.payload.v1.f0 = {offset}; }}"
        ));
        result
    }
    pub(super) fn memory(
        &mut self,
        op: Op,
        arguments: &[Expression],
        ty: Type,
        offset: Option<usize>,
    ) -> String {
        let mut values = Vec::new();
        for argument in arguments {
            let value = self.expression(argument);
            values.push(self.temporary(argument.ty, &value));
        }
        if let Op::Text(op) = op {
            return self.text_operation(op, &values, ty);
        }
        if let Op::Object(op) = op {
            return self.region_owner(op, &values, ty);
        }
        if let Op::Vector(op) = op {
            return self.vector_storage(op, &values, ty, offset);
        }
        if let Op::Map(op) = op {
            return self.map_storage(op, &values, arguments, ty, offset);
        }
        if let Op::Heap = op {
            return self.temporary(ty, "{0}");
        }
        if matches!(op, Op::RawPtrNull | Op::RawNull) {
            return self.temporary(ty, "NULL");
        }
        if let Op::SizeOf(target) = op {
            return self.temporary(ty, &format!("((uintptr_t)sizeof({}))", c_type(target)));
        }
        if let Op::AlignOf(target) = op {
            return self.temporary(ty, &format!("((uintptr_t)_Alignof({}))", c_type(target)));
        }
        let first = &values[0];
        match op {
            Op::Object(_)
            | Op::Text(_)
            | Op::Vector(_)
            | Op::Map(_)
            | Op::Heap
            | Op::RawPtrNull
            | Op::RawNull
            | Op::SizeOf(_)
            | Op::AlignOf(_) => {
                unreachable!()
            }
            Op::Arena(length) => {
                let data = if length == 0 {
                    format!("&{first}->zeo_empty")
                } else {
                    format!("{first}->items")
                };
                self.temporary(ty, &format!("{{{data}, {length}, 0}}"))
            }
            Op::RegionBegin => {
                self.line(&format!("{first}->offset = 0;"));
                self.temporary(ty, &format!("{{{first}}}"))
            }
            Op::RegionEnd => {
                self.line(&format!("{first}.arena->offset = 0;"));
                String::new()
            }
            Op::RegionReset => {
                self.line(&format!("{first}->arena->offset = 0;"));
                String::new()
            }
            Op::RegionAllocate => {
                let result = self.storage(ty);
                self.line(&format!("if (zeo_region_allocate({first}, {}, {}, &{result}.payload.v0.f0)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }}", values[1], values[2]));
                result
            }
            Op::Fixed(length) => {
                let data = if length == 0 {
                    format!("&{first}->zeo_empty")
                } else {
                    format!("{first}->items")
                };
                self.temporary(ty, &format!("{{{data}, {length}, false}}"))
            }
            Op::End => {
                self.line(&format!("(void){first};"));
                String::new()
            }
            Op::Allocate { initialized, panic } => {
                let result = self.storage(ty);
                let output = if panic {
                    result.clone()
                } else {
                    format!("{result}.payload.v0.f0")
                };
                let fill = if initialized { &values[2] } else { "0" };
                let call = format!(
                    "zeo_allocate({first}, {}, {fill}, {initialized}, &{output})",
                    values[1]
                );
                if panic {
                    self.panic_if(&format!("!{call}"), "allocation failed", offset);
                } else {
                    self.line(&format!("if ({call}) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }}"));
                }
                result
            }
            Op::HeapAllocate { panic } => {
                let result = self.storage(ty);
                let output = if panic {
                    result.clone()
                } else {
                    format!("{result}.payload.v0.f0")
                };
                let call = format!("zeo_heap_allocate({}, {}, &{output})", values[1], values[2]);
                if panic {
                    self.panic_if(&format!("!{call}"), "allocation failed", offset);
                } else {
                    self.line(&format!("if ({call}) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }}"));
                }
                result
            }
            Op::Resize => {
                let result = self.storage(ty);
                self.line(&format!("if (zeo_resize({first}, {}, {})) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }}", values[1], values[2]));
                result
            }
            Op::Release => {
                self.line(&format!("zeo_release({first});"));
                String::new()
            }
            Op::Slice { .. } | Op::SliceAsConst => {
                self.temporary(ty, &format!("{{{first}->data, {first}->length}}"))
            }
            Op::SliceAsMut => self.temporary(ty, &format!("(*({first}))")),
            Op::SliceFromArray { length, .. } => {
                if length == 0 {
                    self.line(&format!("(void){first};"));
                    self.temporary(ty, &format!("{{{}, 0}}", self.empty_slice_ptr(ty)))
                } else {
                    self.temporary(ty, &format!("{{{first}->items, {length}}}"))
                }
            }
            Op::SliceFromRaw | Op::SliceMutFromRaw | Op::BorrowSliceRaw | Op::BorrowSliceRawMut => {
                let (data, len) = if matches!(op, Op::SliceFromRaw | Op::SliceMutFromRaw) {
                    self.line(&format!("(void){first};"));
                    (&values[1], &values[2])
                } else {
                    (first, &values[1])
                };
                let (element, mutable) = self
                    .program
                    .types
                    .slice_parts(ty)
                    .expect("checked slice result");
                let elem_c = c_type(element);
                let qual = if mutable { "" } else { "const " };
                let empty_ptr = self.empty_slice_ptr(ty);
                if self.runtime_checks {
                    self.line(&format!("if ({len}) {{"));
                    self.panic_if(&format!("!{data}"), "null data for non-empty slice", offset);
                    self.panic_if(
                        &format!("((uintptr_t){data} % _Alignof({elem_c})) != 0"),
                        "misaligned data for non-empty slice",
                        offset,
                    );
                    self.panic_if(
                        &format!("{len} > ((uintptr_t)PTRDIFF_MAX / sizeof({elem_c}))"),
                        "slice length overflows address space",
                        offset,
                    );
                    self.panic_if(
                        &format!("(uintptr_t){data} > (UINTPTR_MAX - ({len} * sizeof({elem_c})))"),
                        "slice range overflows address space",
                        offset,
                    );
                    self.line("}");
                }
                self.temporary(
                    ty,
                    &format!("{{{len} ? ({qual}{elem_c} *)(void *){data} : {empty_ptr}, {len}}}"),
                )
            }
            Op::BorrowRaw | Op::BorrowRawMut | Op::RefFromRaw | Op::MutFromRaw => {
                let ptr = if matches!(op, Op::RefFromRaw | Op::MutFromRaw) {
                    self.line(&format!("(void){first};"));
                    &values[1]
                } else {
                    first
                };
                if self.runtime_checks {
                    let (element, _) = self
                        .program
                        .types
                        .reference_parts(ty)
                        .expect("checked reference result");
                    let elem_c = c_type(element);
                    self.panic_if(
                        &format!("!{ptr}"),
                        "null pointer for checked reference",
                        offset,
                    );
                    self.panic_if(
                        &format!("((uintptr_t){ptr} % _Alignof({elem_c})) != 0"),
                        "misaligned pointer for checked reference",
                        offset,
                    );
                }
                self.temporary(ty, &format!("(({}){ptr})", c_type(ty)))
            }
            Op::Subslice => {
                let start = &values[1];
                let length = &values[2];
                self.panic_if(
                    &format!("{start} > {first}.length || {length} > {first}.length - {start}"),
                    "subslice out of bounds",
                    offset,
                );
                self.temporary(
                    ty,
                    &format!(
                        "{{{} ? ({first}.data + {}) : {first}.data, {}}}",
                        values[1], values[1], values[2]
                    ),
                )
            }
            Op::SplitAt | Op::SplitAtMut => {
                let slice_ty = self.program.types.child(ty, 0);
                let slice_c = c_type(slice_ty);
                let mid = &values[1];
                self.panic_if(
                    &format!("{mid} > {first}.length"),
                    "split_at index out of bounds",
                    offset,
                );
                let result = self.storage(ty);
                self.line(&format!(
                    "{result}.f0 = ({slice_c}){{{first}.data, {mid}}};"
                ));
                self.line(&format!(
                    "{result}.f1 = ({slice_c}){{{mid} ? ({first}.data + {mid}) : {first}.data, {first}.length - {mid}}};"
                ));
                result
            }
            Op::Length => self.temporary(ty, &format!("{first}.length")),
            Op::Copy => {
                let (element, _) = self
                    .program
                    .types
                    .slice_parts(arguments[0].ty)
                    .expect("checked slice copy");
                let elem_c = c_type(element);
                self.panic_if(
                    &format!("{}.length > {first}.length", values[1]),
                    "copy destination too small",
                    offset,
                );
                self.line(&format!(
                    "if ({}.length) memmove({first}.data, {}.data, {}.length * sizeof({elem_c}));",
                    values[1], values[1], values[1]
                ));
                String::new()
            }
            Op::AsciiPrefixLen => self.temporary(ty, &format!("zeo_ascii_prefix_len({first})")),
            Op::FindBytes => {
                let keys = values[1..].join(", ");
                let call = format!(
                    "zeo_find_any({first}, (const uint8_t[]){{{keys}}}, {})",
                    values.len() - 1
                );
                self.search_result(ty, &call, &format!("{first}.length"))
            }
            Op::IndexOf => self.search_result(
                ty,
                &format!("zeo_index_of({first}, {})", values[1]),
                "UINTPTR_MAX",
            ),
            Op::Compare => self.temporary(
                ty,
                &format!("((int32_t)zeo_slices_cmp({first}, {}) - 1)", values[1]),
            ),
            Op::Fill => {
                if self.program.types.memory_kind(arguments[0].ty)
                    == Some(crate::memory::Kind::SliceMut)
                {
                    self.line(&format!("zeo_fill_range({first}, 0, {});", values[1]));
                } else {
                    self.line(&format!(
                        "for (uintptr_t zeo_i = 0; zeo_i < {first}.length; ++zeo_i) {first}.data[zeo_i] = {};",
                        values[1]
                    ));
                }
                String::new()
            }
            Op::SlicesEqual => {
                self.temporary(ty, &format!("zeo_slices_equal({first}, {})", values[1]))
            }
            Op::Raw | Op::ExecPtr => self.temporary(ty, &format!("{first}->data")),
            Op::RawSlice | Op::RawSliceMut => {
                let deref = if matches!(op, Op::RawSlice) {
                    "."
                } else {
                    "->"
                };
                self.temporary(ty, &format!("(uint8_t *){first}{deref}data"))
            }
            Op::SliceAsRawPtr => self.temporary(ty, &format!("(({}){first}.data)", c_type(ty))),
            Op::SliceMutAsRawPtr => self.temporary(ty, &format!("(({}){first}->data)", c_type(ty))),
            Op::RawRead => self.temporary(ty, &format!("{first}[{}]", values[1])),
            Op::RawWrite => {
                self.line(&format!("{first}[{}] = {};", values[1], values[2]));
                String::new()
            }
            Op::RawFromAddr | Op::RawRef | Op::RawRefMut => {
                self.temporary(ty, &format!("(uint8_t *){first}"))
            }
            Op::RawAddr | Op::RawPtrAddr => self.temporary(ty, &format!("(uintptr_t){first}")),
            Op::RawReadUsize => {
                self.temporary(ty, &format!("zeo_raw_read_usize({first}, {})", values[1]))
            }
            Op::RawWriteUsize => {
                self.line(&format!(
                    "zeo_raw_write_usize({first}, {}, {});",
                    values[1], values[2]
                ));
                String::new()
            }
            Op::RawReadU64 => {
                self.temporary(ty, &format!("zeo_raw_read_u64({first}, {})", values[1]))
            }
            Op::RawWriteU64 => {
                self.line(&format!(
                    "zeo_raw_write_u64({first}, {}, {});",
                    values[1], values[2]
                ));
                String::new()
            }
            Op::RawReadU32 => {
                self.temporary(ty, &format!("zeo_raw_read_u32({first}, {})", values[1]))
            }
            Op::RawWriteU32 => {
                self.line(&format!(
                    "zeo_raw_write_u32({first}, {}, {});",
                    values[1], values[2]
                ));
                String::new()
            }
            Op::RawPtrFromAddr => {
                self.temporary(ty, &format!("(({})(uintptr_t){first})", c_type(ty)))
            }
            Op::Lease => {
                self.line(&format!("(void){first};"));
                self.temporary(ty, "{0}")
            }
            Op::RawCopy => {
                self.line(&format!(
                    "zeo_raw_copy({first}, {}, {});",
                    values[1], values[2]
                ));
                String::new()
            }
            Op::RawPtrIsNull | Op::RawIsNull => self.temporary(ty, &format!("({first} == NULL)")),
            Op::RawPtrRead => self.temporary(ty, &format!("(*{first})")),
            Op::RawPtrWrite => {
                self.line(&format!("*{first} = {};", values[1]));
                String::new()
            }
            Op::RawPtrOffset => self.temporary(ty, &format!("({first} + {})", values[1])),
            Op::RawPtrCast | Op::RawPtrFromRaw => {
                self.temporary(ty, &format!("(({}){first})", c_type(ty)))
            }
            Op::RawPtrToRaw => self.temporary(ty, &format!("((uint8_t *){first})")),
            Op::SendRaw | Op::UnwrapRaw | Op::AssumeInit => self.temporary(ty, first),
            Op::AllocExec => {
                let result = self.storage(ty);
                self.line(&format!(
                    "if (zeo_alloc_exec({first}, &{result}.payload.v0.f0)) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }}"
                ));
                result
            }
            Op::ExecSliceMut => {
                let site = self.panic_site(offset);
                self.temporary(ty, &format!("zeo_exec_slice_mut({first}, {site})"))
            }
            Op::ProtectExec => {
                let result = self.storage(ty);
                self.line(&format!(
                    "if (zeo_protect_exec({first})) {{ {result}.tag = 0; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }}"
                ));
                result
            }
            Op::FreeExec => {
                self.line(&format!("zeo_free_exec({first});"));
                String::new()
            }
            Op::RawToCallback => {
                let result = self.storage(ty);
                self.line(&format!(
                    "{{ void *zeo_raw_cb = (void *){first}; _Static_assert(sizeof(zeo_raw_cb) == sizeof({result}), \"callback and raw pointer sizes must match\"); memcpy(&{result}, &zeo_raw_cb, sizeof({result})); }}"
                ));
                result
            }
        }
    }
}

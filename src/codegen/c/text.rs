use super::{Emitter, Type};
use crate::text::Operation as Op;

impl Emitter<'_> {
    pub(super) fn text_operation(&mut self, op: Op, values: &[String], ty: Type) -> String {
        let first = &values[0];
        match op {
            Op::Validate(length) => {
                let source = if let Some(length) = length {
                    let data = if length == 0 {
                        format!("&{first}->zeo_empty")
                    } else {
                        format!("{first}->items")
                    };
                    self.temporary_c("zeo_slice", &format!("{{{data}, {length}}}"))
                } else {
                    first.clone()
                };
                let result = self.temporary(ty, "{0}");
                self.line(&format!("if (zeo_text_valid({source})) {{ {result}.payload.v0.f0 = {source}; }} else {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }}"));
                result
            }
            Op::Bytes => self.temporary(ty, first),
            Op::Length => self.temporary(ty, &format!("{first}.length")),
            Op::View | Op::CBytes => {
                self.temporary(ty, &format!("{{{first}->data, {first}->length}}"))
            }
            Op::CPointer => self.temporary(ty, &format!("{first}->data")),
            Op::Copy { terminated } | Op::CopyHeap { terminated } => {
                let result = self.temporary(ty, "{0}");
                let source = &values[1];
                let call = if matches!(op, Op::CopyHeap { .. }) {
                    format!("zeo_text_copy_heap({source}, {terminated}, &{result}.payload.v0.f0)")
                } else {
                    format!(
                        "zeo_text_copy({first}, {source}, {terminated}, &{result}.payload.v0.f0)"
                    )
                };
                self.text_result_status(&result, &call);
                result
            }
            Op::CStringInto(length) => {
                let result = self.storage(ty);
                let (data, capacity) = match length {
                    Some(0) => (format!("&{first}->zeo_empty"), "0".into()),
                    Some(length) => (format!("{first}->items"), length.to_string()),
                    None => (format!("{first}->data"), format!("{first}->length")),
                };
                let source = &values[1];
                let call = format!(
                    "zeo_text_c_string_into({data}, {capacity}, {source}, &{result}.payload.v0.f0)"
                );
                self.text_result_status(&result, &call);
                result
            }
            Op::SmallCopy(capacity) => {
                let result = self.storage(ty);
                let output = format!("{result}.payload.v0.f0");
                let source = &values[1];
                let call = format!(
                    "zeo_text_copy_small({source}, {capacity}, &{output}.heap, &{output}.length, {output}.stack)"
                );
                self.text_result_status(&result, &call);
                result
            }
            Op::SmallCPointer | Op::SmallCBytes => {
                let data = format!("({first}->heap != NULL ? {first}->heap : {first}->stack)");
                if matches!(op, Op::SmallCBytes) {
                    self.temporary(ty, &format!("{{{data}, {first}->length}}"))
                } else {
                    self.temporary(ty, &format!("(void *){data}"))
                }
            }
            Op::SmallRelease => {
                self.line(&format!("zeo_release_small({first}.heap);"));
                String::new()
            }
            Op::Release => {
                if self.program_uses_heap_text {
                    self.line(&format!("zeo_release({first});"));
                } else {
                    self.line(&format!("{first}.allocator->used = false;"));
                }
                String::new()
            }
            Op::IsAscii => self.temporary(
                ty,
                &format!("(zeo_ascii_prefix_len({first}) == {first}.length)"),
            ),
            Op::StartsWith | Op::EndsWith => {
                let needle = &values[1];
                let start = if matches!(op, Op::StartsWith) {
                    format!("{first}.data")
                } else {
                    format!("({first}.data + ({first}.length - {needle}.length))")
                };
                self.temporary(ty, &format!("(!{needle}.length || ({needle}.length <= {first}.length && !zeo_compare_bytes({start}, {needle}.data, {needle}.length)))"))
            }
            Op::Find => self.search_result(
                ty,
                &format!("zeo_index_of({first}, {})", values[1]),
                "UINTPTR_MAX",
            ),
            Op::FindByte => self.search_result(
                ty,
                &format!("zeo_find_any({first}, &{}, 1)", values[1]),
                &format!("{first}.length"),
            ),
            Op::Equals => self.temporary(ty, &format!("zeo_slices_equal({first}, {})", values[1])),
            Op::ParseI64 => {
                let result = self.temporary(ty, "{0}");
                let out_val = self.temporary_c("int64_t", "0");
                self.line(&format!(
                    "if (zeo_parse_i64({first}, &{out_val})) {{ {result}.tag = 1; {result}.payload.v1.f0 = {out_val}; }} else {{ {result}.tag = 0; }}"
                ));
                result
            }
            Op::ParseU64 => {
                let result = self.temporary(ty, "{0}");
                let out_val = self.temporary_c("uint64_t", "0");
                self.line(&format!(
                    "if (zeo_parse_u64({first}, &{out_val})) {{ {result}.tag = 1; {result}.payload.v1.f0 = {out_val}; }} else {{ {result}.tag = 0; }}"
                ));
                result
            }
        }
    }

    fn text_result_status(&mut self, result: &str, call: &str) {
        let status = self.temporary_c("uint32_t", call);
        self.line(&format!(
            "{result}.tag = ({status} != 0); if ({status} != 0) {{ {result}.payload.v1.f0.tag = {status}; }}"
        ));
    }
}

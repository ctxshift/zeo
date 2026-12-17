use super::{Emitter, Type, c_type};
use crate::memory::objects::VectorOperation as Op;

impl Emitter<'_> {
    pub(super) fn vector_storage(
        &mut self,
        op: Op,
        values: &[String],
        ty: Type,
        offset: Option<usize>,
    ) -> String {
        match op {
            Op::Fixed(length) => {
                let data = if length == 0 {
                    "NULL".to_owned()
                } else {
                    format!("{}->items", values[0])
                };
                self.temporary(ty, &format!("{{{data}, {length}, 0, false}}"))
            }
            Op::Heap(element) => {
                let slot = c_type(self.program.types.object_storage(element));
                let result = self.storage(ty);
                let capacity = &values[1];
                let data = format!("{result}_data");
                self.line(&format!("{slot} *{data} = NULL;"));
                self.line(&format!("if ({capacity} <= SIZE_MAX / sizeof({slot})) {data} = calloc({capacity} == 0 ? 1 : {capacity}, sizeof({slot}));"));
                self.line(&format!("if ({data} == NULL) {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }} else {{ {result}.tag = 0; {result}.payload.v0.f0.data = {data}; {result}.payload.v0.f0.capacity = {capacity}; {result}.payload.v0.f0.length = 0; {result}.payload.v0.f0.heap = true; }}"));
                result
            }
            Op::Grow => {
                let first = &values[0];
                let capacity = &values[1];
                let result = self.storage(ty);
                let data = format!("{result}_data");
                self.line(&format!("{result}.tag = 0;"));
                self.line(&format!("if ({capacity} > {first}->capacity) {{ if (!{first}->heap || {capacity} > SIZE_MAX / sizeof(*{first}->data)) {{ {result}.tag = 1; }} else {{ void *{data} = realloc({first}->data, {capacity} * sizeof(*{first}->data)); if ({data} == NULL) {{ {result}.tag = 1; }} else {{ {first}->data = {data}; for (uintptr_t zeo_i = {first}->capacity; zeo_i < {capacity}; ++zeo_i) {{ {first}->data[zeo_i].used = false; {first}->data[zeo_i].payload.vacant = 0; }} {first}->capacity = {capacity}; }} }} }}"));
                self.line(&format!(
                    "if ({result}.tag == 1) {result}.payload.v1.f0.tag = 0;"
                ));
                result
            }
            Op::Push(_element) => {
                let first = &values[0];
                let item = &values[1];
                let result = self.storage(ty);
                self.line(&format!("if ({first}->length == {first}->capacity) {{ {result}.tag = 1; {result}.payload.v1.f0 = {item}; }} else {{ {result}.tag = 0; {first}->data[{first}->length].payload.value = {item}; {first}->data[{first}->length].used = true; ++{first}->length; }}"));
                result
            }
            Op::Pop(_element) => {
                let first = &values[0];
                let result = self.storage(ty);
                self.line(&format!("if ({first}->length == 0) {{ {result}.tag = 0; }} else {{ --{first}->length; {result}.tag = 1; {result}.payload.v1.f0 = {first}->data[{first}->length].payload.value; {first}->data[{first}->length].used = false; {first}->data[{first}->length].payload.vacant = 0; }}"));
                result
            }
            Op::Clear => {
                let first = &values[0];
                self.line(&format!(
                    "for (uintptr_t zeo_i = 0; zeo_i < {first}->length; ++zeo_i) {{ {first}->data[zeo_i].used = false; {first}->data[zeo_i].payload.vacant = 0; }}"
                ));
                self.line(&format!("{first}->length = 0;"));
                String::new()
            }
            Op::Get { .. } => {
                let first = &values[0];
                let index = &values[1];
                if self.runtime_checks {
                    self.panic_if(
                        &format!("{index} >= {first}->length"),
                        "typed storage index out of bounds",
                        offset,
                    );
                }
                self.temporary(ty, &format!("&{first}->data[{index}].payload.value"))
            }
            Op::Length => self.temporary(ty, &format!("{}->length", values[0])),
            Op::Capacity => self.temporary(ty, &format!("{}->capacity", values[0])),
            Op::End => {
                let first = &values[0];
                self.panic_if(
                    &format!("{first}.length != 0"),
                    "vector storage still owns values",
                    offset,
                );
                self.line(&format!("if ({first}.heap) free({first}.data);"));
                String::new()
            }
            Op::CopyToRaw(_element) => {
                let first = &values[0];
                let dst = &values[1];
                self.line(&format!(
                    "for (uintptr_t zeo_i = 0; zeo_i < {first}->length; ++zeo_i) {{ {dst}[zeo_i] = {first}->data[zeo_i].payload.value; }}"
                ));
                String::new()
            }
        }
    }
}

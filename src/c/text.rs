use super::*;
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
            Op::Copy { terminated } => {
                let result = self.temporary(ty, "{0}");
                let status = self.temporary_c(
                    "uint32_t",
                    &format!(
                        "zeo_text_copy({first}, {}, {terminated}, &{result}.payload.v0.f0)",
                        values[1]
                    ),
                );
                self.line(&format!("if ({status} != 0) {{ {result}.tag = 1; {result}.payload.v1.f0.tag = {status}; }}"));
                result
            }
            Op::Release => {
                self.line(&format!("{first}.allocator->used = false;"));
                String::new()
            }
        }
    }
}

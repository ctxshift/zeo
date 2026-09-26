//! Lower trusted storage primitives without introducing allocation services.
use super::*;
use crate::memory::Operation as Op;

impl Emitter<'_> {
    pub(super) fn memory(&mut self, op: Op, arguments: &[Expression], ty: Type) -> String {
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
            return self.vector_storage(op, &values, arguments, ty);
        }
        if let Op::Heap = op {
            return self.temporary(ty, "{0}");
        }
        let first = &values[0];
        match op {
            Op::Object(_) | Op::Text(_) | Op::Vector(_) | Op::Heap => unreachable!(),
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
                    self.line(&format!(
                        "if (!{call}) zeo_memory_panic(\"Zeo panic: allocation failed\\n\");"
                    ));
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
                    self.line(&format!(
                        "if (!{call}) zeo_memory_panic(\"Zeo panic: allocation failed\\n\");"
                    ));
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
            Op::Slice { .. } => self.temporary(ty, &format!("{{{first}->data, {first}->length}}")),
            Op::Subslice => {
                self.line(&format!("if ({} > {first}.length || {} > {first}.length - {}) zeo_memory_panic(\"Zeo panic: subslice out of bounds\\n\");", values[1], values[2], values[1]));
                self.temporary(
                    ty,
                    &format!("{{{first}.data + {}, {}}}", values[1], values[2]),
                )
            }
            Op::Length => self.temporary(ty, &format!("{first}.length")),
            Op::Copy => {
                self.line(&format!("if ({}.length > {first}.length) zeo_memory_panic(\"Zeo panic: copy destination too small\\n\");", values[1]));
                self.line(&format!(
                    "if ({}.length) memmove({first}.data, {}.data, {}.length);",
                    values[1], values[1], values[1]
                ));
                String::new()
            }
            Op::Raw => self.temporary(ty, &format!("{first}->data")),
            Op::RawSlice => self.temporary(ty, &format!("(uint8_t *){first}.data")),
            Op::RawSliceMut => self.temporary(ty, &format!("(uint8_t *){first}->data")),
            Op::RawRead => self.temporary(ty, &format!("{first}[{}]", values[1])),
            Op::RawWrite => {
                self.line(&format!("{first}[{}] = {};", values[1], values[2]));
                String::new()
            }
            Op::AssumeInit => self.temporary(ty, first),
        }
    }
}

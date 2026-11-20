//! Typed C unions reserve space without constructing or copying an owner.
use super::{Emitter, Type, c_type};
use crate::memory::objects::{Kind, Operation as Op};

impl Emitter<'_> {
    pub(super) fn object_definition(&mut self, name: &str, kind: Kind, element: Type) {
        let storage = c_type(self.program.types.object_storage(element));
        let fields = match kind {
            Kind::Storage => format!(
                "bool used; union {{ unsigned char vacant; {} value; }} payload;",
                c_type(element)
            ),
            Kind::Arena | Kind::Region => format!("{storage} *data; uintptr_t capacity;"),
            Kind::Vector => {
                format!("{storage} *data; uintptr_t capacity; uintptr_t length; bool heap;")
            }
            Kind::Vacant | Kind::Owner => format!("{storage} *slot;"),
        };
        self.line(&format!("typedef struct {{ {fields} }} {name};"));
    }

    pub(super) fn region_owner(&mut self, op: Op, values: &[String], ty: Type) -> String {
        if matches!(op, Op::Storage) {
            return self.temporary(ty, "{false, {0}}");
        }
        let first = &values[0];
        match op {
            Op::Storage => unreachable!(),
            Op::Arena(length) => {
                let data = if length == 0 {
                    "0".into()
                } else {
                    format!("{first}->items")
                };
                self.temporary(ty, &format!("{{{data}, {length}}}"))
            }
            Op::Begin => self.temporary(ty, &format!("{{{first}->data, {first}->capacity}}")),
            Op::End | Op::Reset => {
                let access = if matches!(op, Op::End) { "." } else { "->" };
                self.line(&format!("for (uintptr_t zeo_slot = 0; zeo_slot < {first}{access}capacity; ++zeo_slot) {{ {first}{access}data[zeo_slot].used = false; {first}{access}data[zeo_slot].payload.vacant = 0; }}"));
                String::new()
            }
            Op::Reserve => {
                let result = self.storage(ty);
                self.line(&format!(
                    "{result}.tag = 1; {result}.payload.v1.f0.tag = 0;"
                ));
                self.line(&format!("for (uintptr_t zeo_slot = 0; zeo_slot < {first}->capacity; ++zeo_slot) {{ if (!{first}->data[zeo_slot].used) {{ {first}->data[zeo_slot].used = true; {result}.tag = 0; {result}.payload.v0.f0.slot = &{first}->data[zeo_slot]; break; }} }}"));
                result
            }
            Op::Place => {
                self.line(&format!("{first}.slot->payload.value = {};", values[1]));
                self.temporary(ty, &format!("{{{first}.slot}}"))
            }
            Op::Borrow => self.temporary(ty, &format!("&{first}->slot->payload.value")),
            Op::Take => {
                let result = self.temporary(ty, &format!("{first}.slot->payload.value"));
                self.clear_owner_slot(first);
                result
            }
            Op::Cancel => {
                self.clear_owner_slot(first);
                String::new()
            }
        }
    }

    fn clear_owner_slot(&mut self, handle: &str) {
        self.line(&format!(
            "{handle}.slot->used = false; {handle}.slot->payload.vacant = 0;"
        ));
    }
}

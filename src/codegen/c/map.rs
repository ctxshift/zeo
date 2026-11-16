use super::*;
use crate::memory::objects::MapOperation as Op;

impl Emitter<'_> {
    fn map_key_kind(&self, key: Type) -> MapKeyKind {
        match key {
            Type::Bool => MapKeyKind::Bool,
            Type::Integer(int) if int.bits <= 64 => MapKeyKind::Int64,
            Type::Integer(_) => MapKeyKind::Wide,
            _ => match self.program.types.memory_kind(key) {
                Some(crate::memory::Kind::Text) => MapKeyKind::Text,
                Some(crate::memory::Kind::String) => MapKeyKind::OwnedString,
                _ => unreachable!("validated map key type"),
            },
        }
    }

    fn map_hash_expr(&self, kind: MapKeyKind, expr: &str) -> String {
        match kind {
            MapKeyKind::Bool => format!("zeo_map_hash_u64((uint64_t)(({expr}) ? 1 : 0))"),
            MapKeyKind::Int64 => format!("zeo_map_hash_u64((uint64_t)({expr}))"),
            MapKeyKind::Wide => format!(
                "(zeo_map_hash_u64(({expr}).lo) ^ (zeo_map_hash_u64(({expr}).hi) * (uintptr_t)0x9e3779b97f4a7c15ULL))"
            ),
            MapKeyKind::Text | MapKeyKind::OwnedString => {
                format!("zeo_map_hash_bytes(({expr}).data, ({expr}).length)")
            }
        }
    }

    fn map_eq_expr(&self, kind: MapKeyKind, a: &str, b: &str) -> String {
        match kind {
            MapKeyKind::Bool | MapKeyKind::Int64 => format!("(({a}) == ({b}))"),
            MapKeyKind::Wide => format!("(({a}).lo == ({b}).lo && ({a}).hi == ({b}).hi)"),
            MapKeyKind::Text | MapKeyKind::OwnedString => {
                format!("zeo_map_bytes_eq(({a}).data, ({a}).length, ({b}).data, ({b}).length)")
            }
        }
    }

    fn emit_free_map_key(&mut self, kind: MapKeyKind, slot_key: &str) {
        match kind {
            MapKeyKind::Text => {
                self.line(&format!("free((void *)({slot_key}).data);"));
            }
            MapKeyKind::OwnedString => {
                self.line(&format!(
                    "if (({slot_key}).allocator != NULL) ({slot_key}).allocator->used = false; else free(({slot_key}).data);"
                ));
            }
            MapKeyKind::Bool | MapKeyKind::Int64 | MapKeyKind::Wide => {}
        }
    }

    pub(super) fn map_storage(
        &mut self,
        op: Op,
        values: &[String],
        _arguments: &[Expression],
        ty: Type,
    ) -> String {
        match op {
            Op::Heap { .. } => {
                let map_type = self
                    .program
                    .types
                    .result_parts(ty)
                    .expect("map.heap result type")
                    .0;
                let slot_type = format!("{}_slot", c_type(map_type));
                let result = self.storage(ty);
                let capacity = &values[1];
                let slots = format!("{result}_slots");
                self.line(&format!("{slot_type} *{slots} = NULL;"));
                self.line(&format!("bool {result}_ok = true;"));
                self.line(&format!(
                    "if ({capacity} > 0) {{ if ({capacity} > SIZE_MAX / sizeof({slot_type})) {{ {result}_ok = false; }} else {{ {slots} = calloc({capacity}, sizeof({slot_type})); if ({slots} == NULL) {result}_ok = false; }} }}"
                ));
                self.line(&format!(
                    "if (!{result}_ok) {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }} else {{ {result}.tag = 0; {result}.payload.v0.f0.slots = {slots}; {result}.payload.v0.f0.capacity = {capacity}; {result}.payload.v0.f0.length = 0; {result}.payload.v0.f0.tombstones = 0; }}"
                ));
                result
            }
            Op::Insert { key, .. } => {
                let first = &values[0];
                let key_val = &values[1];
                let val_val = &values[2];
                let key_kind = self.map_key_kind(key);
                let map_type = self
                    .program
                    .types
                    .reference_parts(_arguments[0].ty)
                    .expect("map.insert &mut HashMap")
                    .0;
                let slot_type = format!("{}_slot", c_type(map_type));
                let result = self.storage(ty);
                let hash_var = format!("{result}_hash");
                let hash_expr = self.map_hash_expr(key_kind, key_val);
                let eq_expr =
                    self.map_eq_expr(key_kind, &format!("{first}->slots[zeo_idx].key"), key_val);

                self.line(&format!("uintptr_t {hash_var} = {hash_expr};"));
                self.line(&format!("bool {result}_found = false;"));
                self.line(&format!("uintptr_t {result}_found_idx = 0;"));
                self.line(&format!(
                    "if ({first}->capacity > 0) {{ uintptr_t zeo_cap = {first}->capacity; uintptr_t zeo_start = {hash_var} % zeo_cap; for (uintptr_t zeo_p = 0; zeo_p < zeo_cap; ++zeo_p) {{ uintptr_t zeo_idx = (zeo_start + zeo_p) % zeo_cap; uint8_t zeo_st = {first}->slots[zeo_idx].state; if (zeo_st == 0) break; if (zeo_st == 1 && {eq_expr}) {{ {result}_found = true; {result}_found_idx = zeo_idx; break; }} }} }}"
                ));

                self.line(&format!("if ({result}_found) {{"));
                self.line(&format!(
                    "{result}.tag = 0; {result}.payload.v0.f0.tag = 1; {result}.payload.v0.f0.payload.v1.f0 = {first}->slots[{result}_found_idx].value; {first}->slots[{result}_found_idx].value = {val_val};"
                ));
                if key_kind == MapKeyKind::OwnedString {
                    self.emit_free_map_key(
                        key_kind,
                        &format!("{first}->slots[{result}_found_idx].key"),
                    );
                    self.line(&format!(
                        "{first}->slots[{result}_found_idx].key = {key_val};"
                    ));
                }
                self.line("} else {");

                self.line(&format!("bool {result}_alloc_ok = true;"));
                self.line(&format!(
                    "if ({first}->capacity == 0 || ({first}->length + {first}->tombstones + 1) * 4 > {first}->capacity * 3) {{"
                ));
                self.line(&format!(
                    "uintptr_t zeo_new_cap = {first}->capacity == 0 ? 8 : (({first}->length * 4 <= {first}->capacity && {first}->capacity >= 8) ? {first}->capacity : ({first}->capacity <= SIZE_MAX / 2 ? {first}->capacity * 2 : 0));"
                ));
                self.line(&format!(
                    "{slot_type} *zeo_new_slots = NULL; if (zeo_new_cap == 0 || zeo_new_cap > SIZE_MAX / sizeof({slot_type})) {{ {result}_alloc_ok = false; }} else {{ zeo_new_slots = calloc(zeo_new_cap, sizeof({slot_type})); if (zeo_new_slots == NULL) {result}_alloc_ok = false; }}"
                ));
                self.line(&format!("if ({result}_alloc_ok) {{"));
                self.line(&format!(
                    "for (uintptr_t zeo_i = 0; zeo_i < {first}->capacity; ++zeo_i) {{ if ({first}->slots[zeo_i].state == 1) {{ uintptr_t zeo_rh = {}; uintptr_t zeo_rs = zeo_rh % zeo_new_cap; for (uintptr_t zeo_rp = 0; zeo_rp < zeo_new_cap; ++zeo_rp) {{ uintptr_t zeo_ridx = (zeo_rs + zeo_rp) % zeo_new_cap; if (zeo_new_slots[zeo_ridx].state == 0) {{ zeo_new_slots[zeo_ridx] = {first}->slots[zeo_i]; break; }} }} }} }}",
                    self.map_hash_expr(key_kind, &format!("{first}->slots[zeo_i].key"))
                ));
                self.line(&format!(
                    "free({first}->slots); {first}->slots = zeo_new_slots; {first}->capacity = zeo_new_cap; {first}->tombstones = 0;"
                ));
                self.line("}");
                self.line("}");

                self.line(&format!("if (!{result}_alloc_ok) {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }} else {{"));
                if key_kind == MapKeyKind::Text {
                    self.line(&format!(
                        "uint8_t *{result}_kcopy = zeo_map_copy_bytes(({key_val}).data, ({key_val}).length); if ({result}_kcopy == NULL) {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }} else {{"
                    ));
                }
                self.line(&format!(
                    "uintptr_t zeo_cap = {first}->capacity; uintptr_t zeo_start = {hash_var} % zeo_cap; uintptr_t zeo_target = 0; for (uintptr_t zeo_p = 0; zeo_p < zeo_cap; ++zeo_p) {{ uintptr_t zeo_idx = (zeo_start + zeo_p) % zeo_cap; if ({first}->slots[zeo_idx].state != 1) {{ zeo_target = zeo_idx; break; }} }}"
                ));
                self.line(&format!(
                    "if ({first}->slots[zeo_target].state == 2) --{first}->tombstones;"
                ));
                self.line(&format!("{first}->slots[zeo_target].state = 1;"));
                if key_kind == MapKeyKind::Text {
                    self.line(&format!(
                        "{first}->slots[zeo_target].key.data = {result}_kcopy; {first}->slots[zeo_target].key.length = ({key_val}).length;"
                    ));
                } else {
                    self.line(&format!("{first}->slots[zeo_target].key = {key_val};"));
                }
                self.line(&format!(
                    "{first}->slots[zeo_target].value = {val_val}; ++{first}->length; {result}.tag = 0; {result}.payload.v0.f0.tag = 0;"
                ));
                if key_kind == MapKeyKind::Text {
                    self.line("}");
                }
                self.line("}");
                self.line("}");
                result
            }
            Op::Get { key, .. } => {
                let first = &values[0];
                let key_val = &values[1];
                let key_kind = self.map_key_kind(key);
                let result = self.storage(ty);
                let hash_expr = self.map_hash_expr(key_kind, key_val);
                let eq_expr =
                    self.map_eq_expr(key_kind, &format!("{first}->slots[zeo_idx].key"), key_val);
                self.line(&format!("{result}.tag = 0;"));
                self.line(&format!(
                    "if ({first}->capacity > 0) {{ uintptr_t zeo_cap = {first}->capacity; uintptr_t zeo_start = ({hash_expr}) % zeo_cap; for (uintptr_t zeo_p = 0; zeo_p < zeo_cap; ++zeo_p) {{ uintptr_t zeo_idx = (zeo_start + zeo_p) % zeo_cap; uint8_t zeo_st = {first}->slots[zeo_idx].state; if (zeo_st == 0) break; if (zeo_st == 1 && {eq_expr}) {{ {result}.tag = 1; {result}.payload.v1.f0 = &{first}->slots[zeo_idx].value; break; }} }} }}"
                ));
                result
            }
            Op::Remove { key, .. } => {
                let first = &values[0];
                let key_val = &values[1];
                let key_kind = self.map_key_kind(key);
                let result = self.storage(ty);
                let hash_expr = self.map_hash_expr(key_kind, key_val);
                let eq_expr =
                    self.map_eq_expr(key_kind, &format!("{first}->slots[zeo_idx].key"), key_val);
                self.line(&format!("{result}.tag = 0;"));
                self.line(&format!(
                    "if ({first}->capacity > 0) {{ uintptr_t zeo_cap = {first}->capacity; uintptr_t zeo_start = ({hash_expr}) % zeo_cap; for (uintptr_t zeo_p = 0; zeo_p < zeo_cap; ++zeo_p) {{ uintptr_t zeo_idx = (zeo_start + zeo_p) % zeo_cap; uint8_t zeo_st = {first}->slots[zeo_idx].state; if (zeo_st == 0) break; if (zeo_st == 1 && {eq_expr}) {{ {result}.tag = 1; {result}.payload.v1.f0 = {first}->slots[zeo_idx].value;"
                ));
                self.emit_free_map_key(key_kind, &format!("{first}->slots[zeo_idx].key"));
                self.line(&format!(
                    "{first}->slots[zeo_idx].state = 2; --{first}->length; ++{first}->tombstones; break; }} }} }}"
                ));
                result
            }
            Op::Contains { key } => {
                let first = &values[0];
                let key_val = &values[1];
                let key_kind = self.map_key_kind(key);
                let result = self.storage(ty);
                let hash_expr = self.map_hash_expr(key_kind, key_val);
                let eq_expr =
                    self.map_eq_expr(key_kind, &format!("{first}->slots[zeo_idx].key"), key_val);
                self.line(&format!("{result} = false;"));
                self.line(&format!(
                    "if ({first}->capacity > 0) {{ uintptr_t zeo_cap = {first}->capacity; uintptr_t zeo_start = ({hash_expr}) % zeo_cap; for (uintptr_t zeo_p = 0; zeo_p < zeo_cap; ++zeo_p) {{ uintptr_t zeo_idx = (zeo_start + zeo_p) % zeo_cap; uint8_t zeo_st = {first}->slots[zeo_idx].state; if (zeo_st == 0) break; if (zeo_st == 1 && {eq_expr}) {{ {result} = true; break; }} }} }}"
                ));
                result
            }
            Op::Length => self.temporary(ty, &format!("{}->length", values[0])),
            Op::Capacity => self.temporary(ty, &format!("{}->capacity", values[0])),
            Op::End { key, value } => {
                let first = &values[0];
                let key_kind = self.map_key_kind(key);
                if self.program.types.owns_resources(value) {
                    self.line(&format!(
                        "if ({first}.length != 0) zeo_memory_panic(\"Zeo panic: hash map still owns values\\n\");"
                    ));
                }
                if matches!(key_kind, MapKeyKind::Text | MapKeyKind::OwnedString) {
                    self.line(&format!(
                        "for (uintptr_t zeo_i = 0; zeo_i < {first}.capacity; ++zeo_i) {{ if ({first}.slots[zeo_i].state == 1) {{"
                    ));
                    self.emit_free_map_key(key_kind, &format!("{first}.slots[zeo_i].key"));
                    self.line("} }");
                }
                self.line(&format!("free({first}.slots);"));
                String::new()
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MapKeyKind {
    Bool,
    Int64,
    Wide,
    Text,
    OwnedString,
}

use super::{Emitter, Expression, Type, c_type};
use crate::memory::objects::MapOperation as Op;

impl Emitter<'_> {
    fn map_key_access(&self, mut key: Type, expr: &str) -> (MapKeyKind, String) {
        let mut access = format!("({expr})");
        loop {
            match key {
                Type::Bool => return (MapKeyKind::Bool, access),
                Type::Integer(int) if int.bits <= 64 => return (MapKeyKind::Int64, access),
                Type::Integer(_) => return (MapKeyKind::Wide, access),
                _ => match self.program.types.memory_kind(key) {
                    Some(crate::memory::Kind::Text) => return (MapKeyKind::Text, access),
                    Some(crate::memory::Kind::String) => return (MapKeyKind::OwnedString, access),
                    _ => {
                        let Type::Aggregate(agg) = key else {
                            unreachable!("validated map key type");
                        };
                        let crate::aggregate::Shape::Record { fields, .. } =
                            self.program.types.get(agg)
                        else {
                            unreachable!("validated map key type");
                        };
                        if !self.program.types.is_transparent(key) {
                            let member = self.member(key, 0);
                            access = format!("({access}.{member})");
                        }
                        key = fields[0].ty;
                    }
                },
            }
        }
    }

    fn map_hash_expr(&self, key: Type, expr: &str) -> String {
        let (kind, access) = self.map_key_access(key, expr);
        match kind {
            MapKeyKind::Bool => format!("zeo_map_hash_u64((uint64_t)(({access}) ? 1 : 0))"),
            MapKeyKind::Int64 => format!("zeo_map_hash_u64((uint64_t)({access}))"),
            MapKeyKind::Wide => format!(
                "(zeo_map_hash_u64(({access}).lo) ^ (zeo_map_hash_u64(({access}).hi) * (uintptr_t)0x9e3779b97f4a7c15ULL))"
            ),
            MapKeyKind::Text | MapKeyKind::OwnedString => {
                format!("zeo_map_hash_bytes(({access}).data, ({access}).length)")
            }
        }
    }

    fn map_eq_expr(&self, key: Type, a: &str, b: &str) -> String {
        let (kind, a_access) = self.map_key_access(key, a);
        let (_, b_access) = self.map_key_access(key, b);
        match kind {
            MapKeyKind::Bool | MapKeyKind::Int64 => format!("(({a_access}) == ({b_access}))"),
            MapKeyKind::Wide => format!(
                "(({a_access}).lo == ({b_access}).lo && ({a_access}).hi == ({b_access}).hi)"
            ),
            MapKeyKind::Text | MapKeyKind::OwnedString => {
                format!(
                    "zeo_map_bytes_eq(({a_access}).data, ({a_access}).length, ({b_access}).data, ({b_access}).length)"
                )
            }
        }
    }

    fn emit_free_map_key(&mut self, key: Type, slot_key: &str) {
        let (kind, access) = self.map_key_access(key, slot_key);
        match kind {
            MapKeyKind::Text => {
                self.line(&format!("free((void *)({access}).data);"));
            }
            MapKeyKind::OwnedString => {
                self.line(&format!(
                    "if (({access}).allocator != NULL) ({access}).allocator->used = false; else free(({access}).data);"
                ));
            }
            MapKeyKind::Bool | MapKeyKind::Int64 | MapKeyKind::Wide => {}
        }
    }

    pub(super) fn map_storage(
        &mut self,
        op: Op,
        values: &[String],
        arguments: &[Expression],
        ty: Type,
        offset: Option<usize>,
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
                let (key_kind, key_inner) = self.map_key_access(key, key_val);
                let map_type = self
                    .program
                    .types
                    .reference_parts(arguments[0].ty)
                    .expect("map.insert &mut HashMap")
                    .0;
                let slot_type = format!("{}_slot", c_type(map_type));
                let result = self.storage(ty);
                let hash_var = format!("{result}_hash");
                let hash_expr = self.map_hash_expr(key, key_val);
                let eq_expr =
                    self.map_eq_expr(key, &format!("{first}->slots[zeo_idx].key"), key_val);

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
                    self.emit_free_map_key(key, &format!("{first}->slots[{result}_found_idx].key"));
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
                    self.map_hash_expr(key, &format!("{first}->slots[zeo_i].key"))
                ));
                self.line(&format!(
                    "free({first}->slots); {first}->slots = zeo_new_slots; {first}->capacity = zeo_new_cap; {first}->tombstones = 0;"
                ));
                self.line("}");
                self.line("}");

                self.line(&format!("if (!{result}_alloc_ok) {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }} else {{"));
                if key_kind == MapKeyKind::Text {
                    self.line(&format!(
                        "uint8_t *{result}_kcopy = zeo_map_copy_bytes(({key_inner}).data, ({key_inner}).length); if ({result}_kcopy == NULL) {{ {result}.tag = 1; {result}.payload.v1.f0.tag = 0; }} else {{"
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
                    let (_, slot_inner) =
                        self.map_key_access(key, &format!("{first}->slots[zeo_target].key"));
                    self.line(&format!(
                        "{slot_inner}.data = {result}_kcopy; {slot_inner}.length = ({key_inner}).length;"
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
                let result = self.storage(ty);
                let hash_expr = self.map_hash_expr(key, key_val);
                let eq_expr =
                    self.map_eq_expr(key, &format!("{first}->slots[zeo_idx].key"), key_val);
                self.line(&format!("{result}.tag = 0;"));
                self.line(&format!(
                    "if ({first}->capacity > 0) {{ uintptr_t zeo_cap = {first}->capacity; uintptr_t zeo_start = ({hash_expr}) % zeo_cap; for (uintptr_t zeo_p = 0; zeo_p < zeo_cap; ++zeo_p) {{ uintptr_t zeo_idx = (zeo_start + zeo_p) % zeo_cap; uint8_t zeo_st = {first}->slots[zeo_idx].state; if (zeo_st == 0) break; if (zeo_st == 1 && {eq_expr}) {{ {result}.tag = 1; {result}.payload.v1.f0 = &{first}->slots[zeo_idx].value; break; }} }} }}"
                ));
                result
            }
            Op::Remove { key, .. } => {
                let first = &values[0];
                let key_val = &values[1];
                let result = self.storage(ty);
                let hash_expr = self.map_hash_expr(key, key_val);
                let eq_expr =
                    self.map_eq_expr(key, &format!("{first}->slots[zeo_idx].key"), key_val);
                self.line(&format!("{result}.tag = 0;"));
                self.line(&format!(
                    "if ({first}->capacity > 0) {{ uintptr_t zeo_cap = {first}->capacity; uintptr_t zeo_start = ({hash_expr}) % zeo_cap; for (uintptr_t zeo_p = 0; zeo_p < zeo_cap; ++zeo_p) {{ uintptr_t zeo_idx = (zeo_start + zeo_p) % zeo_cap; uint8_t zeo_st = {first}->slots[zeo_idx].state; if (zeo_st == 0) break; if (zeo_st == 1 && {eq_expr}) {{ {result}.tag = 1; {result}.payload.v1.f0 = {first}->slots[zeo_idx].value;"
                ));
                self.emit_free_map_key(key, &format!("{first}->slots[zeo_idx].key"));
                self.line(&format!(
                    "{first}->slots[zeo_idx].state = 2; --{first}->length; ++{first}->tombstones; break; }} }} }}"
                ));
                result
            }
            Op::Contains { key } => {
                let first = &values[0];
                let key_val = &values[1];
                let result = self.storage(ty);
                let hash_expr = self.map_hash_expr(key, key_val);
                let eq_expr =
                    self.map_eq_expr(key, &format!("{first}->slots[zeo_idx].key"), key_val);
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
                let (key_kind, _) = self.map_key_access(key, first);
                if self.program.types.owns_resources(value) {
                    self.panic_if(
                        &format!("{first}.length != 0"),
                        "hash map still owns values",
                        offset,
                    );
                }
                if matches!(key_kind, MapKeyKind::Text | MapKeyKind::OwnedString) {
                    self.line(&format!(
                        "for (uintptr_t zeo_i = 0; zeo_i < {first}.capacity; ++zeo_i) {{ if ({first}.slots[zeo_i].state == 1) {{"
                    ));
                    self.emit_free_map_key(key, &format!("{first}.slots[zeo_i].key"));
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

use super::*;
use crate::memory::objects::MapOperation as Op;
use crate::memory::{Kind as MemoryKind, Operation as MemoryOp};

impl Checker<'_> {
    pub(super) fn map_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let arity = match name {
            "len" | "capacity" | "end" => 1,
            "get" | "get_mut" | "remove" | "contains" => 2,
            "insert" => 3,
            "heap" if matches!(arguments.len(), 2 | 4) => arguments.len(),
            _ => {
                return Err(Diagnostic::new(token.offset, "unknown hash map operation"));
            }
        };
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong number of hash map arguments",
            ));
        }
        let mut values = Vec::new();
        let (op, ty) = match name {
            "heap" => {
                let (key, value) = if arguments.len() == 4 {
                    if !matches!(arguments[0].kind, syntax::ExpressionKind::Name)
                        || !matches!(arguments[1].kind, syntax::ExpressionKind::Name)
                    {
                        return Err(Diagnostic::new(
                            token.offset,
                            "map.heap requires key and value type names",
                        ));
                    }
                    let key = self
                        .types
                        .named(self.project, self.file, &arguments[0].token)?;
                    let value = self
                        .types
                        .named(self.project, self.file, &arguments[1].token)?;
                    (key, value)
                } else {
                    let map = expected
                        .and_then(|result| self.types.result_parts(result).map(|(value, _)| value))
                        .ok_or_else(|| {
                            Diagnostic::new(
                                token.offset,
                                "map.heap needs an expected Result<HashMap<K, V>, AllocError> type",
                            )
                        })?;
                    self.types.map_parts(map).ok_or_else(|| {
                        Diagnostic::new(
                            token.offset,
                            "map.heap needs HashMap<K, V> as its expected value",
                        )
                    })?
                };
                self.types.validate_map_key(key, token)?;
                self.types.owner_element(value, token)?;
                let offset = arguments.len() - 2;
                values.push(self.memory_reference(
                    &arguments[offset],
                    MemoryKind::HeapAllocator,
                    false,
                )?);
                values.push(self.memory_number(&arguments[offset + 1], "usize")?);
                let map = self.types.map(key, value);
                let error = self.types.allocation_error();
                (
                    Op::Heap { key, value },
                    self.types.result(map, error, token)?,
                )
            }
            _ => {
                let mutable = matches!(name, "insert" | "get_mut" | "remove");
                let map_arg = self.expression(&arguments[0])?;
                let (inner, actual_mutable) =
                    if let Some(parts) = self.types.reference_parts(map_arg.ty) {
                        parts
                    } else if name == "end" {
                        (map_arg.ty, false)
                    } else {
                        return Err(Diagnostic::new(
                            token.offset,
                            "hash map operation requires a map reference",
                        ));
                    };
                if mutable && !actual_mutable {
                    return Err(Diagnostic::new(
                        token.offset,
                        "hash map operation requires &mut HashMap",
                    ));
                }
                let Some((key, value)) = self.types.map_parts(inner) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "hash map operation requires HashMap<K, V>",
                    ));
                };
                let lookup_key = if self.types.memory_kind(key) == Some(MemoryKind::String) {
                    self.types.memory(MemoryKind::Text)
                } else {
                    key
                };
                values.push(map_arg);
                match name {
                    "insert" => {
                        let k = self.expression_with(&arguments[1], Some(key))?;
                        self.require(k.ty, key, arguments[1].span())?;
                        let v = self.expression_with(&arguments[2], Some(value))?;
                        self.require(v.ty, value, arguments[2].span())?;
                        values.push(k);
                        values.push(v);
                        let previous = self.types.optional(value, token)?;
                        let error = self.types.allocation_error();
                        (
                            Op::Insert { key, value },
                            self.types.result(previous, error, token)?,
                        )
                    }
                    "get" | "get_mut" => {
                        let k = self.expression_with(&arguments[1], Some(lookup_key))?;
                        self.require(k.ty, lookup_key, arguments[1].span())?;
                        values.push(k);
                        let reference = self.types.reference(value, mutable, token)?;
                        (
                            Op::Get {
                                mutable,
                                key,
                                value,
                            },
                            self.types.optional(reference, token)?,
                        )
                    }
                    "remove" => {
                        let k = self.expression_with(&arguments[1], Some(lookup_key))?;
                        self.require(k.ty, lookup_key, arguments[1].span())?;
                        values.push(k);
                        (
                            Op::Remove { key, value },
                            self.types.optional(value, token)?,
                        )
                    }
                    "contains" => {
                        let k = self.expression_with(&arguments[1], Some(lookup_key))?;
                        self.require(k.ty, lookup_key, arguments[1].span())?;
                        values.push(k);
                        (Op::Contains { key }, Type::Bool)
                    }
                    "len" | "capacity" => {
                        let index = Type::parse(
                            &Token {
                                text: "usize".into(),
                                ..token.clone()
                            },
                            self.project.settings.pointer_bits,
                        )?;
                        (
                            if name == "len" {
                                Op::Length
                            } else {
                                Op::Capacity
                            },
                            index,
                        )
                    }
                    "end" => {
                        if self.types.reference_parts(values[0].ty).is_some() {
                            return Err(Diagnostic::new(
                                token.offset,
                                "map.end consumes its map owner",
                            ));
                        }
                        (Op::End { key, value }, Type::Void)
                    }
                    _ => unreachable!(),
                }
            }
        };
        self.region_value(MemoryOp::Map(op), values, ty)
    }
}

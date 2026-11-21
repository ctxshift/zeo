use super::{Checker, Diagnostic, Expression, Result, Token, Type, syntax};
use crate::memory::objects::{Kind as ObjectKind, VectorOperation as Op};
use crate::memory::{Kind as MemoryKind, Operation as MemoryOp};

impl Checker<'_> {
    pub(super) fn vector_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let arity = match name {
            "fixed" | "pop" | "clear" | "len" | "capacity" | "end" => 1,
            "grow" | "push" | "get" | "get_mut" | "copy_to_raw" => 2,
            "heap" if matches!(arguments.len(), 2 | 3) => arguments.len(),
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    "unknown typed storage operation",
                ));
            }
        };
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong number of typed storage arguments",
            ));
        }
        if name == "copy_to_raw" && self.unsafe_depth == 0 {
            return Err(Diagnostic::new(
                token.offset,
                "intrinsic.storage.copy_to_raw requires an unsafe block",
            ));
        }
        let mut values = Vec::new();
        let (op, ty) = match name {
            "fixed" => {
                let backing = self.expression(&arguments[0])?;
                let Some((array, true)) = self.types.reference_parts(backing.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "storage.fixed requires &mut [OwnerStorage<T>; N]",
                    ));
                };
                let (slot, length) = self.array_element(array, token)?;
                let Some((ObjectKind::Storage, element)) = self.types.object_parts(slot) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "storage.fixed requires OwnerStorage slots",
                    ));
                };
                values.push(backing);
                (
                    Op::Fixed(length),
                    self.types.object(ObjectKind::Vector, element),
                )
            }
            "heap" => {
                let element = if arguments.len() == 3 {
                    self.memory_type_arg(
                        &arguments[0],
                        token,
                        "storage.heap requires an element type name",
                    )?
                } else {
                    let vector = expected
                        .and_then(|result| self.types.result_parts(result).map(|(value, _)| value))
                        .ok_or_else(|| Diagnostic::new(token.offset, "storage.heap needs an expected Result<VectorStorage<T>, AllocError> type"))?;
                    self.types
                        .object_parts(vector)
                        .and_then(|(kind, element)| (kind == ObjectKind::Vector).then_some(element))
                        .ok_or_else(|| {
                            Diagnostic::new(
                                token.offset,
                                "storage.heap needs VectorStorage<T> as its expected value",
                            )
                        })?
                };
                self.types.owner_element(element, token)?;
                let offset = arguments.len() - 2;
                values.push(self.memory_reference(
                    &arguments[offset],
                    MemoryKind::HeapAllocator,
                    false,
                )?);
                values.push(self.memory_number(&arguments[offset + 1], "usize")?);
                let vector = self.types.object(ObjectKind::Vector, element);
                let error = self.types.allocation_error();
                (Op::Heap(element), self.types.result(vector, error, token)?)
            }
            _ => {
                let mutable = matches!(name, "grow" | "push" | "pop" | "clear" | "get_mut");
                let value = self.expression(&arguments[0])?;
                let (inner, actual_mutable) =
                    if let Some(parts) = self.types.reference_parts(value.ty) {
                        parts
                    } else if name == "end" {
                        (value.ty, false)
                    } else {
                        return Err(Diagnostic::new(
                            token.offset,
                            "typed storage operation requires a vector reference",
                        ));
                    };
                if mutable && !actual_mutable {
                    return Err(Diagnostic::new(
                        token.offset,
                        "typed storage operation requires &mut VectorStorage",
                    ));
                }
                let Some((ObjectKind::Vector, element)) = self.types.object_parts(inner) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "typed storage operation requires VectorStorage<T>",
                    ));
                };
                values.push(value);
                match name {
                    "grow" => {
                        values.push(self.memory_number(&arguments[1], "usize")?);
                        let error = self.types.allocation_error();
                        (Op::Grow, self.types.result(Type::Void, error, token)?)
                    }
                    "push" => {
                        let item = self.expression_with(&arguments[1], Some(element))?;
                        self.require(item.ty, element, arguments[1].span())?;
                        values.push(item);
                        (
                            Op::Push(element),
                            self.types.result(Type::Void, element, token)?,
                        )
                    }
                    "pop" => (Op::Pop(element), self.types.optional(element, token)?),
                    "clear" => {
                        if self.types.owns_resources(element) || self.types.contains_result(element)
                        {
                            return Err(Diagnostic::new(
                                token.offset,
                                "storage.clear requires an element type without owned resources or pending Results",
                            ));
                        }
                        (Op::Clear, Type::Void)
                    }
                    "get" | "get_mut" => {
                        values.push(self.memory_number(&arguments[1], "usize")?);
                        let reference = self.types.reference(element, mutable, token)?;
                        (Op::Get { mutable, element }, reference)
                    }
                    "copy_to_raw" => {
                        self.require_copy_value(element, token)?;
                        let (dst, dst_element) = self.raw_ptr_arg(&arguments[1], token)?;
                        self.require(dst_element, element, arguments[1].span())?;
                        values.push(dst);
                        (Op::CopyToRaw(element), Type::Void)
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
                                "storage.end consumes its vector owner",
                            ));
                        }
                        (Op::End, Type::Void)
                    }
                    _ => unreachable!(),
                }
            }
        };
        Ok(self.region_value(MemoryOp::Vector(op), values, ty))
    }
}

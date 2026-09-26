//! Type and lifetime contracts for explicit byte-storage operations.
use super::*;
use crate::memory::{Kind, Operation as Op};

impl Checker<'_> {
    pub(super) fn memory_number(
        &mut self,
        value: &syntax::Expression,
        name: &str,
    ) -> Result<Expression> {
        let ty = Type::parse(
            &Token {
                text: name.into(),
                ..value.token.clone()
            },
            self.project.settings.pointer_bits,
        )?;
        let checked = self.expression_with(value, Some(ty))?;
        self.require(checked.ty, ty, value.span())?;
        Ok(checked)
    }

    pub(super) fn memory_reference(
        &mut self,
        value: &syntax::Expression,
        kind: Kind,
        mutable: bool,
    ) -> Result<Expression> {
        let checked = self.expression(value)?;
        let ty = self.types.memory(kind);
        if self.types.reference_parts(checked.ty) != Some((ty, mutable)) {
            return Err(Diagnostic::new(
                value.token.offset,
                format!(
                    "expected &{}{}",
                    if mutable { "mut " } else { "" },
                    kind.name()
                ),
            ));
        }
        Ok(checked)
    }

    pub(super) fn memory_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let arity = match name {
            "allocate"
            | "allocate_or_panic"
            | "allocate_heap"
            | "allocate_heap_or_panic"
            | "resize"
            | "raw_write"
            | "subslice"
            | "subslice_mut" => 3,
            "allocate_uninit" | "allocate_uninit_or_panic" | "raw_read" | "copy" => 2,
            "fixed" | "end" | "release" | "slice" | "slice_mut" | "len" | "raw" | "raw_slice"
            | "raw_slice_mut" | "assume_init" => 1,
            "heap" => 0,
            _ => return Err(Diagnostic::new(token.offset, "unknown memory operation")),
        };
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong number of memory operation arguments",
            ));
        }
        if matches!(
            name,
            "raw_read" | "raw_write" | "raw_slice" | "raw_slice_mut" | "assume_init"
        ) && self.unsafe_depth == 0
        {
            return Err(Diagnostic::new(
                token.offset,
                "raw access and initialization assertions require an unsafe block and a valid storage contract",
            ));
        }
        let mut values = Vec::new();
        let (op, ty) = match name {
            "heap" => (Op::Heap, self.types.memory(Kind::HeapAllocator)),
            "fixed" => {
                let value = self.expression(&arguments[0])?;
                let Some((array, true)) = self.types.reference_parts(value.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "fixed allocator requires an exclusive reference to a byte array",
                    ));
                };
                let (element, length) = self.array_element(array, token)?;
                self.require(element, byte(), arguments[0].span())?;
                values.push(value);
                (Op::Fixed(length), self.types.memory(Kind::FixedAllocator))
            }
            "allocate" | "allocate_or_panic" | "allocate_uninit" | "allocate_uninit_or_panic" => {
                values.push(self.memory_reference(&arguments[0], Kind::FixedAllocator, true)?);
                values.push(self.memory_number(&arguments[1], "usize")?);
                let initialized = !name.contains("uninit");
                if initialized {
                    values.push(self.memory_number(&arguments[2], "u8")?);
                }
                let panic = name.ends_with("or_panic");
                let buffer = self.types.memory(if initialized {
                    Kind::Buffer
                } else {
                    Kind::UninitBuffer
                });
                let ty = if panic {
                    buffer
                } else {
                    let error = self.types.allocation_error();
                    self.types.result(buffer, error, token)?
                };
                (Op::Allocate { initialized, panic }, ty)
            }
            "allocate_heap" | "allocate_heap_or_panic" => {
                values.push(self.memory_reference(&arguments[0], Kind::HeapAllocator, false)?);
                values.push(self.memory_number(&arguments[1], "usize")?);
                values.push(self.memory_number(&arguments[2], "u8")?);
                let panic = name.ends_with("or_panic");
                let buffer = self.types.memory(Kind::Buffer);
                let ty = if panic {
                    buffer
                } else {
                    let error = self.types.allocation_error();
                    self.types.result(buffer, error, token)?
                };
                (Op::HeapAllocate { panic }, ty)
            }
            "resize" => {
                values.push(self.memory_reference(&arguments[0], Kind::Buffer, true)?);
                values.push(self.memory_number(&arguments[1], "usize")?);
                values.push(self.memory_number(&arguments[2], "u8")?);
                let error = self.types.allocation_error();
                (Op::Resize, self.types.result(Type::Void, error, token)?)
            }
            "end" | "release" | "assume_init" => {
                let value = self.expression(&arguments[0])?;
                let kind = self.types.memory_kind(value.ty);
                let valid = match name {
                    "end" => matches!(kind, Some(Kind::FixedAllocator | Kind::HeapAllocator)),
                    "assume_init" => kind == Some(Kind::UninitBuffer),
                    _ => matches!(kind, Some(Kind::Buffer | Kind::UninitBuffer)),
                };
                if !valid {
                    return Err(Diagnostic::new(
                        token.offset,
                        "memory operation requires the corresponding resource owner",
                    ));
                }
                values.push(value);
                match name {
                    "end" => (Op::End, Type::Void),
                    "release" => (Op::Release, Type::Void),
                    _ => (Op::AssumeInit, self.types.memory(Kind::Buffer)),
                }
            }
            "slice" | "slice_mut" => {
                let mutable = name == "slice_mut";
                values.push(self.memory_reference(&arguments[0], Kind::Buffer, mutable)?);
                (
                    Op::Slice { mutable },
                    self.types
                        .memory(if mutable { Kind::SliceMut } else { Kind::Slice }),
                )
            }
            "subslice" | "subslice_mut" => {
                let source = self.expression(&arguments[0])?;
                let mutable = name == "subslice_mut";
                let expected = if mutable { Kind::SliceMut } else { Kind::Slice };
                if self.types.memory_kind(source.ty) != Some(expected) {
                    return Err(Diagnostic::new(
                        token.offset,
                        if mutable {
                            "mem.subslice_mut requires SliceMut"
                        } else {
                            "mem.subslice requires an immutable checked Slice"
                        },
                    ));
                }
                values.push(source);
                values.push(self.memory_number(&arguments[1], "usize")?);
                values.push(self.memory_number(&arguments[2], "usize")?);
                (Op::Subslice, self.types.memory(expected))
            }
            "len" => {
                let place = self.read_place(&arguments[0], false)?;
                if !matches!(
                    self.types.memory_kind(place.ty),
                    Some(Kind::Slice | Kind::SliceMut)
                ) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.len requires a checked slice",
                    ));
                }
                values.push(place);
                (Op::Length, index_type(self.project.settings.pointer_bits))
            }
            "copy" => {
                let destination = self.expression(&arguments[0])?;
                let source = self.expression(&arguments[1])?;
                if self.types.memory_kind(destination.ty) != Some(Kind::SliceMut)
                    || self.types.memory_kind(source.ty) != Some(Kind::Slice)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.copy requires SliceMut and Slice",
                    ));
                }
                values.push(destination);
                values.push(source);
                (Op::Copy, Type::Void)
            }
            "raw" => {
                let value = self.expression(&arguments[0])?;
                let valid = self
                    .types
                    .reference_parts(value.ty)
                    .is_some_and(|(inner, mutable)| {
                        mutable
                            && matches!(
                                self.types.memory_kind(inner),
                                Some(Kind::Buffer | Kind::UninitBuffer)
                            )
                    });
                if !valid {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.raw requires &mut Buffer or &mut UninitBuffer",
                    ));
                }
                values.push(value);
                (Op::Raw, self.types.memory(Kind::RawPointer))
            }
            "raw_slice" => {
                let value = self.expression(&arguments[0])?;
                if self.types.memory_kind(value.ty) != Some(Kind::Slice) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.raw_slice requires Slice",
                    ));
                }
                values.push(value);
                (Op::RawSlice, self.types.memory(Kind::RawPointer))
            }
            "raw_slice_mut" => {
                values.push(self.memory_reference(&arguments[0], Kind::SliceMut, false)?);
                (Op::RawSliceMut, self.types.memory(Kind::RawPointer))
            }
            "raw_read" | "raw_write" => {
                let value = self.expression(&arguments[0])?;
                if self.types.memory_kind(value.ty) != Some(Kind::RawPointer) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "raw operation requires a RawPointer",
                    ));
                }
                values.push(value);
                values.push(self.memory_number(&arguments[1], "usize")?);
                if name == "raw_write" {
                    values.push(self.memory_number(&arguments[2], "u8")?);
                    (Op::RawWrite, Type::Void)
                } else {
                    (Op::RawRead, byte())
                }
            }
            _ => unreachable!(),
        };
        let loan = if !matches!(op, Op::Heap) && self.types.carries_borrow(ty) {
            let source = self
                .reference_origin(&values[0])
                .expect("memory source capability");
            Some(self.combine_loans(
                vec![source],
                !matches!(op, Op::HeapAllocate { .. })
                    && (self.types.owns_resources(ty) || self.types.exclusive_reference(ty)),
            ))
        } else {
            None
        };
        let value = Expression {
            ty,
            kind: ExpressionKind::Memory(op, values),
        };
        Ok(if let Some(loan) = loan {
            self.attach_loan(value, loan)
        } else {
            value
        })
    }

    pub(super) fn slice_place(
        &mut self,
        base: &syntax::Expression,
        index: &syntax::Expression,
        token: &Token,
    ) -> Result<Place> {
        let value = self.read_place(base, false)?;
        let value = self.reference_value(value)?;
        let loan = self.reference_origin(&value).expect("checked slice origin");
        let binding = if let Some(origin) = loan.origins.first() {
            let id = match origin.root {
                borrow::Root::Local(id) | borrow::Root::Parameter(id) => id,
                borrow::Root::Static(id) => statics::binding_id(id),
            };
            self.binding_by_id(id)
                .ok_or_else(|| Diagnostic::new(token.offset, "slice outlives its storage"))?
        } else {
            // Literal-backed slices borrow static source storage, with no local origin.
            self.place(base)?.binding
        };
        let index = self.memory_number(index, "usize")?;
        Ok(Place {
            expression: Expression {
                ty: byte(),
                kind: ExpressionKind::SliceIndex(Box::new(value), Box::new(index)),
            },
            binding,
            path: Vec::new(),
            dynamic: true,
            borrowed: Some(loan),
        })
    }
}

fn byte() -> Type {
    Type::Integer(crate::arithmetic::integer::Integer {
        signed: false,
        bits: 8,
        index: false,
    })
}
fn index_type(pointer_bits: u8) -> Type {
    Type::Integer(crate::arithmetic::integer::Integer {
        signed: false,
        bits: pointer_bits,
        index: true,
    })
}

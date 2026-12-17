use super::comptime_values::ComptimeEval;
use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::constants::Data;
use crate::memory::Kind;
use crate::text::Operation as Op;

impl Checker<'_> {
    pub(super) fn text_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let arity = match name {
            "c_string_small" if args.len() == 3 => 3,
            "copy" | "c_string" | "copy_heap" | "c_string_heap" | "c_string_into" | "equals"
            | "starts_with" | "ends_with" | "find" | "find_byte" | "c_string_small" => 2,
            _ => 1,
        };
        if args.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong text operation argument count",
            ));
        }
        let mut values = Vec::new();
        let text = self.types.memory(Kind::Text);
        let (op, ty) = match name {
            "validate" => {
                let input = self.expression(&args[0])?;
                let length = if self.types.memory_kind(input.ty) == Some(Kind::Slice) {
                    None
                } else {
                    let Some((array, false)) = self.types.reference_parts(input.ty) else {
                        return Err(Diagnostic::new(
                            token.offset,
                            "text validation requires Slice or a shared byte-array reference",
                        ));
                    };
                    let (element, length) = self.array_element(array, token)?;
                    if element
                        != Type::parse(
                            &Token {
                                text: "u8".into(),
                                ..token.clone()
                            },
                            self.project.settings.pointer_bits,
                        )?
                    {
                        return Err(Diagnostic::new(
                            token.offset,
                            "text validation requires bytes",
                        ));
                    }
                    Some(length)
                };
                values.push(input);
                let error = self.types.text_error();
                (Op::Validate(length), self.types.result(text, error, token)?)
            }
            "bytes" | "len" | "is_ascii" => {
                let input = self.expression(&args[0])?;
                self.require(input.ty, text, args[0].span())?;
                values.push(input);
                match name {
                    "is_ascii" => (Op::IsAscii, Type::Bool),
                    "bytes" => (Op::Bytes, self.types.memory(Kind::Slice)),
                    _ => (
                        Op::Length,
                        super::memory::index_type(self.project.settings.pointer_bits),
                    ),
                }
            }
            "copy" | "c_string" | "copy_heap" | "c_string_heap" => {
                let heap = matches!(name, "copy_heap" | "c_string_heap");
                let allocator = if heap {
                    Kind::HeapAllocator
                } else {
                    Kind::FixedAllocator
                };
                values.push(self.memory_reference(&args[0], allocator, !heap)?);
                let input = self.expression(&args[1])?;
                self.require(input.ty, text, args[1].span())?;
                values.push(input);
                let terminated = matches!(name, "c_string" | "c_string_heap");
                let owner = self.types.memory(if terminated {
                    Kind::CString
                } else {
                    Kind::String
                });
                let error = self.types.text_error();
                (
                    if heap {
                        Op::CopyHeap { terminated }
                    } else {
                        Op::Copy { terminated }
                    },
                    self.types.result(owner, error, token)?,
                )
            }
            "c_string_into" => {
                let destination = self.expression(&args[0])?;
                let invalid_destination = || {
                    Diagnostic::new(
                        args[0].token.offset,
                        "text.c_string_into requires &mut [u8; N] or &mut SliceMut",
                    )
                };
                let Some((inner, true)) = self.types.reference_parts(destination.ty) else {
                    return Err(invalid_destination());
                };
                let length = if self.types.memory_kind(inner) == Some(Kind::SliceMut) {
                    None
                } else {
                    let (element, length) = self
                        .array_element(inner, token)
                        .map_err(|_| invalid_destination())?;
                    if element
                        != Type::parse(
                            &Token {
                                text: "u8".into(),
                                ..token.clone()
                            },
                            self.project.settings.pointer_bits,
                        )?
                    {
                        return Err(invalid_destination());
                    }
                    Some(length)
                };
                values.push(destination);
                let input = self.expression(&args[1])?;
                self.require(input.ty, text, args[1].span())?;
                values.push(input);
                let output = self.types.memory(Kind::Slice);
                let error = self.types.text_error();
                (
                    Op::CStringInto(length),
                    self.types.result(output, error, token)?,
                )
            }
            "c_string_small" => {
                let error = self.types.text_error();
                let offset = args.len() - 2;
                let capacity = if offset == 1 {
                    let checked = self.memory_number(&args[0], "usize")?;
                    match self.eval_comptime_expr(&checked) {
                        ComptimeEval::Known(Data::Integer(capacity)) => {
                            crate::constants::integer_length(
                                &capacity.to_string(),
                                &args[0].token,
                                self.project.settings.pointer_bits,
                            )?
                        }
                        ComptimeEval::Abstract => 1,
                        _ => {
                            return Err(Diagnostic::new(
                                args[0].token.offset,
                                "text.c_string_small capacity must be a compile-time usize",
                            ));
                        }
                    }
                } else {
                    expected
                        .and_then(|ty| self.types.result_parts(ty))
                        .filter(|(_, err)| *err == error)
                        .and_then(|(value, _)| self.types.small_c_string_capacity(value))
                        .ok_or_else(|| Diagnostic::new(
                            token.offset,
                            "text.c_string_small requires a capacity argument or an expected Result<SmallCString<N>, TextError>",
                        ))?
                };
                let owner = self.types.small_c_string(capacity, &args[0].token)?;
                values.push(self.memory_reference(&args[offset], Kind::HeapAllocator, false)?);
                let input = self.expression(&args[offset + 1])?;
                self.require(input.ty, text, args[offset + 1].span())?;
                values.push(input);
                (
                    Op::SmallCopy(capacity),
                    self.types.result(owner, error, token)?,
                )
            }
            "view" => {
                values.push(self.memory_reference(&args[0], Kind::String, false)?);
                (Op::View, text)
            }
            "c_bytes" | "c_ptr" => {
                let input = self.expression(&args[0])?;
                let small = match self.types.reference_parts(input.ty) {
                    Some((inner, false)) if self.types.small_c_string_capacity(inner).is_some() => {
                        true
                    }
                    Some((inner, false))
                        if self.types.memory_kind(inner) == Some(Kind::CString) =>
                    {
                        false
                    }
                    _ => {
                        return Err(Diagnostic::new(
                            args[0].token.offset,
                            "expected &CString or &SmallCString<N>",
                        ));
                    }
                };
                values.push(input);
                match (name, small) {
                    ("c_bytes", false) => (Op::CBytes, self.types.memory(Kind::Slice)),
                    ("c_bytes", true) => (Op::SmallCBytes, self.types.memory(Kind::Slice)),
                    (_, false) => (Op::CPointer, self.types.memory(Kind::RawPointer)),
                    (_, true) => (Op::SmallCPointer, self.types.memory(Kind::RawPointer)),
                }
            }
            "release" => {
                let input = self.expression(&args[0])?;
                let op = if self.types.small_c_string_capacity(input.ty).is_some() {
                    Op::SmallRelease
                } else if matches!(
                    self.types.memory_kind(input.ty),
                    Some(Kind::String | Kind::CString)
                ) {
                    Op::Release
                } else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "text.release requires an owned string",
                    ));
                };
                values.push(input);
                (op, Type::Void)
            }
            "equals" | "starts_with" | "ends_with" | "find" | "find_byte" => {
                let a = self.expression(&args[0])?;
                self.require(a.ty, text, args[0].span())?;
                values.push(a);
                if name == "find_byte" {
                    values.push(self.memory_number(&args[1], "u8")?);
                } else {
                    let b = self.expression(&args[1])?;
                    self.require(b.ty, text, args[1].span())?;
                    values.push(b);
                }
                match name {
                    "starts_with" => (Op::StartsWith, Type::Bool),
                    "ends_with" => (Op::EndsWith, Type::Bool),
                    "equals" => (Op::Equals, Type::Bool),
                    _ => {
                        let index = super::memory::index_type(self.project.settings.pointer_bits);
                        (
                            if name == "find" {
                                Op::Find
                            } else {
                                Op::FindByte
                            },
                            self.types.optional(index, token)?,
                        )
                    }
                }
            }
            "parse_i64" => {
                let input = self.expression(&args[0])?;
                self.require(input.ty, text, args[0].span())?;
                values.push(input);
                let i64_ty = Type::parse(
                    &Token {
                        text: "i64".into(),
                        ..token.clone()
                    },
                    self.project.settings.pointer_bits,
                )?;
                (Op::ParseI64, self.types.optional(i64_ty, token)?)
            }
            "parse_u64" => {
                let input = self.expression(&args[0])?;
                self.require(input.ty, text, args[0].span())?;
                values.push(input);
                let u64_ty = Type::parse(
                    &Token {
                        text: "u64".into(),
                        ..token.clone()
                    },
                    self.project.settings.pointer_bits,
                )?;
                (Op::ParseU64, self.types.optional(u64_ty, token)?)
            }
            _ => return Err(Diagnostic::new(token.offset, "unknown text operation")),
        };
        let loan = if self.types.carries_borrow(ty) {
            let source = self
                .reference_origin(&values[0])
                .expect("text storage origin");
            let mutable = !matches!(op, Op::CopyHeap { .. } | Op::SmallCopy(_))
                && self.types.owns_resources(ty);
            let loan = self.combine_loans(vec![source], mutable);
            Some(if matches!(op, Op::CStringInto(_)) {
                self.payload_loan(loan, ty)
            } else {
                loan
            })
        } else {
            None
        };
        let result = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Memory(crate::memory::Operation::Text(op), values),
        };
        Ok(if let Some(loan) = loan {
            self.attach_loan(result, loan)
        } else {
            result
        })
    }
}

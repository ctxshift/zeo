use super::{Checker, Diagnostic, Expression, ExpressionKind, Result, Token, Type, syntax};
use crate::memory::Kind;
use crate::text::Operation as Op;

impl Checker<'_> {
    pub(super) fn text_operation(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        let arity = if matches!(
            name,
            "copy"
                | "c_string"
                | "copy_heap"
                | "c_string_heap"
                | "equals"
                | "starts_with"
                | "ends_with"
                | "find"
                | "find_byte"
        ) {
            2
        } else {
            1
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
            "view" | "c_bytes" | "c_ptr" => {
                values.push(self.memory_reference(
                    &args[0],
                    if name == "view" {
                        Kind::String
                    } else {
                        Kind::CString
                    },
                    false,
                )?);
                match name {
                    "view" => (Op::View, text),
                    "c_bytes" => (Op::CBytes, self.types.memory(Kind::Slice)),
                    _ => (Op::CPointer, self.types.memory(Kind::RawPointer)),
                }
            }
            "release" => {
                let input = self.expression(&args[0])?;
                if !matches!(
                    self.types.memory_kind(input.ty),
                    Some(Kind::String | Kind::CString)
                ) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "text.release requires an owned string",
                    ));
                }
                values.push(input);
                (Op::Release, Type::Void)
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
            let mutable = !matches!(op, Op::CopyHeap { .. }) && self.types.owns_resources(ty);
            Some(self.combine_loans(vec![source], mutable))
        } else {
            None
        };
        let result = Expression {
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

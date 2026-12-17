//! Type and lifetime contracts for explicit byte-storage operations.
use super::expressions::ValueOrPlace;
use super::{
    Checker, Diagnostic, Expression, ExpressionKind, Place, Result, Token, Type, borrow, statics,
    syntax,
};
use crate::memory::{Kind, Operation as Op};

macro_rules! memory_operations {
    ($($arity:literal => [$($name:literal),+ $(,)?]),+ $(,)?) => {
        pub(crate) const MEM_OPERATIONS: &[&str] = &[$($($name,)+)+];

        fn memory_arity(name: &str) -> Option<usize> {
            match name {
                $($($name)|+ => Some($arity),)+
                _ => None,
            }
        }
    };
}

memory_operations! {
    5 => [
        "find_any_byte4",
    ],
    4 => [
        "find_any_byte3",
    ],
    3 => [
        "find_any_byte2",
        "allocate",
        "allocate_or_panic",
        "allocate_heap",
        "allocate_heap_or_panic",
        "resize",
        "raw_write",
        "raw_copy",
        "raw_write_usize",
        "raw_write_u64",
        "raw_write_u32",
        "subslice",
        "subslice_mut",
        "slice_from_raw",
        "slice_mut_from_raw",
    ],
    2 => [
        "allocate_uninit",
        "allocate_uninit_or_panic",
        "raw_read",
        "raw_read_usize",
        "raw_read_u64",
        "raw_read_u32",
        "raw_ptr_from_addr",
        "raw_ptr_write",
        "raw_ptr_offset",
        "raw_ptr_cast",
        "raw_ptr_from_raw",
        "ref_from_raw",
        "mut_from_raw",
        "borrow_slice_raw",
        "borrow_slice_raw_mut",
        "slice_as_raw_ptr",
        "slice_mut_as_raw_ptr",
        "raw_to_callback",
        "copy",
        "slices_equal",
        "index_of",
        "cmp",
        "fill",
        "find_byte",
        "split_at",
        "split_at_mut",
    ],
    1 => [
        "fixed",
        "end",
        "release",
        "slice",
        "slice_mut",
        "slice_from_array",
        "slice_mut_from_array",
        "slice_as_const",
        "slice_as_mut",
        "len",
        "raw",
        "raw_slice",
        "raw_slice_mut",
        "raw_ref",
        "raw_ref_mut",
        "raw_from_addr",
        "raw_addr",
        "raw_is_null",
        "lease",
        "lease_mut",
        "raw_ptr_addr",
        "raw_ptr_null",
        "raw_ptr_is_null",
        "raw_ptr_read",
        "raw_ptr_to_raw",
        "borrow_raw",
        "borrow_raw_mut",
        "assume_init",
        "alloc_exec",
        "exec_ptr",
        "exec_slice_mut",
        "protect_exec",
        "free_exec",
        "size_of",
        "align_of",
        "ascii_prefix_len",
    ],
    0 => [
        "heap",
        "raw_null",
    ],
}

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

    pub(super) fn memory_type_arg(
        &mut self,
        expr: &syntax::Expression,
        token: &Token,
        message: &str,
    ) -> Result<Type> {
        let ty = match &expr.kind {
            syntax::ExpressionKind::Type(ty_expr) => self.resolve_local_type(ty_expr)?,
            syntax::ExpressionKind::Name => {
                self.types.named(self.project, self.file, &expr.token)?
            }
            syntax::ExpressionKind::Specialize(base, args)
                if matches!(base.kind, syntax::ExpressionKind::Name) =>
            {
                let mut type_args = Vec::with_capacity(args.len());
                for arg in args {
                    match arg {
                        syntax::GenericArgument::Type(ty) => type_args.push(ty.clone()),
                        syntax::GenericArgument::Value(value)
                            if matches!(
                                value.kind,
                                syntax::ExpressionKind::Name | syntax::ExpressionKind::Literal
                            ) =>
                        {
                            type_args.push(syntax::TypeExpr {
                                token: value.token.clone(),
                                kind: syntax::TypeKind::Name,
                            });
                        }
                        syntax::GenericArgument::Value(_) => {
                            return Err(Diagnostic::new(token.offset, message));
                        }
                    }
                }
                let type_expr = syntax::TypeExpr {
                    token: base.token.clone(),
                    kind: syntax::TypeKind::Applied(type_args),
                };
                self.resolve_local_type(&type_expr)?
            }
            _ => return Err(Diagnostic::new(token.offset, message)),
        };
        self.types.value_type(ty, &expr.token)?;
        Ok(ty)
    }

    fn with_temporary_lease_loans<T>(
        &mut self,
        lease_arg: &syntax::Expression,
        lease_kind: Kind,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<(Expression, T)> {
        let expected = self.types.memory(lease_kind);
        let loan_depth = self.temporary_loans.len();
        let result = (|| -> Result<(Expression, T)> {
            let lease = self.expression_with(lease_arg, Some(expected))?;
            self.require(lease.ty, expected, lease_arg.span())?;
            if let Some(loan) = self.reference_origin(&lease) {
                self.temporary_loans.push(loan);
            }
            let rest = f(self)?;
            Ok((lease, rest))
        })();
        self.temporary_loans.truncate(loan_depth);
        result
    }

    pub(super) fn raw_ptr_arg(
        &mut self,
        expr: &syntax::Expression,
        token: &Token,
    ) -> Result<(Expression, Type)> {
        let value = self.expression(expr)?;
        let Some(element) = self.types.raw_ptr_element(value.ty) else {
            return Err(Diagnostic::new(
                token.offset,
                "typed raw pointer operation requires RawPtr<T>",
            ));
        };
        Ok((value, element))
    }

    fn raw_slice_data_arg(
        &mut self,
        expr: &syntax::Expression,
        op_name: &str,
        token: &Token,
    ) -> Result<(Expression, Type)> {
        let ptr = self.expression(expr)?;
        if self.types.memory_kind(ptr.ty) == Some(Kind::RawPointer) {
            Ok((ptr, byte()))
        } else if let Some(element) = self.types.raw_ptr_element(ptr.ty) {
            Ok((ptr, element))
        } else {
            Err(Diagnostic::new(
                token.offset,
                format!("mem.{op_name} requires a RawPointer or RawPtr<T>"),
            ))
        }
    }

    pub(super) fn require_copy_value(&self, ty: Type, token: &Token) -> Result<()> {
        if self.types.owns_resources(ty) || self.types.carries_borrow(ty) {
            return Err(Diagnostic::new(
                token.offset,
                "typed raw pointer read/write requires a copyable value type without owned resources or borrows",
            ));
        }
        Ok(())
    }

    pub(super) fn callback_type_arg(
        &mut self,
        expr: &syntax::Expression,
        token: &Token,
        operation: &str,
    ) -> Result<Type> {
        let ty = match &expr.kind {
            syntax::ExpressionKind::Type(ty_expr) => self.resolve_local_type(ty_expr)?,
            syntax::ExpressionKind::Specialize(base, args)
                if matches!(base.kind, syntax::ExpressionKind::Name) =>
            {
                let mut type_args = Vec::with_capacity(args.len());
                for arg in args {
                    match arg {
                        syntax::GenericArgument::Type(ty) => type_args.push(ty.clone()),
                        syntax::GenericArgument::Value(_) => {
                            return Err(Diagnostic::new(
                                token.offset,
                                format!("{operation} requires a Callback<A..., R> type argument"),
                            ));
                        }
                    }
                }
                let type_expr = syntax::TypeExpr {
                    token: base.token.clone(),
                    kind: syntax::TypeKind::Applied(type_args),
                };
                self.types.resolve(self.project, self.file, &type_expr)?
            }
            syntax::ExpressionKind::Name => {
                self.types.named(self.project, self.file, &expr.token)?
            }
            _ => {
                return Err(Diagnostic::new(
                    token.offset,
                    format!("{operation} requires a Callback<A..., R> type argument"),
                ));
            }
        };
        if !matches!(
            ty,
            Type::Aggregate(key) if matches!(self.types.get(key), crate::aggregate::Shape::Callback { .. })
        ) {
            return Err(Diagnostic::new(
                expr.token.offset,
                format!("{operation} requires a Callback<A..., R> type argument"),
            ));
        }
        Ok(ty)
    }

    pub(super) fn memory_operation(
        &mut self,
        name: &str,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if matches!(
            name,
            "alloc_exec"
                | "exec_ptr"
                | "exec_slice_mut"
                | "protect_exec"
                | "free_exec"
                | "raw_to_callback"
        ) && self.project.settings.platform.is_wasm()
        {
            return Err(Diagnostic::new(
                token.offset,
                format!("intrinsic.mem.{name} is not supported on WASM targets"),
            ));
        }
        let arity = memory_arity(name)
            .ok_or_else(|| Diagnostic::new(token.offset, "unknown memory operation"))?;
        if arguments.len() != arity {
            return Err(Diagnostic::new(
                token.offset,
                "wrong number of memory operation arguments",
            ));
        }
        if matches!(
            name,
            "raw_read"
                | "raw_write"
                | "raw_copy"
                | "raw_from_addr"
                | "raw_addr"
                | "raw_read_usize"
                | "raw_write_usize"
                | "raw_read_u64"
                | "raw_write_u64"
                | "raw_read_u32"
                | "raw_write_u32"
                | "raw_ptr_from_addr"
                | "raw_ptr_addr"
                | "raw_ptr_null"
                | "raw_ptr_is_null"
                | "raw_ptr_read"
                | "raw_ptr_write"
                | "raw_ptr_offset"
                | "raw_ptr_cast"
                | "raw_ptr_to_raw"
                | "raw_ptr_from_raw"
                | "raw_to_callback"
                | "raw_slice"
                | "raw_slice_mut"
                | "slice_from_raw"
                | "slice_mut_from_raw"
                | "borrow_slice_raw"
                | "borrow_slice_raw_mut"
                | "raw_ref"
                | "raw_ref_mut"
                | "borrow_raw"
                | "borrow_raw_mut"
                | "ref_from_raw"
                | "mut_from_raw"
                | "slice_as_raw_ptr"
                | "slice_mut_as_raw_ptr"
                | "assume_init"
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
            "slice_from_array" | "slice_mut_from_array" => {
                let mutable = name == "slice_mut_from_array";
                let value = self.expression(&arguments[0])?;
                let Some((array, actual_mutable)) = self.types.reference_parts(value.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!(
                            "mem.{name} requires {}[T; N]",
                            if mutable { "&mut " } else { "&" }
                        ),
                    ));
                };
                if actual_mutable != mutable {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!(
                            "mem.{name} requires {}[T; N]",
                            if mutable { "&mut " } else { "&" }
                        ),
                    ));
                }
                let (element, length) = self.array_element(array, token)?;
                values.push(value);
                (
                    Op::SliceFromArray { length, mutable },
                    self.types.slice(element, mutable),
                )
            }
            "slice_as_const" | "slice_as_mut" => {
                let mutable = name == "slice_as_mut";
                let value = self.expression(&arguments[0])?;
                let Some((inner, actual_mutable)) = self.types.reference_parts(value.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!(
                            "mem.{name} requires {}SliceMut<T>",
                            if mutable { "&mut " } else { "&" }
                        ),
                    ));
                };
                let Some((element, true)) = self.types.slice_parts(inner) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!(
                            "mem.{name} requires {}SliceMut<T>",
                            if mutable { "&mut " } else { "&" }
                        ),
                    ));
                };
                if actual_mutable != mutable {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!(
                            "mem.{name} requires {}SliceMut<T>",
                            if mutable { "&mut " } else { "&" }
                        ),
                    ));
                }
                values.push(value);
                (
                    if mutable {
                        Op::SliceAsMut
                    } else {
                        Op::SliceAsConst
                    },
                    self.types.slice(element, mutable),
                )
            }
            "subslice" | "subslice_mut" => {
                let source = self.expression(&arguments[0])?;
                let mutable = name == "subslice_mut";
                if self
                    .types
                    .slice_parts(source.ty)
                    .is_none_or(|(_, is_mut)| is_mut != mutable)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        if mutable {
                            "mem.subslice_mut requires SliceMut"
                        } else {
                            "mem.subslice requires an immutable checked Slice"
                        },
                    ));
                }
                let slice_ty = source.ty;
                values.push(source);
                values.push(self.memory_number(&arguments[1], "usize")?);
                values.push(self.memory_number(&arguments[2], "usize")?);
                (Op::Subslice, slice_ty)
            }
            "split_at" | "split_at_mut" => {
                let source = self.expression(&arguments[0])?;
                let mutable = name == "split_at_mut";
                if self
                    .types
                    .slice_parts(source.ty)
                    .is_none_or(|(_, is_mut)| is_mut != mutable)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        if mutable {
                            "mem.split_at_mut requires SliceMut"
                        } else {
                            "mem.split_at requires an immutable checked Slice"
                        },
                    ));
                }
                let slice_ty = source.ty;
                let mid = self.memory_number(&arguments[1], "usize")?;
                values.push(source);
                values.push(mid);
                (
                    if mutable { Op::SplitAtMut } else { Op::SplitAt },
                    self.types.tuple(vec![slice_ty, slice_ty], token)?,
                )
            }
            "len" => {
                let source = if matches!(arguments[0].kind, super::E::Name)
                    && let Some(constant) = self.value_constant(&arguments[0].token)?
                {
                    constant
                } else {
                    match self.value_or_place(&arguments[0])? {
                        ValueOrPlace::Place(place) => {
                            self.finish_place_read(place, &arguments[0].token, false)?
                        }
                        ValueOrPlace::Value(expr) => expr,
                    }
                };
                if self.types.slice_parts(source.ty).is_none() {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.len requires a checked slice",
                    ));
                }
                values.push(source);
                (Op::Length, index_type(self.project.settings.pointer_bits))
            }
            "copy" => {
                let destination = self.expression(&arguments[0])?;
                let source = self.expression(&arguments[1])?;
                let Some((dst_element, true)) = self.types.slice_parts(destination.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.copy requires SliceMut and Slice",
                    ));
                };
                let Some((src_element, false)) = self.types.slice_parts(source.ty) else {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.copy requires SliceMut and Slice",
                    ));
                };
                if dst_element != src_element {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!(
                            "mem.copy requires matching slice element types, found {} and {}",
                            self.types.name(dst_element),
                            self.types.name(src_element)
                        ),
                    ));
                }
                if self.types.noncopy(dst_element)
                    || self.types.carries_borrow(dst_element)
                    || self.types.contains_result(dst_element)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.copy requires a plain copyable element type without resources, borrows, or Result values",
                    ));
                }
                values.push(destination);
                values.push(source);
                (Op::Copy, Type::Void)
            }
            "ascii_prefix_len" => {
                let value = self.expression(&arguments[0])?;
                let slice = self.types.memory(Kind::Slice);
                self.require(value.ty, slice, arguments[0].span())?;
                values.push(value);
                (
                    Op::AsciiPrefixLen,
                    index_type(self.project.settings.pointer_bits),
                )
            }
            "find_byte" | "find_any_byte2" | "find_any_byte3" | "find_any_byte4" => {
                let slice = self.types.memory(Kind::Slice);
                let input = self.expression(&arguments[0])?;
                self.require(input.ty, slice, arguments[0].span())?;
                values.push(input);
                for byte in &arguments[1..] {
                    values.push(self.memory_number(byte, "u8")?);
                }
                (
                    Op::FindBytes,
                    self.types
                        .optional(index_type(self.project.settings.pointer_bits), token)?,
                )
            }
            "fill" => {
                let input = self.expression(&arguments[0])?;
                let Some((element, true)) = self.types.slice_parts(input.ty) else {
                    return Err(Diagnostic::new(token.offset, "mem.fill requires SliceMut"));
                };
                if self.types.noncopy(element)
                    || self.types.carries_borrow(element)
                    || self.types.contains_result(element)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.fill requires a plain copyable element type without resources, borrows, or Result values",
                    ));
                }
                let fill = self.expression_with(&arguments[1], Some(element))?;
                self.require(fill.ty, element, arguments[1].span())?;
                values.push(input);
                values.push(fill);
                (Op::Fill, Type::Void)
            }
            "slices_equal" | "index_of" | "cmp" => {
                let a = self.expression(&arguments[0])?;
                let b = self.expression(&arguments[1])?;
                if self.types.memory_kind(a.ty) != Some(Kind::Slice)
                    || self.types.memory_kind(b.ty) != Some(Kind::Slice)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!("mem.{name} requires Slice and Slice"),
                    ));
                }
                values.push(a);
                values.push(b);
                match name {
                    "index_of" => (
                        Op::IndexOf,
                        self.types
                            .optional(index_type(self.project.settings.pointer_bits), token)?,
                    ),
                    "cmp" => (Op::Compare, Type::I32),
                    _ => (Op::SlicesEqual, Type::Bool),
                }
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
                if self
                    .types
                    .slice_parts(value.ty)
                    .is_none_or(|(_, mutable)| mutable)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.raw_slice requires Slice",
                    ));
                }
                values.push(value);
                (Op::RawSlice, self.types.memory(Kind::RawPointer))
            }
            "raw_slice_mut" => {
                let value = self.expression(&arguments[0])?;
                if !self
                    .types
                    .reference_parts(value.ty)
                    .is_some_and(|(inner, actual_mutable)| {
                        !actual_mutable
                            && self
                                .types
                                .slice_parts(inner)
                                .is_some_and(|(_, mutable)| mutable)
                    })
                {
                    return Err(Diagnostic::new(token.offset, "expected &SliceMut"));
                }
                values.push(value);
                (Op::RawSliceMut, self.types.memory(Kind::RawPointer))
            }
            "slice_from_raw" | "slice_mut_from_raw" => {
                let mutable = name == "slice_mut_from_raw";
                let lease_kind = if mutable { Kind::LeaseMut } else { Kind::Lease };
                let (lease, (ptr, element, len)) =
                    self.with_temporary_lease_loans(&arguments[0], lease_kind, |this| {
                        let (ptr, element) = this.raw_slice_data_arg(&arguments[1], name, token)?;
                        let len = this.memory_number(&arguments[2], "usize")?;
                        Ok((ptr, element, len))
                    })?;
                values.push(lease);
                values.push(ptr);
                values.push(len);
                (
                    if mutable {
                        Op::SliceMutFromRaw
                    } else {
                        Op::SliceFromRaw
                    },
                    self.types.slice(element, mutable),
                )
            }
            "borrow_slice_raw" | "borrow_slice_raw_mut" => {
                let mutable = name == "borrow_slice_raw_mut";
                let (ptr, element) = self.raw_slice_data_arg(&arguments[0], name, token)?;
                let len = self.memory_number(&arguments[1], "usize")?;
                values.push(ptr);
                values.push(len);
                (
                    if mutable {
                        Op::BorrowSliceRawMut
                    } else {
                        Op::BorrowSliceRaw
                    },
                    self.types.slice(element, mutable),
                )
            }
            "borrow_raw" | "borrow_raw_mut" => {
                let mutable = name == "borrow_raw_mut";
                let (ptr, element) = self.raw_ptr_arg(&arguments[0], token)?;
                values.push(ptr);
                (
                    if mutable {
                        Op::BorrowRawMut
                    } else {
                        Op::BorrowRaw
                    },
                    self.types.reference(element, mutable, token)?,
                )
            }
            "ref_from_raw" | "mut_from_raw" => {
                let mutable = name == "mut_from_raw";
                let lease_kind = if mutable { Kind::LeaseMut } else { Kind::Lease };
                let (lease, (ptr, element)) =
                    self.with_temporary_lease_loans(&arguments[0], lease_kind, |this| {
                        this.raw_ptr_arg(&arguments[1], token)
                    })?;
                values.push(lease);
                values.push(ptr);
                (
                    if mutable {
                        Op::MutFromRaw
                    } else {
                        Op::RefFromRaw
                    },
                    self.types.reference(element, mutable, token)?,
                )
            }
            "lease" | "lease_mut" | "raw_ref" | "raw_ref_mut" => {
                let value = self.expression(&arguments[0])?;
                let mutable = matches!(name, "raw_ref_mut" | "lease_mut");
                let lease = matches!(name, "lease" | "lease_mut");
                let Some((inner, _)) = self
                    .types
                    .reference_parts(value.ty)
                    .filter(|(_, actual)| *actual == mutable)
                else {
                    let required = if mutable { "&mut T" } else { "&T" };
                    return Err(Diagnostic::new(
                        token.offset,
                        format!("mem.{name} requires {required}"),
                    ));
                };
                if !lease
                    && (self.types.noncopy(inner)
                        || self.types.owns_resources(inner)
                        || self.types.carries_borrow(inner)
                        || self.types.contains_result(inner))
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        format!(
                            "mem.{name} requires a plain copyable pointee without resources, borrows, or Result values"
                        ),
                    ));
                }
                values.push(value);
                if lease {
                    (
                        Op::Lease,
                        self.types
                            .memory(if mutable { Kind::LeaseMut } else { Kind::Lease }),
                    )
                } else {
                    (
                        if mutable { Op::RawRefMut } else { Op::RawRef },
                        self.types.memory(Kind::RawPointer),
                    )
                }
            }
            "slice_as_raw_ptr" => {
                let element = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "slice_as_raw_ptr requires a pointee type name",
                )?;
                let value = self.expression(&arguments[1])?;
                if self
                    .types
                    .slice_parts(value.ty)
                    .is_none_or(|(_, mutable)| mutable)
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.slice_as_raw_ptr requires Slice",
                    ));
                }
                values.push(value);
                (Op::SliceAsRawPtr, self.types.raw_ptr(element))
            }
            "slice_mut_as_raw_ptr" => {
                let element = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "slice_mut_as_raw_ptr requires a pointee type name",
                )?;
                let value = self.expression(&arguments[1])?;
                if !self
                    .types
                    .reference_parts(value.ty)
                    .is_some_and(|(inner, actual_mutable)| {
                        actual_mutable
                            && self
                                .types
                                .slice_parts(inner)
                                .is_some_and(|(_, mutable)| mutable)
                    })
                {
                    return Err(Diagnostic::new(token.offset, "expected &mut SliceMut"));
                }
                values.push(value);
                (Op::SliceMutAsRawPtr, self.types.raw_ptr(element))
            }
            "raw_from_addr" => {
                values.push(self.memory_number(&arguments[0], "usize")?);
                (Op::RawFromAddr, self.types.memory(Kind::RawPointer))
            }
            "raw_null" => (Op::RawNull, self.types.memory(Kind::RawPointer)),
            "raw_addr" | "raw_is_null" | "raw_copy" => {
                let pointer_count = if name == "raw_copy" { 2 } else { 1 };
                for argument in &arguments[..pointer_count] {
                    let value = self.expression(argument)?;
                    if self.types.memory_kind(value.ty) != Some(Kind::RawPointer) {
                        return Err(Diagnostic::new(
                            token.offset,
                            "raw operation requires a RawPointer",
                        ));
                    }
                    values.push(value);
                }
                match name {
                    "raw_copy" => {
                        values.push(self.memory_number(&arguments[2], "usize")?);
                        (Op::RawCopy, Type::Void)
                    }
                    "raw_is_null" => (Op::RawIsNull, Type::Bool),
                    _ => (Op::RawAddr, index_type(self.project.settings.pointer_bits)),
                }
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
            "raw_read_usize" | "raw_write_usize" | "raw_read_u64" | "raw_write_u64"
            | "raw_read_u32" | "raw_write_u32" => {
                let value = self.expression(&arguments[0])?;
                if self.types.memory_kind(value.ty) != Some(Kind::RawPointer) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "raw operation requires a RawPointer",
                    ));
                }
                values.push(value);
                values.push(self.memory_number(&arguments[1], "usize")?);
                match name {
                    "raw_read_usize" => (
                        Op::RawReadUsize,
                        index_type(self.project.settings.pointer_bits),
                    ),
                    "raw_write_usize" => {
                        values.push(self.memory_number(&arguments[2], "usize")?);
                        (Op::RawWriteUsize, Type::Void)
                    }
                    "raw_read_u64" => (Op::RawReadU64, unsigned_int(64)),
                    "raw_write_u64" => {
                        values.push(self.memory_number(&arguments[2], "u64")?);
                        (Op::RawWriteU64, Type::Void)
                    }
                    "raw_read_u32" => (Op::RawReadU32, unsigned_int(32)),
                    "raw_write_u32" => {
                        values.push(self.memory_number(&arguments[2], "u32")?);
                        (Op::RawWriteU32, Type::Void)
                    }
                    _ => unreachable!(),
                }
            }
            "raw_ptr_from_addr" => {
                let element = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "raw_ptr_from_addr requires a pointee type name",
                )?;
                values.push(self.memory_number(&arguments[1], "usize")?);
                (Op::RawPtrFromAddr, self.types.raw_ptr(element))
            }
            "raw_ptr_addr" => {
                let (ptr, _) = self.raw_ptr_arg(&arguments[0], token)?;
                values.push(ptr);
                (
                    Op::RawPtrAddr,
                    index_type(self.project.settings.pointer_bits),
                )
            }
            "raw_ptr_null" => {
                let element = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "raw_ptr_null requires a pointee type name",
                )?;
                (Op::RawPtrNull, self.types.raw_ptr(element))
            }
            "raw_ptr_is_null" => {
                let (ptr, _) = self.raw_ptr_arg(&arguments[0], token)?;
                values.push(ptr);
                (Op::RawPtrIsNull, Type::Bool)
            }
            "raw_ptr_read" => {
                let (ptr, element) = self.raw_ptr_arg(&arguments[0], token)?;
                self.require_copy_value(element, token)?;
                values.push(ptr);
                (Op::RawPtrRead, element)
            }
            "raw_ptr_write" => {
                let (ptr, element) = self.raw_ptr_arg(&arguments[0], token)?;
                self.require_copy_value(element, token)?;
                let value = self.expression_with(&arguments[1], Some(element))?;
                self.require(value.ty, element, arguments[1].span())?;
                values.push(ptr);
                values.push(value);
                (Op::RawPtrWrite, Type::Void)
            }
            "raw_ptr_offset" => {
                let (ptr, _) = self.raw_ptr_arg(&arguments[0], token)?;
                let ptr_ty = ptr.ty;
                values.push(ptr);
                values.push(self.memory_number(&arguments[1], "isize")?);
                (Op::RawPtrOffset, ptr_ty)
            }
            "raw_ptr_cast" => {
                let target = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "raw_ptr_cast requires a target pointee type name",
                )?;
                let (ptr, _) = self.raw_ptr_arg(&arguments[1], token)?;
                values.push(ptr);
                (Op::RawPtrCast, self.types.raw_ptr(target))
            }
            "raw_ptr_to_raw" => {
                let (ptr, _) = self.raw_ptr_arg(&arguments[0], token)?;
                values.push(ptr);
                (Op::RawPtrToRaw, self.types.memory(Kind::RawPointer))
            }
            "raw_ptr_from_raw" => {
                let element = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "raw_ptr_from_raw requires a pointee type name",
                )?;
                let ptr = self.expression(&arguments[1])?;
                if self.types.memory_kind(ptr.ty) != Some(Kind::RawPointer) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "raw_ptr_from_raw requires a RawPointer",
                    ));
                }
                values.push(ptr);
                (Op::RawPtrFromRaw, self.types.raw_ptr(element))
            }
            "alloc_exec" => {
                values.push(self.memory_number(&arguments[0], "usize")?);
                let exec_buf = self.types.memory(Kind::ExecBuffer);
                let error = self.types.allocation_error();
                (Op::AllocExec, self.types.result(exec_buf, error, token)?)
            }
            "exec_ptr" => {
                values.push(self.memory_reference(&arguments[0], Kind::ExecBuffer, false)?);
                (Op::ExecPtr, self.types.memory(Kind::RawPointer))
            }
            "exec_slice_mut" => {
                values.push(self.memory_reference(&arguments[0], Kind::ExecBuffer, true)?);
                (Op::ExecSliceMut, self.types.memory(Kind::SliceMut))
            }
            "protect_exec" => {
                values.push(self.memory_reference(&arguments[0], Kind::ExecBuffer, true)?);
                let error = self.types.allocation_error();
                (
                    Op::ProtectExec,
                    self.types.result(Type::Void, error, token)?,
                )
            }
            "free_exec" => {
                let value = self.expression(&arguments[0])?;
                if self.types.memory_kind(value.ty) != Some(Kind::ExecBuffer) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "mem.free_exec requires ExecBuffer",
                    ));
                }
                values.push(value);
                (Op::FreeExec, Type::Void)
            }
            "raw_to_callback" => {
                let cb_ty = self.callback_type_arg(&arguments[0], token, "raw_to_callback")?;
                let ptr = self.expression(&arguments[1])?;
                if self.types.memory_kind(ptr.ty) != Some(Kind::RawPointer) {
                    return Err(Diagnostic::new(
                        arguments[1].token.offset,
                        "raw_to_callback requires a RawPointer",
                    ));
                }
                values.push(ptr);
                (Op::RawToCallback, cb_ty)
            }
            "size_of" => {
                let target = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "mem.size_of requires a type argument",
                )?;
                (
                    Op::SizeOf(target),
                    index_type(self.project.settings.pointer_bits),
                )
            }
            "align_of" => {
                let target = self.memory_type_arg(
                    &arguments[0],
                    token,
                    "mem.align_of requires a type argument",
                )?;
                (
                    Op::AlignOf(target),
                    index_type(self.project.settings.pointer_bits),
                )
            }
            _ => unreachable!(),
        };
        let loan = if matches!(
            op,
            Op::BorrowRaw | Op::BorrowRawMut | Op::BorrowSliceRaw | Op::BorrowSliceRawMut
        ) {
            let mutable = matches!(op, Op::BorrowRawMut | Op::BorrowSliceRawMut);
            let frame_id = self.next_loan;
            Some(self.new_loan(
                vec![borrow::Origin {
                    root: borrow::Root::Frame(frame_id),
                    path: Some(Vec::new()),
                    opaque: false,
                    region_slot: None,
                    split_path: Vec::new(),
                    shared: !mutable,
                }],
                mutable,
                std::collections::BTreeSet::new(),
            ))
        } else if matches!(op, Op::SplitAt | Op::SplitAtMut) {
            let source = self
                .reference_origin(&values[0])
                .expect("memory source capability");
            let mut ancestors = source.ancestors.clone();
            ancestors.insert(source.id);
            let (left, right, source_for_loops) = if matches!(op, Op::SplitAt) {
                let mut shared_source = source.clone();
                shared_source.make_shared();
                let mut origins = std::collections::BTreeSet::new();
                origins.extend(shared_source.origins.iter().cloned());
                let left_origins: Vec<_> = origins.iter().cloned().collect();
                let right_origins: Vec<_> = origins.into_iter().collect();
                (
                    self.new_loan(left_origins, false, ancestors.clone()),
                    self.new_loan(right_origins, false, ancestors),
                    shared_source,
                )
            } else {
                let split_id = self.next_loan;
                let make_origins = |side: bool| -> Vec<borrow::Origin> {
                    source
                        .origins
                        .iter()
                        .cloned()
                        .map(|mut origin| {
                            origin.opaque = true;
                            origin.shared = false;
                            origin.split_path.push((split_id, side));
                            origin
                        })
                        .collect()
                };
                (
                    self.new_loan(make_origins(false), true, ancestors.clone()),
                    self.new_loan(make_origins(true), true, ancestors),
                    source.clone(),
                )
            };
            let left_id = left.id;
            let right_id = right.id;
            let combined = self.combine_loans(
                vec![left.clone(), right.clone()],
                matches!(op, Op::SplitAtMut),
            );
            self.field_loans
                .insert(combined.id, vec![Some(left), Some(right)]);
            self.derived_loans.remove(&combined.id);
            if !self.loops.is_empty() {
                self.record_derived_loans(left_id, vec![source_for_loops.clone()]);
                self.record_derived_loans(right_id, vec![source_for_loops]);
            }
            Some(combined)
        } else if !matches!(op, Op::Heap) && self.types.carries_borrow(ty) {
            let mut source = self
                .reference_origin(&values[0])
                .expect("memory source capability");
            if matches!(
                op,
                Op::RefFromRaw | Op::MutFromRaw | Op::SliceFromRaw | Op::SliceMutFromRaw
            ) {
                for origin in &mut source.origins {
                    origin.opaque = true;
                }
            }
            if matches!(
                op,
                Op::SliceAsConst | Op::SliceFromArray { mutable: false, .. }
            ) {
                source.make_shared();
            }
            Some(self.combine_loans(
                vec![source],
                !matches!(op, Op::HeapAllocate { .. })
                    && (self.types.owns_resources(ty) || self.types.exclusive_reference(ty)),
            ))
        } else {
            None
        };
        let value = Expression {
            source_offset: None,
            ty,
            kind: ExpressionKind::Memory(op, values),
        };
        Ok(if let Some(loan) = loan {
            self.attach_loan(value, loan)
        } else {
            value
        })
    }

    pub(super) fn slice_place_from(
        &mut self,
        place: Place,
        index: &syntax::Expression,
        token: &Token,
    ) -> Result<Place> {
        let place = self.autoderef_place(place, token.offset)?;
        self.record_place_read(&place, token.offset)?;
        let fallback_binding = place.binding;
        let prior_mutable = place.borrowed.as_ref().is_none_or(|loan| loan.mutable);
        let value = self.reference_value(place.expression)?;
        self.slice_index_place(value, prior_mutable, Some(fallback_binding), index, token)
    }

    pub(super) fn slice_expr_place_from(
        &mut self,
        expr: Expression,
        index: &syntax::Expression,
        token: &Token,
    ) -> Result<Place> {
        let value = self.reference_value(expr)?;
        self.slice_index_place(value, true, None, index, token)
    }

    fn slice_index_place(
        &mut self,
        value: Expression,
        prior_mutable: bool,
        fallback_binding: Option<super::Binding>,
        index: &syntax::Expression,
        token: &Token,
    ) -> Result<Place> {
        let Some((element, is_mut)) = self.types.slice_parts(value.ty) else {
            return Err(Diagnostic::new(
                token.offset,
                "slice indexing requires a checked slice",
            ));
        };
        let mut loan = self.reference_origin(&value).expect("checked slice origin");
        if !is_mut || !prior_mutable {
            loan.make_shared();
        }
        let storage = loan.origins.iter().find_map(|origin| match origin.root {
            borrow::Root::Local(id) | borrow::Root::Parameter(id) => Some(id),
            borrow::Root::Static(id) => Some(statics::binding_id(id)),
            borrow::Root::LoopPayload { .. } | borrow::Root::Frame(_) => None,
        });
        let binding = if let Some(id) = storage {
            self.binding_by_id(id)
                .ok_or_else(|| Diagnostic::new(token.offset, "slice outlives its storage"))?
        } else {
            // Literal-backed or raw-frame slices have no local owner binding.
            fallback_binding.unwrap_or(super::Binding {
                id: statics::NO_BINDING,
                ty: value.ty,
                mutable: is_mut && prior_mutable,
                offset: token.offset,
                type_offset: token.offset,
            })
        };
        let index = self.memory_number(index, "usize")?;
        Ok(Place {
            expression: Expression {
                source_offset: Some(token.offset),
                ty: element,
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
    unsigned_int(8)
}
fn unsigned_int(bits: u8) -> Type {
    Type::Integer(crate::arithmetic::integer::Integer {
        signed: false,
        bits,
        index: false,
    })
}
pub(super) fn index_type(pointer_bits: u8) -> Type {
    Type::Integer(crate::arithmetic::integer::Integer {
        signed: false,
        bits: pointer_bits,
        index: true,
    })
}

#[cfg(test)]
mod tests {
    use super::{MEM_OPERATIONS, memory_arity};

    #[test]
    fn memory_catalog_matches_arity_dispatch() {
        let mut names = std::collections::BTreeSet::new();
        for name in MEM_OPERATIONS {
            assert!(names.insert(*name), "duplicate memory operation {name}");
            assert!(memory_arity(name).is_some(), "missing arity for {name}");
        }
        assert_eq!(memory_arity("not_an_operation"), None);
    }
}

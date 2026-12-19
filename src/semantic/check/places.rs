use super::expressions::ValueOrPlace;
use super::ir::ArrayIndex;
use super::{
    Binding, Checker, Diagnostic, E, Expression, ExpressionKind, Integer, Place, Result, Token,
    Type, borrow, statics, syntax,
};

impl Checker<'_> {
    pub(super) fn is_place(value: &syntax::Expression) -> bool {
        match &value.kind {
            E::Name | E::Deref(_) => true,
            E::Field(base, _) | E::Index(base, _) => Self::is_place(base),
            _ => false,
        }
    }

    pub(super) fn place(&mut self, value: &syntax::Expression) -> Result<Place> {
        match &value.kind {
            E::Name => {
                if let Some(place) = self.static_place(value)? {
                    return Ok(place);
                }
                let mut names = value.token.text.split('.');
                let name = Token {
                    text: names.next().unwrap().into(),
                    ..value.token.clone()
                };
                let binding = self.lookup(&name).ok_or_else(|| {
                    Self::unknown(
                        &name,
                        "binding",
                        self.scopes
                            .iter()
                            .flat_map(|scope| scope.keys().map(String::as_str)),
                    )
                })?;
                if self.project.symbols.is_some() && !name.text.starts_with('$') {
                    let reference = Token {
                        end: name.offset + name.text.len(),
                        ..name.clone()
                    };
                    let target = self.project.source_token(self.file, binding.offset);
                    self.project.record_symbol(
                        self.file,
                        &reference,
                        (self.file, &target),
                        crate::symbols::SymbolKind::Variable,
                        self.project.display_type(&self.types.name(binding.ty)),
                    );
                }
                let mut place = Place {
                    expression: Expression {
                        source_offset: None,
                        ty: binding.ty,
                        kind: ExpressionKind::Local(binding.id),
                    },
                    binding,
                    path: Vec::new(),
                    dynamic: false,
                    borrowed: None,
                };
                for (component, name) in names.enumerate() {
                    place = self.autoderef_place(place, value.token.offset)?;
                    let token = self
                        .project
                        .source_component(self.file, &value.token, component + 1)
                        .unwrap_or_else(|| Token {
                            text: name.into(),
                            ..value.token.clone()
                        });
                    let (index, ty) = self
                        .types
                        .field(self.project, self.file, place.expression.ty, &token)
                        .map_err(|mut error| {
                            error.offset = value.token.offset;
                            error
                        })?;
                    if !place.dynamic {
                        place.path.push(index);
                    }
                    if let Some(loan) = &mut place.borrowed {
                        loan.project(Some(index));
                    }
                    place.expression = Expression {
                        source_offset: None,
                        ty,
                        kind: ExpressionKind::Field(Box::new(place.expression), index),
                    };
                }
                Ok(place)
            }
            E::Field(base, token) => {
                let base = self.place_base(base, value.token.offset)?;
                self.project_field_place(base, token, value.token.offset)
            }
            E::Index(base, index) => match self.value_or_place(base)? {
                ValueOrPlace::Place(place) => self.project_index_place(place, index, &value.token),
                ValueOrPlace::Value(expr) => {
                    if self.types.raw_ptr_element(expr.ty).is_some() {
                        return self.raw_ptr_index_place_from(expr, index, &value.token);
                    }
                    if self.types.slice_parts(expr.ty).is_some() {
                        return self.slice_expr_place_from(expr, index, &value.token);
                    }
                    if self.types.reference_parts(expr.ty).is_some() {
                        let place = self.deref_checked_expr(expr, value.token.offset)?;
                        return self.project_index_place(place, index, &value.token);
                    }
                    Err(Diagnostic::new(
                        value.token.offset,
                        "assignment or borrow requires a local place",
                    ))
                }
            },
            E::Deref(inner) => {
                let inner = if Self::is_place(inner) {
                    let inner = self.read_place(inner, false)?;
                    self.reference_value(inner)?
                } else {
                    self.expression(inner)?
                };
                if let Some(element) = self.types.raw_ptr_element(inner.ty) {
                    if self.unsafe_depth == 0 {
                        return Err(Diagnostic::new(
                            value.token.offset,
                            "raw pointer dereference requires an unsafe block",
                        ));
                    }
                    self.require_copy_value(element, &value.token)?;
                    let frame_id = self.next_loan;
                    let loan = self.new_loan(
                        vec![borrow::Origin {
                            root: borrow::Root::Frame(frame_id),
                            path: Some(Vec::new()),
                            opaque: false,
                            region_slot: None,
                            split_path: Vec::new(),
                            shared: false,
                        }],
                        true,
                        std::collections::BTreeSet::new(),
                    );
                    return Ok(Place {
                        expression: Expression {
                            source_offset: None,
                            ty: element,
                            kind: ExpressionKind::Deref(Box::new(inner)),
                        },
                        binding: Binding {
                            id: statics::NO_BINDING,
                            ty: element,
                            mutable: true,
                            offset: value.token.offset,
                            type_offset: value.token.offset,
                        },
                        path: Vec::new(),
                        dynamic: true,
                        borrowed: Some(loan),
                    });
                }
                self.deref_checked_expr(inner, value.token.offset)
            }
            _ => Err(Diagnostic::new(
                value.token.offset,
                "assignment or borrow requires a local place",
            )),
        }
    }

    pub(super) fn deref_checked_expr(&mut self, inner: Expression, offset: usize) -> Result<Place> {
        let (ty, mutable) = self
            .types
            .reference_parts(inner.ty)
            .ok_or_else(|| Diagnostic::new(offset, "dereference requires a checked reference"))?;
        let mut loan = self
            .reference_origin(&inner)
            .ok_or_else(|| Diagnostic::new(offset, "reference has no valid origin"))?;
        if !mutable {
            loan.make_shared();
        }
        let storage = loan.origins.iter().find_map(|origin| {
            let (id, parameter) = match origin.root {
                borrow::Root::Local(id) => (id, false),
                borrow::Root::Parameter(id) => (id, true),
                borrow::Root::Static(id) => (statics::binding_id(id), false),
                borrow::Root::LoopPayload { .. } | borrow::Root::Frame(_) => return None,
            };
            Some((id, parameter, origin))
        });
        let (binding, path, dynamic) = if let Some((id, parameter, first)) = storage {
            let mut binding = self
                .binding_by_id(id)
                .ok_or_else(|| Diagnostic::new(offset, "borrow outlives its local storage"))?;
            if parameter {
                // A parameter origin can also represent a borrow stored in a payload.
                binding.ty = self
                    .types
                    .reference_parts(binding.ty)
                    .map_or(ty, |(inner, _)| inner);
            }
            (
                binding,
                first.path.clone().unwrap_or_default(),
                first.path.is_none(),
            )
        } else {
            (
                Binding {
                    id: statics::NO_BINDING,
                    ty,
                    mutable: loan.mutable,
                    offset,
                    type_offset: offset,
                },
                Vec::new(),
                true,
            )
        };
        Ok(Place {
            expression: Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Deref(Box::new(inner)),
            },
            binding,
            path,
            dynamic,
            borrowed: Some(loan),
        })
    }

    pub(super) fn place_base(&mut self, base: &syntax::Expression, offset: usize) -> Result<Place> {
        let place = match self.value_or_place(base)? {
            ValueOrPlace::Place(place) => place,
            ValueOrPlace::Value(expr) if self.types.reference_parts(expr.ty).is_some() => {
                self.deref_checked_expr(expr, offset)?
            }
            ValueOrPlace::Value(_) => {
                return Err(Diagnostic::new(
                    offset,
                    "assignment or borrow requires a local place",
                ));
            }
        };
        self.autoderef_place(place, offset)
    }

    pub(super) fn project_field_place(
        &mut self,
        base: Place,
        token: &Token,
        offset: usize,
    ) -> Result<Place> {
        let Place {
            expression: base,
            binding,
            mut path,
            dynamic,
            mut borrowed,
        } = self.autoderef_place(base, offset)?;
        let (index, ty) = self.types.field(self.project, self.file, base.ty, token)?;
        if !dynamic {
            path.push(index);
        }
        if let Some(loan) = &mut borrowed {
            loan.project(Some(index));
        }
        Ok(Place {
            expression: Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Field(Box::new(base), index),
            },
            binding,
            path,
            dynamic,
            borrowed,
        })
    }

    pub(super) fn project_array_index_place(
        &mut self,
        base: Place,
        index: &syntax::Expression,
        token: &Token,
    ) -> Result<Place> {
        let Place {
            expression: base,
            binding,
            mut path,
            dynamic,
            mut borrowed,
        } = self.autoderef_place(base, token.offset)?;
        let (ty, length) = self.array_element(base.ty, token)?;
        let index = self.index(index, length)?;
        let constant = if let ExpressionKind::Integer(text) = &index.kind {
            text.parse::<usize>().ok()
        } else {
            None
        };
        if !dynamic && let Some(index) = constant {
            path.push(index);
        }
        if let Some(loan) = &mut borrowed {
            loan.project(constant);
        }
        Ok(Place {
            expression: Expression {
                source_offset: None,
                ty,
                kind: ExpressionKind::Index(
                    Box::new(base),
                    Box::new(index),
                    ArrayIndex {
                        length,
                        offset: token.offset,
                    },
                ),
            },
            binding,
            path,
            dynamic: dynamic || constant.is_none(),
            borrowed,
        })
    }

    pub(super) fn project_index_place(
        &mut self,
        base: Place,
        index: &syntax::Expression,
        token: &Token,
    ) -> Result<Place> {
        let place = self.autoderef_place(base, token.offset)?;
        if self.types.slice_parts(place.expression.ty).is_some() {
            return self.slice_place_from(place, index, token);
        }
        if self.types.raw_ptr_element(place.expression.ty).is_some() {
            self.record_place_read(&place, token.offset)?;
            return self.raw_ptr_index_place_from(place.expression, index, token);
        }
        self.project_array_index_place(place, index, token)
    }

    pub(super) fn record_place_read(&mut self, place: &Place, offset: usize) -> Result<()> {
        self.check_place_read(place, offset)?;
        let access = if self.types.exclusive_reference(place.expression.ty) {
            borrow::Access::Write
        } else {
            borrow::Access::Read
        };
        let origins = self.place_origins(place);
        self.record_loop_access(
            &origins,
            access,
            place
                .borrowed
                .is_some()
                .then(|| Self::holder_binding(&place.expression))
                .flatten(),
            offset,
        );
        Ok(())
    }

    pub(super) fn autoderef_place(&mut self, mut place: Place, offset: usize) -> Result<Place> {
        while self.types.reference_parts(place.expression.ty).is_some() {
            let prior_mutable = place.borrowed.as_ref().is_none_or(|loan| loan.mutable);
            self.record_place_read(&place, offset)?;
            let inner = self.reference_value(place.expression)?;
            place = self.deref_checked_expr(inner, offset)?;
            if !prior_mutable && let Some(loan) = &mut place.borrowed {
                loan.make_shared();
            }
        }
        Ok(place)
    }

    pub(super) fn finish_place_read(
        &mut self,
        place: Place,
        token: &Token,
        consume: bool,
    ) -> Result<Expression> {
        self.record_place_read(&place, token.offset)?;
        if consume && self.types.noncopy(place.expression.ty) {
            return Err(Diagnostic::new(
                token.offset,
                "non-copy resource or exclusive reference transfer requires explicit move or reborrow",
            )
            .local(place.binding.offset, "binding declared here"));
        }
        if consume && self.types.contains_result(place.expression.ty) {
            self.handle_result_read(&place);
        }
        Ok(place.expression)
    }

    pub(super) fn read_place(
        &mut self,
        value: &syntax::Expression,
        consume: bool,
    ) -> Result<Expression> {
        if matches!(value.kind, E::Name)
            && let Some(constant) = self.value_constant(&value.token)?
        {
            return Ok(constant);
        }
        let place = self.place(value)?;
        self.finish_place_read(place, &value.token, consume)
    }

    pub(super) fn constant_length(&self, token: &Token) -> Result<usize> {
        let first = token.text.split('.').next().unwrap_or("");
        if let Some(binding) = self.scopes.iter().rev().find_map(|scope| scope.get(first)) {
            let Some(crate::constants::Data::Integer(value)) =
                self.constant_values.get(&binding.id)
            else {
                return Err(Diagnostic::new(
                    token.offset,
                    "array length requires a compile-time integer constant",
                ));
            };
            if first != token.text {
                return Err(Diagnostic::new(
                    token.offset,
                    "array length cannot access fields of a local constant",
                ));
            }
            return crate::constants::integer_length(
                &value.to_string(),
                token,
                self.project.settings.pointer_bits,
            );
        }
        crate::constants::length(self.project, self.file, token)
    }

    pub(super) fn resolve_local_type(&mut self, ty: &syntax::TypeExpr) -> Result<Type> {
        let mut ty = ty.clone();
        self.replace_local_lengths(&mut ty)?;
        self.types.resolve(self.project, self.file, &ty)
    }

    pub(super) fn replace_local_lengths(&self, ty: &mut syntax::TypeExpr) -> Result<()> {
        match &mut ty.kind {
            syntax::TypeKind::Array(element, count) => {
                self.replace_local_lengths(element)?;
                count.text = self.constant_length(count)?.to_string();
            }
            syntax::TypeKind::Applied(arguments)
                if ty.token.text == "SmallCString"
                    && crate::aggregate::Types::builtin_generic(
                        self.project,
                        self.file,
                        &ty.token.text,
                    ) =>
            {
                if let Some(capacity) = arguments.last_mut()
                    && matches!(capacity.kind, syntax::TypeKind::Name)
                    && let Some(binding) = self.lookup(&capacity.token)
                {
                    if binding.ty != super::memory::index_type(self.project.settings.pointer_bits) {
                        return Err(Diagnostic::new(
                            capacity.token.offset,
                            "SmallCString capacity must have type usize",
                        ));
                    }
                    capacity.token.text = if self.abstract_comptime_locals.contains(&binding.id) {
                        "1".into()
                    } else {
                        self.constant_length(&capacity.token)?.to_string()
                    };
                }
            }
            syntax::TypeKind::Applied(arguments) | syntax::TypeKind::Tuple(arguments) => {
                for argument in arguments {
                    self.replace_local_lengths(argument)?;
                }
            }
            syntax::TypeKind::Reference { inner, .. } => self.replace_local_lengths(inner)?,
            syntax::TypeKind::Name | syntax::TypeKind::Resolved(_) => {}
        }
        Ok(())
    }

    pub(super) fn array_element(&self, ty: Type, token: &Token) -> Result<(Type, usize)> {
        if let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Array { element, length } = self.types.get(key)
        {
            return Ok((*element, *length));
        }
        Err(Diagnostic::new(token.offset, "indexing requires an array"))
    }

    pub(super) fn index(
        &mut self,
        value: &syntax::Expression,
        length: usize,
    ) -> Result<Expression> {
        let checked = self.expression_with(
            value,
            Some(Type::Integer(Integer {
                signed: false,
                bits: self.project.settings.pointer_bits,
                index: true,
            })),
        )?;
        if !matches!(checked.ty, Type::Integer(_)) {
            return Err(Diagnostic::new(
                value.token.offset,
                "array index must be an integer",
            ));
        }
        if let ExpressionKind::Integer(text) = &checked.kind
            && text.parse::<usize>().ok().is_none_or(|i| i >= length)
        {
            return Err(
                Diagnostic::new(value.token.offset, "array index is out of bounds")
                    .end(value.token.end),
            );
        }
        Ok(checked)
    }

    pub(super) fn raw_ptr_index(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let pointer_bits = self.project.settings.pointer_bits;
        let signed = matches!(value.kind, E::Unary(_) if value.token.text == "-")
            || value.token.text.starts_with('-');
        let hint = Type::Integer(Integer {
            signed,
            bits: pointer_bits,
            index: true,
        });
        let checked = self.expression_with(value, Some(hint))?;
        if !checked.ty.is_index() {
            return Err(Diagnostic::new(
                value.token.offset,
                "raw pointer index must be usize or isize",
            ));
        }
        Ok(checked)
    }

    pub(super) fn raw_ptr_index_place_from(
        &mut self,
        base_expr: Expression,
        index: &syntax::Expression,
        token: &Token,
    ) -> Result<Place> {
        let Some(element) = self.types.raw_ptr_element(base_expr.ty) else {
            return Err(Diagnostic::new(
                token.offset,
                "assignment or borrow requires a local place",
            ));
        };
        if self.unsafe_depth == 0 {
            return Err(Diagnostic::new(
                token.offset,
                "raw pointer indexing requires an unsafe block",
            ));
        }
        self.require_copy_value(element, token)?;
        let index = self.raw_ptr_index(index)?;
        let frame_id = self.next_loan;
        let loan = self.new_loan(
            vec![borrow::Origin {
                root: borrow::Root::Frame(frame_id),
                path: Some(Vec::new()),
                opaque: false,
                region_slot: None,
                split_path: Vec::new(),
                shared: false,
            }],
            true,
            std::collections::BTreeSet::new(),
        );
        Ok(Place {
            expression: Expression {
                source_offset: None,
                ty: element,
                kind: ExpressionKind::RawPtrIndex(Box::new(base_expr), Box::new(index)),
            },
            binding: Binding {
                id: statics::NO_BINDING,
                ty: element,
                mutable: true,
                offset: token.offset,
                type_offset: token.offset,
            },
            path: Vec::new(),
            dynamic: true,
            borrowed: Some(loan),
        })
    }

    pub(super) fn value_constant(&mut self, token: &Token) -> Result<Option<Expression>> {
        if crate::constants::static_field_path(self.project, self.file, token) {
            return Ok(None);
        }
        self.module_constant(token)
    }

    pub(super) fn module_constant(&mut self, token: &Token) -> Result<Option<Expression>> {
        if self
            .scopes
            .iter()
            .any(|scope| scope.contains_key(token.text.split('.').next().unwrap_or("")))
        {
            return Ok(None);
        }
        let Some(constant) = crate::constants::lookup(self.project, self.file, token)? else {
            return Ok(None);
        };
        let (ty, kind) = match (constant.ty, constant.data) {
            (crate::constants::Kind::Scalar(ty), crate::constants::Data::Integer(value)) => {
                (ty, ExpressionKind::Integer(value.to_string()))
            }
            (crate::constants::Kind::Scalar(ty), crate::constants::Data::Bool(value)) => {
                (ty, ExpressionKind::Bool(value))
            }
            (crate::constants::Kind::Scalar(ty), crate::constants::Data::Float(value)) => {
                (ty, ExpressionKind::Float(value))
            }
            (crate::constants::Kind::Text, crate::constants::Data::Text(value)) => (
                self.types.memory(crate::memory::Kind::Text),
                ExpressionKind::String(value),
            ),
            (
                crate::constants::Kind::Pointer,
                crate::constants::Data::PointerSentinel(ty, address),
            ) => {
                let ty = self.types.resolve(self.project, constant.file, &ty)?;
                if address != 0
                    && self.unsafe_depth == 0
                    && matches!(ty, Type::Aggregate(key)
                        if matches!(self.types.get(key), crate::aggregate::Shape::Callback { .. }))
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "nonzero C callback sentinels require an unsafe block and a reviewed C safety contract",
                    ).end(token.end));
                }
                (ty, ExpressionKind::PointerSentinel(address))
            }
            _ => unreachable!(),
        };
        if self.project.symbols.is_some() {
            let target = self.project.source_token(constant.file, constant.offset);
            self.project.record_symbol(
                self.file,
                token,
                (constant.file, &target),
                crate::symbols::SymbolKind::Static,
                if constant.ty == crate::constants::Kind::Pointer {
                    self.types.name(ty)
                } else {
                    constant.ty.name()
                },
            );
        }
        Ok(Some(Expression {
            source_offset: None,
            ty,
            kind,
        }))
    }
}

pub(super) fn edit_distance(left: &str, right: &str) -> usize {
    let mut row: Vec<_> = (0..=right.len()).collect();
    for (i, a) in left.bytes().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, b) in right.bytes().enumerate() {
            let old = row[j + 1];
            row[j + 1] = (previous + usize::from(a != b))
                .min(row[j] + 1)
                .min(old + 1);
            previous = old;
        }
    }
    row[right.len()]
}

pub(super) fn integer_parts(text: &str, offset: usize) -> Result<(bool, u32, &str)> {
    let (negative, digits) = text
        .strip_prefix('-')
        .map_or((false, text), |digits| (true, digits));
    let (radix, digits) = if let Some(digits) = digits.strip_prefix("0x") {
        (16, digits)
    } else if let Some(digits) = digits.strip_prefix("0o") {
        (8, digits)
    } else if let Some(digits) = digits.strip_prefix("0b") {
        (2, digits)
    } else {
        (10, digits)
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c == '_' || c.is_digit(radix))
    {
        return Err(Diagnostic::new(offset, "malformed integer literal"));
    }
    Ok((negative, radix, digits))
}

pub(crate) fn integer(text: &str, offset: usize, ty: Integer) -> Result<String> {
    let (negative, radix, digits) = integer_parts(text, offset)?;
    let outside = || {
        Diagnostic::new(
            offset,
            format!("integer literal is outside {} range", ty.name()),
        )
    };
    let magnitude = u128::from_str_radix(&digits.replace('_', ""), radix).map_err(|_| outside())?;
    let limit = if negative && ty.signed {
        1_u128 << (ty.bits - 1)
    } else {
        ty.max()
    };
    if magnitude > limit || (negative && !ty.signed && magnitude != 0) {
        return Err(outside());
    }
    Ok(if negative && magnitude != 0 {
        format!("-{magnitude}")
    } else {
        magnitude.to_string()
    })
}

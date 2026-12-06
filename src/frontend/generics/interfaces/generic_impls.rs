use super::super::{
    BTreeMap, BoundRequirement, Diagnostic, E, Environment, Expansion, Expression, HashSet, P,
    Result, Token, Type, TypeExpr, TypeKind, Types, renamed, syntax,
};

#[derive(Default)]
struct ImplBindings {
    declared_type_names: HashSet<String>,
    declared_value_names: BTreeMap<String, TypeExpr>,
    type_params: BTreeMap<String, Type>,
    type_exprs: BTreeMap<String, TypeExpr>,
    value_params: BTreeMap<String, (TypeExpr, String)>,
}

impl Expansion {
    pub(super) fn impl_pattern(
        &self,
        interface: usize,
        target_ty: Type,
    ) -> Option<(usize, syntax::Implementation)> {
        self.impl_patterns
            .iter()
            .find(|((id, ty), _)| *id == interface && *ty == target_ty)
            .map(|(_, entry)| entry.clone())
    }

    pub(super) fn record_impl_pattern(
        &mut self,
        interface: usize,
        target_ty: Type,
        file: usize,
        decl: &syntax::Implementation,
    ) {
        if let Some((_, entry)) = self
            .impl_patterns
            .iter_mut()
            .find(|((id, ty), _)| *id == interface && *ty == target_ty)
        {
            *entry = (file, decl.clone());
        } else {
            self.impl_patterns
                .push(((interface, target_ty), (file, decl.clone())));
        }
    }

    fn impl_pattern_matches(
        &mut self,
        impl_file: usize,
        decl: &syntax::Implementation,
        target_ty: Type,
        target_expr: Option<&TypeExpr>,
    ) -> Result<Option<ImplBindings>> {
        let mut bindings = ImplBindings::default();
        for param in &decl.generics {
            match param {
                P::Type(name, _) => {
                    bindings.declared_type_names.insert(name.text.clone());
                }
                P::Value(name, ty_expr) => {
                    bindings
                        .declared_value_names
                        .insert(name.text.clone(), ty_expr.clone());
                }
            }
        }
        if !self.unify_type_pattern(
            impl_file,
            &decl.lifetimes,
            &decl.ty,
            target_ty,
            target_expr,
            &mut bindings,
        )? {
            return Ok(None);
        }
        Ok(Some(bindings))
    }

    fn build_generic_impl_env(
        &mut self,
        impl_file: usize,
        decl: &syntax::Implementation,
        target_ty: Type,
        offset: usize,
        parent_env: Option<&Environment>,
        target_expr: Option<&TypeExpr>,
    ) -> Result<Option<Environment>> {
        let Some(bindings) = self.impl_pattern_matches(impl_file, decl, target_ty, target_expr)?
        else {
            return Ok(None);
        };
        let impl_offset = decl
            .interface
            .as_ref()
            .map_or(decl.ty.token.offset, |token| token.offset);
        if bindings.type_params.len() != bindings.declared_type_names.len()
            || bindings.value_params.len() != bindings.declared_value_names.len()
        {
            return Err(Diagnostic::new(
                impl_offset,
                "generic implementation parameters must all be constrained by the target type",
            ));
        }
        let mut impl_env = Environment::default();
        let fallback_parent = Environment::default();
        let parent = parent_env.unwrap_or(&fallback_parent);
        for param in &decl.generics {
            match param {
                P::Type(param_name, bounds) => {
                    let concrete_ty = bindings.type_params[&param_name.text];
                    impl_env.types.insert(
                        param_name.text.clone(),
                        TypeExpr {
                            token: param_name.clone(),
                            kind: TypeKind::Resolved(concrete_ty),
                        },
                    );
                    if self.project.symbols.is_some() {
                        impl_env
                            .type_origins
                            .insert(param_name.text.clone(), (impl_file, param_name.clone()));
                    }
                    for bound in bounds {
                        if self
                            .check_bound_requirement(
                                &BoundRequirement {
                                    owner: impl_file,
                                    ty: concrete_ty,
                                    target_expr: bindings.type_exprs.get(&param_name.text),
                                    param_name,
                                    bound,
                                    offset: if offset != 0 { offset } else { impl_offset },
                                },
                                parent,
                                &mut impl_env,
                            )
                            .is_err()
                        {
                            return Ok(None);
                        }
                    }
                }
                P::Value(param_name, _) => {
                    let (val_ty, val_text) = &bindings.value_params[&param_name.text];
                    impl_env.values.insert(
                        param_name.text.clone(),
                        Expression {
                            token: renamed(param_name, val_text.clone()),
                            kind: E::Literal,
                        },
                    );
                    impl_env
                        .value_types
                        .insert(param_name.text.clone(), val_ty.clone());
                }
            }
        }
        Ok(Some(impl_env))
    }

    pub(in crate::frontend::generics) fn ensure_all_matching_implementations(
        &mut self,
        target_ty: Type,
        parent_env: &Environment,
        target_expr: Option<&TypeExpr>,
    ) -> Result<()> {
        let interfaces: Vec<usize> = self
            .generic_implementations
            .iter()
            .filter_map(|(file, decl)| {
                decl.interface
                    .as_ref()
                    .and_then(|token| self.interface(*file, token).ok())
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for interface in interfaces {
            self.ensure_implementation(target_ty, interface, 0, Some(parent_env), target_expr)?;
        }
        self.ensure_inherent_implementations(target_ty, Some(parent_env), target_expr, None)?;
        Ok(())
    }

    pub(in crate::frontend::generics) fn ensure_inherent_implementations(
        &mut self,
        target_ty: Type,
        parent_env: Option<&Environment>,
        target_expr: Option<&TypeExpr>,
        skip_index: Option<usize>,
    ) -> Result<()> {
        let candidates = self.generic_implementations.clone();
        for (idx, (impl_file, decl)) in candidates.into_iter().enumerate() {
            if decl.interface.is_some()
                || skip_index == Some(idx)
                || self.instantiated_inherent_impls.contains(&(idx, target_ty))
                || self.checking_inherent_impls.contains(&(idx, target_ty))
            {
                continue;
            }
            self.checking_inherent_impls.push((idx, target_ty));
            let result = (|| -> Result<()> {
                let Some(impl_env) = self.build_generic_impl_env(
                    impl_file,
                    &decl,
                    target_ty,
                    0,
                    parent_env,
                    target_expr,
                )?
                else {
                    return Ok(());
                };
                if !self.instantiated_inherent_impls.contains(&(idx, target_ty)) {
                    self.instantiated_inherent_impls.push((idx, target_ty));
                }
                self.inherent_implementation_with(
                    impl_file,
                    &decl,
                    Some(target_ty),
                    Some(&impl_env),
                )
            })();
            self.checking_inherent_impls
                .retain(|entry| *entry != (idx, target_ty));
            result?;
        }
        Ok(())
    }

    pub(in crate::frontend::generics) fn ensure_implementation(
        &mut self,
        target_ty: Type,
        interface: usize,
        offset: usize,
        parent_env: Option<&Environment>,
        target_expr: Option<&TypeExpr>,
    ) -> Result<()> {
        if self.instantiated_impls.contains(&(interface, target_ty)) {
            if let Some(expr) = target_expr
                && let Some((impl_file, decl)) = self.impl_pattern(interface, target_ty)
                && self
                    .impl_pattern_matches(impl_file, &decl, target_ty, Some(expr))?
                    .is_none()
                && offset != 0
            {
                return Err(Diagnostic::new(
                    offset,
                    format!(
                        "type does not implement required interface '{}'",
                        self.interfaces[interface].declaration.name.text
                    ),
                ));
            }
            return Ok(());
        }
        if self.checking_impls.contains(&(interface, target_ty)) {
            return Ok(());
        }
        let concrete_exists = self
            .implementations
            .iter()
            .any(|i| i.interface == Some(interface) && i.ty == target_ty);
        if concrete_exists
            && let Some(expr) = target_expr
            && let Some((impl_file, decl)) = self.impl_pattern(interface, target_ty)
            && self
                .impl_pattern_matches(impl_file, &decl, target_ty, Some(expr))?
                .is_none()
        {
            if offset != 0 {
                return Err(Diagnostic::new(
                    offset,
                    format!(
                        "type does not implement required interface '{}'",
                        self.interfaces[interface].declaration.name.text
                    ),
                ));
            }
            return Ok(());
        }
        self.checking_impls.push((interface, target_ty));
        let result = (|| -> Result<()> {
            let candidates = self.generic_implementations.clone();
            let mut matched: Option<(usize, syntax::Implementation, Environment)> = None;
            for (impl_file, decl) in candidates {
                let Some(interface_token) = &decl.interface else {
                    continue;
                };
                let Ok(decl_interface) = self.interface(impl_file, interface_token) else {
                    continue;
                };
                if decl_interface != interface {
                    continue;
                }
                let Some(impl_env) = self.build_generic_impl_env(
                    impl_file,
                    &decl,
                    target_ty,
                    offset,
                    parent_env,
                    target_expr,
                )?
                else {
                    continue;
                };
                if matched.is_some() {
                    return Err(Diagnostic::new(
                        interface_token.offset,
                        "overlapping interface implementation",
                    ));
                }
                matched = Some((impl_file, decl, impl_env));
            }
            if let Some((impl_file, decl, impl_env)) = matched {
                let impl_offset = decl
                    .interface
                    .as_ref()
                    .map_or(decl.ty.token.offset, |token| token.offset);
                if concrete_exists {
                    return Err(Diagnostic::new(
                        impl_offset,
                        "overlapping interface implementation",
                    ));
                }
                if !self.instantiated_impls.contains(&(interface, target_ty)) {
                    self.instantiated_impls.push((interface, target_ty));
                }
                self.record_impl_pattern(interface, target_ty, impl_file, &decl);
                self.implementation_with(impl_file, &decl, Some(target_ty), Some(&impl_env))?;
            } else if !concrete_exists {
                if self.interfaces[interface].builtin {
                    self.synthesize_builtin_impl(interface, target_ty, offset, parent_env)?;
                }
            } else if !self.instantiated_impls.contains(&(interface, target_ty)) {
                self.instantiated_impls.push((interface, target_ty));
            }
            Ok(())
        })();
        self.checking_impls
            .retain(|entry| *entry != (interface, target_ty));
        result
    }

    fn unify_type_pattern(
        &mut self,
        impl_file: usize,
        impl_lifetimes: &[Token],
        pattern: &TypeExpr,
        target_ty: Type,
        target_expr: Option<&TypeExpr>,
        bindings: &mut ImplBindings,
    ) -> Result<bool> {
        match &pattern.kind {
            TypeKind::Name => {
                if bindings.declared_type_names.contains(&pattern.token.text) {
                    if let Some(&prev) = bindings.type_params.get(&pattern.token.text) {
                        return Ok(prev == target_ty);
                    }
                    bindings
                        .type_params
                        .insert(pattern.token.text.clone(), target_ty);
                    if let Some(expr) = target_expr {
                        bindings
                            .type_exprs
                            .insert(pattern.token.text.clone(), expr.clone());
                    }
                    return Ok(true);
                }
                let Ok(concrete) = self.types.resolve(&self.project, impl_file, pattern) else {
                    return Ok(false);
                };
                Ok(concrete == target_ty)
            }
            TypeKind::Reference {
                inner,
                mutable,
                lifetime,
            } => {
                let Type::Aggregate(key) = target_ty else {
                    return Ok(false);
                };
                let crate::aggregate::Shape::Reference {
                    inner: target_inner,
                    mutable: target_mut,
                } = self.types.get(key).clone()
                else {
                    return Ok(false);
                };
                if *mutable != target_mut {
                    return Ok(false);
                }
                if let Some(lt) = lifetime {
                    if lt.text != "'static"
                        && !impl_lifetimes.iter().any(|decl_lt| decl_lt.text == lt.text)
                    {
                        return Err(Diagnostic::new(
                            lt.offset,
                            "undeclared lifetime parameter in implementation target",
                        ));
                    }
                    if lt.text == "'static" {
                        let is_static = matches!(
                            target_expr.map(|e| &e.kind),
                            Some(TypeKind::Reference {
                                lifetime: Some(target_lt),
                                ..
                            }) if target_lt.text == "'static"
                        );
                        if !is_static {
                            return Ok(false);
                        }
                    }
                }
                let target_inner_expr = target_expr.and_then(|e| {
                    if let TypeKind::Reference { inner, .. } = &e.kind {
                        Some(inner.as_ref())
                    } else {
                        None
                    }
                });
                self.unify_type_pattern(
                    impl_file,
                    impl_lifetimes,
                    inner,
                    target_inner,
                    target_inner_expr,
                    bindings,
                )
            }
            TypeKind::Tuple(elements) => {
                let Type::Aggregate(key) = target_ty else {
                    return Ok(false);
                };
                let crate::aggregate::Shape::Tuple(target_elems) = self.types.get(key).clone()
                else {
                    return Ok(false);
                };
                if elements.len() != target_elems.len() {
                    return Ok(false);
                }
                let target_elems_expr = target_expr.and_then(|e| {
                    if let TypeKind::Tuple(items) = &e.kind {
                        Some(items.as_slice())
                    } else {
                        None
                    }
                });
                for (index, (pat, elem)) in elements.iter().zip(target_elems).enumerate() {
                    if !self.unify_type_pattern(
                        impl_file,
                        impl_lifetimes,
                        pat,
                        elem,
                        target_elems_expr.and_then(|items| items.get(index)),
                        bindings,
                    )? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            TypeKind::Array(elem_pat, size_tok) => {
                let Type::Aggregate(key) = target_ty else {
                    return Ok(false);
                };
                let crate::aggregate::Shape::Array { element, length } =
                    self.types.get(key).clone()
                else {
                    return Ok(false);
                };
                let target_elem_expr = target_expr.and_then(|e| {
                    if let TypeKind::Array(inner, _) = &e.kind {
                        Some(inner.as_ref())
                    } else {
                        None
                    }
                });
                if !self.unify_type_pattern(
                    impl_file,
                    impl_lifetimes,
                    elem_pat,
                    element,
                    target_elem_expr,
                    bindings,
                )? {
                    return Ok(false);
                }
                if let Some(param_ty) = bindings.declared_value_names.get(&size_tok.text).cloned() {
                    let expected_ty = self.types.resolve(&self.project, impl_file, &param_ty)?;
                    let val_expr = TypeExpr {
                        token: renamed(size_tok, length.to_string()),
                        kind: TypeKind::Name,
                    };
                    let Ok(val_str) = Types::resolve_comptime_type_arg(
                        &self.project,
                        impl_file,
                        &val_expr,
                        expected_ty,
                    ) else {
                        return Ok(false);
                    };
                    if let Some((_, prev)) = bindings.value_params.get(&size_tok.text) {
                        return Ok(*prev == val_str);
                    }
                    bindings
                        .value_params
                        .insert(size_tok.text.clone(), (param_ty, val_str));
                    return Ok(true);
                }
                let len = crate::constants::length(&self.project, impl_file, size_tok)?;
                Ok(len == length)
            }
            TypeKind::Applied(pat_args) => {
                if matches!(pattern.token.text.as_str(), "Slice" | "SliceMut")
                    && Types::builtin_generic(&self.project, impl_file, &pattern.token.text)
                {
                    let mutable = pattern.token.text == "SliceMut";
                    let Some((target_elem, target_mut)) = self.types.slice_parts(target_ty) else {
                        return Ok(false);
                    };
                    if target_mut != mutable {
                        return Ok(false);
                    }
                    let (pat_lt, pat_elem) = match pat_args.as_slice() {
                        [lt] if lt.token.text.starts_with('\'') => (Some(lt), None),
                        [elem] if !elem.token.text.starts_with('\'') => (None, Some(elem)),
                        [lt, elem]
                            if lt.token.text.starts_with('\'')
                                && !elem.token.text.starts_with('\'') =>
                        {
                            (Some(lt), Some(elem))
                        }
                        _ => return Ok(false),
                    };
                    let target_args = target_expr.and_then(|e| {
                        if let TypeKind::Applied(args) = &e.kind {
                            Some(args.as_slice())
                        } else {
                            None
                        }
                    });
                    let target_has_lt = target_args.is_some_and(|args| {
                        args.first().is_some_and(|a| a.token.text.starts_with('\''))
                    });
                    if let Some(lt) = pat_lt {
                        if lt.token.text != "'static"
                            && !impl_lifetimes
                                .iter()
                                .any(|decl_lt| decl_lt.text == lt.token.text)
                        {
                            return Err(Diagnostic::new(
                                lt.token.offset,
                                "undeclared lifetime parameter in implementation target",
                            ));
                        }
                        if lt.token.text == "'static" {
                            let is_static = target_args.is_some_and(|args| {
                                target_has_lt && args[0].token.text == "'static"
                            });
                            if !is_static {
                                return Ok(false);
                            }
                        }
                    }
                    if let Some(elem) = pat_elem {
                        let target_elem_expr = target_args.and_then(|args| {
                            if target_has_lt {
                                args.get(1)
                            } else {
                                args.first()
                            }
                        });
                        return self.unify_type_pattern(
                            impl_file,
                            impl_lifetimes,
                            elem,
                            target_elem,
                            target_elem_expr,
                            bindings,
                        );
                    }
                    return Ok(target_elem == Types::u8_type());
                }
                if let Some(kind) = crate::memory::Kind::parse(&pattern.token.text)
                    && kind.borrows()
                    && Types::builtin_generic(&self.project, impl_file, &pattern.token.text)
                {
                    return Ok(target_ty == self.types.memory(kind));
                }
                if pattern.token.text == "Option"
                    && pat_args.len() == 1
                    && Types::builtin_generic(&self.project, impl_file, "Option")
                {
                    let Type::Aggregate(key) = target_ty else {
                        return Ok(false);
                    };
                    let crate::aggregate::Shape::Enumeration {
                        kind: crate::aggregate::EnumerationKind::Option,
                        variants,
                    } = self.types.get(key).clone()
                    else {
                        return Ok(false);
                    };
                    let Some(Some(payload)) = variants
                        .iter()
                        .find(|v| v.name == "Some")
                        .map(|v| v.payload)
                    else {
                        return Ok(false);
                    };
                    let Type::Aggregate(tuple_key) = payload else {
                        return Ok(false);
                    };
                    let crate::aggregate::Shape::Tuple(elems) = self.types.get(tuple_key).clone()
                    else {
                        return Ok(false);
                    };
                    let target_opt_expr = target_expr.and_then(|e| {
                        if let TypeKind::Applied(args) = &e.kind {
                            args.first()
                        } else {
                            None
                        }
                    });
                    return self.unify_type_pattern(
                        impl_file,
                        impl_lifetimes,
                        &pat_args[0],
                        elems[0],
                        target_opt_expr,
                        bindings,
                    );
                }
                if pattern.token.text == "Result"
                    && pat_args.len() == 2
                    && Types::builtin_generic(&self.project, impl_file, "Result")
                {
                    let Type::Aggregate(key) = target_ty else {
                        return Ok(false);
                    };
                    let crate::aggregate::Shape::Enumeration {
                        kind: crate::aggregate::EnumerationKind::Result,
                        variants,
                    } = self.types.get(key).clone()
                    else {
                        return Ok(false);
                    };
                    let (Some(Some(ok_p)), Some(Some(err_p))) = (
                        variants.iter().find(|v| v.name == "Ok").map(|v| v.payload),
                        variants.iter().find(|v| v.name == "Err").map(|v| v.payload),
                    ) else {
                        return Ok(false);
                    };
                    let (Type::Aggregate(ok_k), Type::Aggregate(err_k)) = (ok_p, err_p) else {
                        return Ok(false);
                    };
                    let (
                        crate::aggregate::Shape::Tuple(ok_e),
                        crate::aggregate::Shape::Tuple(err_e),
                    ) = (self.types.get(ok_k).clone(), self.types.get(err_k).clone())
                    else {
                        return Ok(false);
                    };
                    let target_res_args = target_expr.and_then(|e| {
                        if let TypeKind::Applied(args) = &e.kind {
                            Some(args.as_slice())
                        } else {
                            None
                        }
                    });
                    return Ok(self.unify_type_pattern(
                        impl_file,
                        impl_lifetimes,
                        &pat_args[0],
                        ok_e[0],
                        target_res_args.and_then(|args| args.first()),
                        bindings,
                    )? && self.unify_type_pattern(
                        impl_file,
                        impl_lifetimes,
                        &pat_args[1],
                        err_e[0],
                        target_res_args.and_then(|args| args.get(1)),
                        bindings,
                    )?);
                }
                let Type::Aggregate(key) = target_ty else {
                    return Ok(false);
                };
                let Some((inst_file, inst_name, inst_lifetimes, inst_args)) =
                    self.types.instantiated_from.get(&key.c_name()).cloned()
                else {
                    return Ok(false);
                };
                let (candidates, _) =
                    crate::aggregate::lookup_declaration(&self.project, impl_file, &pattern.token);
                let [(decl_file, decl)] = candidates.as_slice() else {
                    return Ok(false);
                };
                if *decl_file != inst_file || decl.name().text != inst_name {
                    return Ok(false);
                }
                let decl_lifetimes_len = decl.lifetimes().len();
                let decl_params = decl.generics().to_vec();
                let leading_lifetimes = pat_args
                    .iter()
                    .take_while(|a| {
                        matches!(a.kind, TypeKind::Name) && a.token.text.starts_with('\'')
                    })
                    .count();
                if leading_lifetimes != 0 && leading_lifetimes != decl_lifetimes_len {
                    return Ok(false);
                }
                let target_args = target_expr.and_then(|e| {
                    if let TypeKind::Applied(args) = &e.kind {
                        Some(args.as_slice())
                    } else {
                        None
                    }
                });
                let target_leading = target_args.map_or(0, |args| {
                    args.iter()
                        .take_while(|a| {
                            matches!(a.kind, TypeKind::Name) && a.token.text.starts_with('\'')
                        })
                        .count()
                });
                for (index, lt) in pat_args[..leading_lifetimes].iter().enumerate() {
                    if lt.token.text != "'static"
                        && !impl_lifetimes
                            .iter()
                            .any(|decl_lt| decl_lt.text == lt.token.text)
                    {
                        return Err(Diagnostic::new(
                            lt.token.offset,
                            "undeclared lifetime parameter in implementation target",
                        ));
                    }
                    if lt.token.text == "'static" {
                        let is_static = if let Some(args) = target_args {
                            index < target_leading && args[index].token.text == "'static"
                        } else {
                            inst_lifetimes
                                .get(index)
                                .is_some_and(|target_lt| target_lt == "'static")
                        };
                        if !is_static {
                            return Ok(false);
                        }
                    }
                }
                let pat_rest = &pat_args[leading_lifetimes..];
                if pat_rest.len() != inst_args.len() || pat_rest.len() != decl_params.len() {
                    return Ok(false);
                }
                for (index, (pat_arg, inst_arg)) in pat_rest.iter().zip(inst_args).enumerate() {
                    match inst_arg {
                        crate::aggregate::InstanceArg::Type(concrete_arg_ty) => {
                            if !self.unify_type_pattern(
                                impl_file,
                                impl_lifetimes,
                                pat_arg,
                                concrete_arg_ty,
                                target_args.and_then(|args| args.get(target_leading + index)),
                                bindings,
                            )? {
                                return Ok(false);
                            }
                        }
                        crate::aggregate::InstanceArg::Value(concrete_val_str) => {
                            if matches!(pat_arg.kind, TypeKind::Name)
                                && let Some(param_ty) = bindings
                                    .declared_value_names
                                    .get(&pat_arg.token.text)
                                    .cloned()
                            {
                                let expected_ty =
                                    self.types.resolve(&self.project, impl_file, &param_ty)?;
                                let val_expr = TypeExpr {
                                    token: renamed(&pat_arg.token, concrete_val_str.clone()),
                                    kind: TypeKind::Name,
                                };
                                let Ok(val_str) = Types::resolve_comptime_type_arg(
                                    &self.project,
                                    impl_file,
                                    &val_expr,
                                    expected_ty,
                                ) else {
                                    return Ok(false);
                                };
                                if let Some((_, prev)) =
                                    bindings.value_params.get(&pat_arg.token.text)
                                {
                                    if *prev != val_str {
                                        return Ok(false);
                                    }
                                } else {
                                    bindings
                                        .value_params
                                        .insert(pat_arg.token.text.clone(), (param_ty, val_str));
                                }
                            } else {
                                let expected_ty = self.types.resolve(
                                    &self.project,
                                    impl_file,
                                    match &decl_params[pat_rest
                                        .iter()
                                        .position(|p| std::ptr::eq(p, pat_arg))
                                        .unwrap()]
                                    {
                                        P::Value(_, ty_expr) => ty_expr,
                                        P::Type(..) => return Ok(false),
                                    },
                                )?;
                                let Ok(pat_val) = Types::resolve_comptime_type_arg(
                                    &self.project,
                                    impl_file,
                                    pat_arg,
                                    expected_ty,
                                ) else {
                                    return Ok(false);
                                };
                                if pat_val != concrete_val_str {
                                    return Ok(false);
                                }
                            }
                        }
                    }
                }
                Ok(true)
            }
            TypeKind::Resolved(concrete) => Ok(*concrete == target_ty),
        }
    }
}

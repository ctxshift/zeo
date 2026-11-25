use super::{
    BoundRequirement, Diagnostic, E, Environment, Expansion, Expression, Failure, P, Result, Type,
    TypeExpr, TypeKind, Types, interfaces, renamed, rewrite,
};
use std::fmt::Write as _;

impl Expansion {
    pub(super) fn check_bound_requirement(
        &mut self,
        requirement: &BoundRequirement<'_>,
        parent: &Environment,
        env: &mut Environment,
    ) -> Result<()> {
        let BoundRequirement {
            owner,
            ty,
            target_expr,
            param_name,
            bound,
            offset,
        } = *requirement;
        if bound.text == "Copy" {
            if self.types.noncopy(ty)
                || self.types.carries_borrow(ty)
                || self.types.contains_result(ty)
            {
                return Err(Diagnostic::new(
                    offset,
                    "Copy requires a copyable value type without owned resources, borrows, or pending Results",
                ));
            }
            return Ok(());
        }
        if bound.text == "AsyncTask" {
            let Some((crate::tasks::Kind::Value, task)) = self.types.task(ty) else {
                return Err(Diagnostic::new(
                    offset,
                    "AsyncTask requires an unstarted task type",
                ));
            };
            env.types.insert(
                format!("{}.Output", param_name.text),
                TypeExpr {
                    token: bound.clone(),
                    kind: TypeKind::Resolved(task.result),
                },
            );
            return Ok(());
        }
        let interface = self.interface(owner, bound)?;
        if self.abstract_mode && parent.bounds.contains(&(ty, interface)) {
            env.bounds.push((ty, interface));
            let root = parent
                .types
                .iter()
                .find(|(name, expression)| {
                    !name.contains('.')
                        && matches!(expression.kind, TypeKind::Resolved(found) if found == ty)
                })
                .map(|(name, _)| name.clone())
                .ok_or_else(|| Diagnostic::new(offset, "missing abstract interface type"))?;
            for item in &self.interfaces[interface].declaration.types {
                let key = format!("{root}.{}", item.name.text);
                let value = parent
                    .types
                    .get(&key)
                    .ok_or_else(|| Diagnostic::new(offset, "missing abstract associated type"))?;
                env.types.insert(
                    format!("{}.{}", param_name.text, item.name.text),
                    value.clone(),
                );
            }
            let root_prefix = format!("{root}.");
            let target_prefix = format!("{}.", param_name.text);
            for (name, target) in &parent.methods {
                if let Some(rest) = name.strip_prefix(&root_prefix) {
                    env.methods
                        .insert(format!("{target_prefix}{rest}"), target.clone());
                }
            }
            for (name, target) in &parent.constants {
                if let Some(rest) = name.strip_prefix(&root_prefix) {
                    env.constants
                        .insert(format!("{target_prefix}{rest}"), target.clone());
                }
            }
            for candidate in &parent.candidates {
                if candidate.receiver == ty && candidate.interface == Some(interface) {
                    let mut candidate = candidate.clone();
                    if let Some(binding) = &candidate.binding
                        && let Some(rest) = binding.strip_prefix(&root_prefix)
                    {
                        candidate.binding = Some(format!("{target_prefix}{rest}"));
                    }
                    env.candidates.push(candidate);
                }
            }
            return Ok(());
        }
        self.ensure_implementation(ty, interface, offset, Some(parent), target_expr)?;
        let implementation = self
            .implementations
            .iter()
            .find(|i| i.interface == Some(interface) && i.ty == ty)
            .ok_or_else(|| {
                Diagnostic::new(
                    offset,
                    format!(
                        "type does not implement required interface '{}'",
                        self.interfaces[interface].declaration.name.text
                    ),
                )
            })?;
        interfaces::merge_contract(
            env,
            implementation.environment("Self", param_name),
            &param_name.text,
            bound,
        )
    }

    pub(super) fn check_type_bounds(
        &mut self,
        file: usize,
        expr: &TypeExpr,
        env: &Environment,
    ) -> Result<()> {
        self.check_type_bounds_with_impls(file, expr, env, true)
    }

    pub(super) fn check_type_bounds_only(
        &mut self,
        file: usize,
        expr: &TypeExpr,
        env: &Environment,
    ) -> Result<()> {
        self.check_type_bounds_with_impls(file, expr, env, false)
    }

    fn check_type_bounds_with_impls(
        &mut self,
        file: usize,
        expr: &TypeExpr,
        env: &Environment,
        instantiate_impls: bool,
    ) -> Result<()> {
        if matches!(expr.kind, TypeKind::Resolved(_))
            || (matches!(expr.kind, TypeKind::Name) && expr.token.text.starts_with('\''))
        {
            return Ok(());
        }
        match &expr.kind {
            TypeKind::Reference { inner, .. } | TypeKind::Array(inner, _) => {
                self.check_type_bounds_with_impls(file, inner, env, instantiate_impls)?;
            }
            TypeKind::Tuple(items) => {
                for item in items {
                    self.check_type_bounds_with_impls(file, item, env, instantiate_impls)?;
                }
            }
            TypeKind::Applied(items) => {
                let is_value_or_lifetime = |item: &TypeExpr| {
                    matches!(item.kind, TypeKind::Name)
                        && (item.token.text.starts_with('\'')
                            || env.constants.contains_key(&item.token.text)
                            || env.values.contains_key(&item.token.text)
                            || env.value_types.contains_key(&item.token.text)
                            || matches!(item.token.text.as_str(), "true" | "false")
                            || item
                                .token
                                .text
                                .as_bytes()
                                .first()
                                .is_some_and(|b| b.is_ascii_digit() || *b == b'-'))
                };
                for item in items {
                    if !is_value_or_lifetime(item) {
                        self.check_type_bounds_with_impls(file, item, env, instantiate_impls)?;
                    }
                }
            }
            TypeKind::Name | TypeKind::Resolved(_) => {}
        }
        if matches!(expr.kind, TypeKind::Name | TypeKind::Applied(_)) {
            let (candidates, _) =
                crate::aggregate::lookup_declaration(&self.project, file, &expr.token);
            if let [(decl_file, decl)] = candidates.as_slice()
                && (!decl.generics().is_empty() || !decl.lifetimes().is_empty())
            {
                let decl_file = *decl_file;
                let decl_name = decl.name().text.clone();
                let lifetime_params_len = decl.lifetimes().len();
                let parameters = decl.generics().to_vec();
                let body_types: Vec<TypeExpr> = match decl {
                    crate::aggregate::Declaration::Record(record) => {
                        record.fields.iter().map(|(_, ty, _)| ty.clone()).collect()
                    }
                    crate::aggregate::Declaration::Enumeration(enumeration) => enumeration
                        .variants
                        .iter()
                        .flat_map(|(_, payload)| match payload {
                            crate::syntax::Payload::Unit => Vec::new(),
                            crate::syntax::Payload::Tuple(elements) => elements.clone(),
                            crate::syntax::Payload::Record(fields) => {
                                fields.iter().map(|(_, ty, _)| ty.clone()).collect()
                            }
                        })
                        .collect(),
                };
                let all_arguments: &[TypeExpr] = match &expr.kind {
                    TypeKind::Applied(args) => args.as_slice(),
                    _ => &[],
                };
                let leading_lifetimes = all_arguments
                    .iter()
                    .take_while(|a| {
                        matches!(a.kind, TypeKind::Name) && a.token.text.starts_with('\'')
                    })
                    .count();
                if leading_lifetimes != 0 && leading_lifetimes != lifetime_params_len {
                    return Err(Diagnostic::new(
                        expr.token.offset,
                        format!(
                            "type '{}' expects {} lifetime arguments",
                            expr.token.text, lifetime_params_len
                        ),
                    ));
                }
                let rest_arguments = &all_arguments[leading_lifetimes..];
                if rest_arguments.len() != parameters.len() {
                    return Err(Diagnostic::new(
                        expr.token.offset,
                        format!(
                            "type '{}' expects {} type arguments",
                            expr.token.text,
                            parameters.len()
                        ),
                    ));
                }
                let mut child_env = Environment::default();
                let mut check_key = format!("{decl_file}:{decl_name}");
                let mut substituted_args = all_arguments.to_vec();
                for (index, (parameter, argument)) in
                    parameters.iter().zip(rest_arguments).enumerate()
                {
                    match parameter {
                        P::Type(param_name, bounds) => {
                            let mut arg_copy = argument.clone();
                            if self.abstract_mode {
                                rewrite::substitute_abstract_values_in(
                                    &mut arg_copy,
                                    env,
                                    &self.project,
                                    file,
                                );
                            }
                            let arg_ty = self.types.resolve(&self.project, file, &arg_copy)?;
                            if arg_ty == Type::Void || self.types.contains_result(arg_ty) {
                                return Err(Diagnostic::new(
                                    argument.token.offset,
                                    "generic type arguments currently require values without pending Results",
                                ));
                            }
                            let _ = write!(check_key, "|{arg_ty:?}");
                            for bound in bounds {
                                self.check_bound_requirement(
                                    &BoundRequirement {
                                        owner: decl_file,
                                        ty: arg_ty,
                                        target_expr: Some(&arg_copy),
                                        param_name,
                                        bound,
                                        offset: expr.token.offset,
                                    },
                                    env,
                                    &mut child_env,
                                )?;
                            }
                            child_env.types.insert(
                                param_name.text.clone(),
                                TypeExpr {
                                    token: argument.token.clone(),
                                    kind: TypeKind::Resolved(arg_ty),
                                },
                            );
                        }
                        P::Value(param_name, param_ty_expr) => {
                            let mut param_ty = param_ty_expr.clone();
                            rewrite::ty(&mut param_ty, &child_env, &self.project, decl_file)?;
                            let expected_ty =
                                self.types.resolve(&self.project, decl_file, &param_ty)?;
                            if !matches!(expected_ty, Type::Bool | Type::Integer(_)) {
                                return Err(Diagnostic::new(
                                    param_ty.token.offset,
                                    "comptime value parameters currently require bool or integer types",
                                ));
                            }
                            if self.abstract_mode
                                && matches!(argument.kind, TypeKind::Name)
                                && let Some(actual_ty) = env.value_types.get(&argument.token.text)
                            {
                                let actual_resolved =
                                    self.types.resolve(&self.project, file, actual_ty)?;
                                if actual_resolved != expected_ty {
                                    return Err(Diagnostic::new(
                                        argument.token.offset,
                                        "comptime argument type does not match parameter",
                                    ));
                                }
                                child_env
                                    .value_types
                                    .insert(param_name.text.clone(), param_ty.clone());
                                let dummy = if expected_ty == Type::Bool {
                                    "false"
                                } else {
                                    "1"
                                };
                                substituted_args[leading_lifetimes + index].token.text =
                                    dummy.into();
                                let _ = write!(check_key, "|abs:{actual_resolved:?}");
                                continue;
                            }
                            let value = Types::resolve_comptime_type_arg(
                                &self.project,
                                file,
                                argument,
                                expected_ty,
                            )?;
                            let _ = write!(check_key, "|val:{expected_ty:?}={value}");
                            child_env.values.insert(
                                param_name.text.clone(),
                                Expression {
                                    token: renamed(&argument.token, value),
                                    kind: E::Literal,
                                },
                            );
                            child_env
                                .value_types
                                .insert(param_name.text.clone(), param_ty);
                        }
                    }
                }
                if self.checking_types.insert(check_key) {
                    for mut body_ty in body_types {
                        rewrite::ty_preserving_abstract_values(
                            &mut body_ty,
                            &child_env,
                            &self.project,
                            decl_file,
                        )?;
                        self.check_type_bounds_with_impls(
                            decl_file,
                            &body_ty,
                            &child_env,
                            instantiate_impls,
                        )?;
                    }
                }
                let extra_types: Vec<(String, Type)> = child_env
                    .types
                    .iter()
                    .filter_map(|(key, value)| {
                        if key.contains('.')
                            && let TypeKind::Resolved(resolved) = value.kind
                        {
                            Some((key.clone(), resolved))
                        } else {
                            None
                        }
                    })
                    .collect();
                if !extra_types.is_empty() {
                    let extra_refs: Vec<(&str, Type)> =
                        extra_types.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                    self.types.named_instantiated_with(
                        &self.project,
                        file,
                        &expr.token,
                        Some(&substituted_args),
                        &extra_refs,
                    )?;
                }
            }
        }
        if instantiate_impls {
            let mut expr_copy = expr.clone();
            if self.abstract_mode {
                rewrite::substitute_abstract_values_in(&mut expr_copy, env, &self.project, file);
            }
            if let Ok(resolved) = self.types.resolve(&self.project, file, &expr_copy) {
                self.ensure_all_matching_implementations(resolved, env, Some(&expr_copy))?;
            }
        }
        Ok(())
    }

    pub(super) fn check_non_generic_type_uses(&mut self) -> std::result::Result<(), Failure> {
        let mut type_uses = Vec::new();
        for (file, source) in self.project.sources.iter().enumerate() {
            for record in &source.unit.records {
                if record.generics.is_empty() && record.lifetimes.is_empty() {
                    for (_, ty, _) in &record.fields {
                        type_uses.push((file, ty.clone()));
                    }
                }
            }
            for enumeration in &source.unit.enumerations {
                if enumeration.generics.is_empty() && enumeration.lifetimes.is_empty() {
                    for (_, payload) in &enumeration.variants {
                        match payload {
                            crate::syntax::Payload::Unit => {}
                            crate::syntax::Payload::Tuple(elements) => {
                                for ty in elements {
                                    type_uses.push((file, ty.clone()));
                                }
                            }
                            crate::syntax::Payload::Record(fields) => {
                                for (_, ty, _) in fields {
                                    type_uses.push((file, ty.clone()));
                                }
                            }
                        }
                    }
                }
            }
            for item in &source.unit.constants {
                type_uses.push((file, item.ty.clone()));
            }
        }
        let env = Environment::default();
        for (file, ty) in type_uses {
            self.check_type_bounds(file, &ty, &env)
                .map_err(|e| self.project.sources[file].diagnostic(e))?;
        }
        Ok(())
    }
}

use super::{
    Diagnostic, Environment, Expansion, Failure, HashMap, HashSet, P, Result, Token, Type,
    TypeExpr, TypeKind, interfaces, rewrite,
};

impl Expansion {
    fn abstract_environment(
        &mut self,
        prefix: &str,
        file: usize,
        generics: &[P],
        forbidden: &[&Token],
        extra_params: Option<&mut Vec<(Token, TypeExpr)>>,
    ) -> Result<Environment> {
        let mut env = Environment::default();
        let mut names = HashSet::new();
        let mut extra_params = extra_params;
        for parameter in generics {
            let name = match parameter {
                P::Type(name, _) | P::Value(name, _) => name,
            };
            if !names.insert(&name.text) || forbidden.iter().any(|n| n.text == name.text) {
                return Err(Diagnostic::new(name.offset, "duplicate generic parameter"));
            }
            match parameter {
                P::Type(name, bounds) => {
                    let is_copy = bounds.iter().any(|bound| bound.text == "Copy");
                    let is_async_task = bounds.iter().any(|bound| bound.text == "AsyncTask");
                    if is_copy && is_async_task {
                        return Err(Diagnostic::new(
                            name.offset,
                            "AsyncTask cannot be combined with Copy",
                        ));
                    }
                    let expression =
                        self.opaque(file, name, &format!("{prefix}_{}", name.text), !is_copy)?;
                    let TypeKind::Resolved(ty) = expression.kind else {
                        unreachable!()
                    };
                    env.types.insert(name.text.clone(), expression.clone());
                    if self.project.symbols.is_some() {
                        env.type_origins
                            .insert(name.text.clone(), (file, name.clone()));
                    }
                    for bound in bounds {
                        if bound.text == "Copy" {
                            continue;
                        }
                        if bound.text == "AsyncTask" {
                            let output = self.opaque(
                                file,
                                name,
                                &format!("{prefix}_{}.Output", name.text),
                                true,
                            )?;
                            let TypeKind::Resolved(result) = output.kind else {
                                unreachable!()
                            };
                            let Type::Aggregate(task_key) = ty else {
                                unreachable!()
                            };
                            self.types.abstract_tasks.insert(
                                task_key,
                                crate::tasks::Task {
                                    function: format!("$abstract_task_{prefix}_{}", name.text),
                                    parameters: Vec::new(),
                                    result,
                                },
                            );
                            env.types.insert(format!("{}.Output", name.text), output);
                            continue;
                        }
                        let interface = self.interface(file, bound)?;
                        env.bounds.push((ty, interface));
                        let contract = self.abstract_contract(
                            interface,
                            &expression,
                            &format!("bound_{prefix}_{}_{interface}", name.text),
                            false,
                        )?;
                        interfaces::merge_contract(&mut env, contract, &name.text, bound)?;
                    }
                }
                P::Value(name, ty) => {
                    if !matches!(
                        Type::parse(&ty.token, self.project.settings.pointer_bits),
                        Ok(Type::Bool | Type::Integer(_))
                    ) {
                        return Err(Diagnostic::new(
                            ty.token.offset,
                            "comptime value parameters currently require bool or integer types",
                        ));
                    }
                    if let Some(params) = extra_params.as_deref_mut() {
                        params.push((name.clone(), ty.clone()));
                    }
                    env.value_types.insert(name.text.clone(), ty.clone());
                }
            }
        }
        Ok(env)
    }

    pub(super) fn validate_templates(&mut self) -> std::result::Result<(), Failure> {
        let mut abstracted = Self {
            project: self.project.clone(),
            types: self.types.clone(),
            templates: self.templates.clone(),
            interfaces: self.interfaces.clone(),
            builtin_eq: self.builtin_eq,
            builtin_ord: self.builtin_ord,
            implementations: self.implementations.clone(),
            generic_implementations: self.generic_implementations.clone(),
            instantiated_impls: Vec::new(),
            instantiated_inherent_impls: Vec::new(),
            impl_patterns: self.impl_patterns.clone(),
            checking_impls: Vec::new(),
            checking_inherent_impls: Vec::new(),
            checking_types: HashSet::new(),
            specializations: HashMap::new(),
            abstract_mode: true,
            abstract_comptime_params: HashMap::new(),
            bindings: HashMap::new(),
        };
        for source in &mut abstracted.project.sources {
            for function in &mut source.unit.functions {
                function.signature_only = true;
            }
        }
        for (id, interface) in self.interfaces.iter().enumerate() {
            if interface.builtin {
                continue;
            }
            let file = interface.file;
            let result = (|| -> Result<()> {
                let identity = format!("interface_{id}");
                let ty = abstracted.opaque(file, &interface.declaration.name, &identity, true)?;
                abstracted.abstract_contract(id, &ty, &identity, true)?;
                Ok(())
            })();
            result.map_err(|e| self.project.sources[file].diagnostic(e))?;
        }
        for (file, source) in self.project.sources.iter().enumerate() {
            for record in &source.unit.records {
                if record.generics.is_empty() && record.lifetimes.is_empty() {
                    continue;
                }
                let result = (|| -> Result<()> {
                    validate_lifetimes(&record.lifetimes)?;
                    let env = abstracted.abstract_environment(
                        &format!("record_{file}_{}", record.name.text),
                        file,
                        &record.generics,
                        &[],
                        None,
                    )?;
                    for (_, field_ty, _) in &record.fields {
                        check_declared_lifetimes_in_type(field_ty, &record.lifetimes)?;
                        let mut ty = field_ty.clone();
                        abstracted.rewrite_ty(file, &mut ty, &env)?;
                        abstracted.types.resolve(&abstracted.project, file, &ty)?;
                    }
                    Ok(())
                })();
                result.map_err(|e| self.project.sources[file].diagnostic(e))?;
            }
            for enumeration in &source.unit.enumerations {
                if enumeration.generics.is_empty() && enumeration.lifetimes.is_empty() {
                    continue;
                }
                let result = (|| -> Result<()> {
                    validate_lifetimes(&enumeration.lifetimes)?;
                    let env = abstracted.abstract_environment(
                        &format!("enum_{file}_{}", enumeration.name.text),
                        file,
                        &enumeration.generics,
                        &[],
                        None,
                    )?;
                    for (_, payload) in &enumeration.variants {
                        let tys: Vec<&TypeExpr> = match payload {
                            crate::syntax::Payload::Unit => Vec::new(),
                            crate::syntax::Payload::Tuple(elements) => elements.iter().collect(),
                            crate::syntax::Payload::Record(fields) => {
                                fields.iter().map(|(_, ty, _)| ty).collect()
                            }
                        };
                        for field_ty in tys {
                            check_declared_lifetimes_in_type(field_ty, &enumeration.lifetimes)?;
                            let mut ty = field_ty.clone();
                            abstracted.rewrite_ty(file, &mut ty, &env)?;
                            abstracted.types.resolve(&abstracted.project, file, &ty)?;
                        }
                    }
                    Ok(())
                })();
                result.map_err(|e| self.project.sources[file].diagnostic(e))?;
            }
        }
        for (id, (file, declaration)) in self.generic_implementations.iter().enumerate() {
            let result = (|| -> Result<()> {
                validate_lifetimes(&declaration.lifetimes)?;
                let env = abstracted.abstract_environment(
                    &format!("impl_{id}"),
                    *file,
                    &declaration.generics,
                    &[],
                    None,
                )?;
                check_declared_lifetimes_in_type(&declaration.ty, &declaration.lifetimes)?;
                let mut target_ty_expr = declaration.ty.clone();
                rewrite::ty_preserving_abstract_values(
                    &mut target_ty_expr,
                    &env,
                    &abstracted.project,
                    *file,
                )?;
                abstracted.check_type_bounds_only(*file, &target_ty_expr, &env)?;
                rewrite::substitute_abstract_values_in(
                    &mut target_ty_expr,
                    &env,
                    &abstracted.project,
                    *file,
                );
                let target_ty =
                    abstracted
                        .types
                        .resolve(&abstracted.project, *file, &target_ty_expr)?;
                if declaration.interface.is_none() {
                    abstracted.instantiated_inherent_impls.push((id, target_ty));
                    abstracted.ensure_inherent_implementations(
                        target_ty,
                        Some(&env),
                        Some(&target_ty_expr),
                        Some(id),
                    )?;
                }
                abstracted.implementation_with(*file, declaration, Some(target_ty), Some(&env))?;
                Ok(())
            })();
            result.map_err(|e| self.project.sources[*file].diagnostic(e))?;
        }
        for (id, (file, template)) in self.templates.iter().enumerate() {
            let result = (|| -> Result<()> {
                let mut function = template.clone();
                let forbidden: Vec<&Token> = template.parameters.iter().map(|(n, _)| n).collect();
                let env = abstracted.abstract_environment(
                    &format!("template_{id}"),
                    *file,
                    &template.generics,
                    &forbidden,
                    Some(&mut function.parameters),
                )?;
                function.generics.clear();
                function.name.text = format!("$abstract_{id}");
                abstracted.abstract_comptime_params.insert(
                    (*file, function.name.text.clone()),
                    env.value_types.keys().cloned().collect(),
                );
                abstracted.rewrite_function(*file, &mut function, &env)?;
                abstracted.project.sources[*file]
                    .unit
                    .functions
                    .push(function);
                Ok(())
            })();
            result.map_err(|e| self.project.sources[*file].diagnostic(e))?;
        }
        abstracted.install_methods();
        let program = crate::check::check_generic_templates(
            &abstracted.project,
            abstracted.types,
            &abstracted.abstract_comptime_params,
        )?;
        self.bindings = program.dispatch_bindings;
        Ok(())
    }
}

fn validate_lifetimes(lifetimes: &[Token]) -> Result<()> {
    let mut seen = HashSet::new();
    for name in lifetimes {
        if name.text == "'static" {
            return Err(Diagnostic::new(
                name.offset,
                "'static is a built-in lifetime",
            ));
        }
        if !seen.insert(&name.text) {
            return Err(Diagnostic::new(name.offset, "duplicate lifetime parameter"));
        }
    }
    Ok(())
}

fn check_declared_lifetimes_in_type(expr: &TypeExpr, lifetimes: &[Token]) -> Result<()> {
    match &expr.kind {
        TypeKind::Name => {
            if expr.token.text.starts_with('\'')
                && expr.token.text != "'static"
                && !lifetimes.iter().any(|l| l.text == expr.token.text)
            {
                return Err(Diagnostic::new(
                    expr.token.offset,
                    "undeclared lifetime parameter",
                ));
            }
        }
        TypeKind::Reference {
            inner, lifetime, ..
        } => {
            if let Some(lt) = lifetime
                && lt.text != "'static"
                && !lifetimes.iter().any(|l| l.text == lt.text)
            {
                return Err(Diagnostic::new(lt.offset, "undeclared lifetime parameter"));
            }
            check_declared_lifetimes_in_type(inner, lifetimes)?;
        }
        TypeKind::Applied(items) | TypeKind::Tuple(items) => {
            for item in items {
                check_declared_lifetimes_in_type(item, lifetimes)?;
            }
        }
        TypeKind::Array(inner, _) => check_declared_lifetimes_in_type(inner, lifetimes)?,
        TypeKind::Resolved(_) => {}
    }
    Ok(())
}

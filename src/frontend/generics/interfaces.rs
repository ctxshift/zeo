use super::*;

impl Expansion {
    pub(super) fn qualified_method(
        &mut self,
        file: usize,
        target: &Token,
        arguments: &[A],
        env: &Environment,
    ) -> Result<Option<String>> {
        let Some((interface_name, method)) = target.text.rsplit_once('.') else {
            return Ok(None);
        };
        let Ok(interface) = self.interface(file, &renamed(target, interface_name.into())) else {
            return Ok(None);
        };
        let [A::Type(ty)] = arguments else {
            return Err(Diagnostic::new(
                target.offset,
                "qualified interface method expects one explicit type argument",
            ));
        };
        let mut ty = ty.clone();
        self.rewrite_ty(file, &mut ty, env)?;
        let ty_expr = ty;
        let ty = self.types.resolve(&self.project, file, &ty_expr)?;
        let selected = if self.abstract_mode && env.bounds.contains(&(ty, interface)) {
            env.candidates
                .iter()
                .find(|m| m.receiver == ty && m.interface == interface && m.name == method)
                .map(|m| m.target.clone())
        } else {
            self.ensure_implementation(ty, interface, target.offset, Some(env), Some(&ty_expr))?;
            self.implementations
                .iter()
                .find(|i| i.interface == interface && i.ty == ty)
                .and_then(|i| i.methods.get(method))
                .cloned()
        }
        .ok_or_else(|| {
            Diagnostic::new(
                target.offset,
                "type does not provide the qualified interface method",
            )
        })?;
        Ok(Some(self.qualify(file, selected.0, &selected.1, target)))
    }

    pub(super) fn implementation(
        &mut self,
        file: usize,
        declaration: &syntax::Implementation,
    ) -> Result<()> {
        self.implementation_with(file, declaration, None, None)
    }

    pub(super) fn implementation_with(
        &mut self,
        file: usize,
        declaration: &syntax::Implementation,
        target_ty: Option<Type>,
        impl_env: Option<&Environment>,
    ) -> Result<()> {
        let interface = self.interface(file, &declaration.interface)?;
        let ty = if let Some(ty) = target_ty {
            ty
        } else {
            self.types.resolve(&self.project, file, &declaration.ty)?
        };
        self.check_owner(file, interface, ty, &declaration.interface)?;
        if self
            .implementations
            .iter()
            .any(|i| i.interface == interface && i.ty == ty)
        {
            return Err(Diagnostic::new(
                declaration.interface.offset,
                "overlapping interface implementation",
            ));
        }
        if target_ty.is_none() {
            self.record_impl_pattern(interface, ty, file, declaration);
        }
        let contract = self.interfaces[interface].clone();
        let mut implementation = Implementation {
            interface,
            ty,
            methods: BTreeMap::new(),
            types: BTreeMap::new(),
            type_origins: BTreeMap::new(),
            constants: BTreeMap::new(),
            candidates: Vec::new(),
        };
        let mut env = Environment::default();
        env.types.insert(
            "Self".into(),
            TypeExpr {
                token: declaration.ty.token.clone(),
                kind: TypeKind::Resolved(ty),
            },
        );
        let mut supplied = HashSet::new();
        for name in declaration
            .types
            .iter()
            .map(|t| &t.name)
            .chain(declaration.constants.iter().map(|c| &c.name))
            .chain(declaration.methods.iter().map(|m| &m.name))
        {
            if !supplied.insert(&name.text) {
                return Err(Diagnostic::new(
                    name.offset,
                    "duplicate implementation item",
                ));
            }
        }
        for item in &declaration.types {
            if !contract
                .declaration
                .types
                .iter()
                .any(|t| t.name.text == item.name.text)
            {
                return Err(Diagnostic::new(item.name.offset, "unknown associated type"));
            }
        }
        for item in &contract.declaration.types {
            let actual = declaration
                .types
                .iter()
                .find(|t| t.name.text == item.name.text);
            let (owner, value, from_impl) = actual
                .and_then(|t| t.value.as_ref())
                .map(|t| (file, t, true))
                .or_else(|| item.value.as_ref().map(|t| (contract.file, t, false)))
                .ok_or_else(|| {
                    Diagnostic::new(
                        declaration.interface.offset,
                        format!("missing associated type '{}'", item.name.text),
                    )
                })?;
            let mut value = value.clone();
            if from_impl && let Some(impl_env) = impl_env {
                self.rewrite_ty(owner, &mut value, impl_env)?;
            } else {
                self.rewrite_ty(owner, &mut value, &env)?;
            }
            let resolved = self.types.resolve(&self.project, owner, &value)?;
            if resolved == Type::Void
                || self.types.carries_borrow(resolved)
                || self.types.contains_result(resolved)
            {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "associated types currently require values without embedded borrows or pending Results",
                ));
            }
            let value = TypeExpr {
                token: value.token.clone(),
                kind: TypeKind::Resolved(resolved),
            };
            env.types
                .insert(format!("Self.{}", item.name.text), value.clone());
            implementation.types.insert(item.name.text.clone(), value);
            if self.project.symbols.is_some() {
                let origin = (owner, actual.map_or(&item.name, |item| &item.name).clone());
                env.type_origins
                    .insert(format!("Self.{}", item.name.text), origin.clone());
                implementation
                    .type_origins
                    .insert(item.name.text.clone(), origin);
            }
        }
        for constant in &declaration.constants {
            if !contract
                .declaration
                .constants
                .iter()
                .any(|c| c.name.text == constant.name.text)
            {
                return Err(Diagnostic::new(
                    constant.name.offset,
                    "unknown associated constant",
                ));
            }
        }
        for constant in &contract.declaration.constants {
            let actual = declaration
                .constants
                .iter()
                .find(|c| c.name.text == constant.name.text);
            let (owner, value, from_impl) = actual
                .and_then(|c| c.value.as_ref())
                .map(|v| (file, v, true))
                .or_else(|| constant.value.as_ref().map(|v| (contract.file, v, false)))
                .ok_or_else(|| {
                    Diagnostic::new(declaration.interface.offset, "missing associated constant")
                })?;
            if let Some(actual) = actual
                && Type::parse(&actual.ty.token, self.project.settings.pointer_bits)?
                    != Type::parse(&constant.ty.token, self.project.settings.pointer_bits)?
            {
                return Err(Diagnostic::new(
                    actual.name.offset,
                    "associated constant type does not match interface",
                ));
            }
            let name = self.implementation_name(interface, ty, &constant.name.text);
            let substituted = if from_impl
                && let Some(impl_env) = impl_env
                && matches!(value.kind, E::Name)
            {
                if let Some(found) = impl_env.values.get(&value.token.text) {
                    Some(Some(found.clone()))
                } else if self.abstract_mode
                    && let Some(actual_ty) = impl_env.value_types.get(&value.token.text)
                {
                    if Type::parse(&actual_ty.token, self.project.settings.pointer_bits)?
                        != Type::parse(&constant.ty.token, self.project.settings.pointer_bits)?
                    {
                        return Err(Diagnostic::new(
                            value.token.offset,
                            "associated constant type does not match interface",
                        ));
                    }
                    Some(None)
                } else {
                    None
                }
            } else {
                None
            };
            let const_value = match substituted {
                Some(None) => None,
                Some(Some(expr)) => Some(literal(
                    &expr,
                    &constant.ty,
                    self.project.settings.pointer_bits,
                )?),
                None => Some(literal(
                    value,
                    &constant.ty,
                    self.project.settings.pointer_bits,
                )?),
            };
            self.project.sources[owner]
                .unit
                .functions
                .push(constant_function(
                    actual.map_or(&constant.name, |item| &item.name),
                    &name,
                    &constant.ty,
                    const_value,
                ));
            implementation
                .constants
                .insert(constant.name.text.clone(), (owner, name));
        }
        let mut sig_env = impl_env.cloned().unwrap_or_default();
        for (k, v) in &env.types {
            sig_env.types.insert(k.clone(), v.clone());
        }
        for (k, v) in &env.type_origins {
            sig_env.type_origins.insert(k.clone(), v.clone());
        }
        for method in &declaration.methods {
            if !contract
                .declaration
                .methods
                .iter()
                .any(|m| m.name.text == method.name.text)
            {
                return Err(Diagnostic::new(
                    method.name.offset,
                    "implementation method needs one matching interface requirement",
                ));
            }
        }
        let mut deferred_bodies: Vec<(usize, Function, bool)> = Vec::new();
        for method in &contract.declaration.methods {
            let actual = declaration
                .methods
                .iter()
                .find(|m| m.name.text == method.name.text);
            let (owner, mut actual, from_impl) = if let Some(actual) = actual {
                (file, actual.clone(), true)
            } else if !method.signature_only {
                (contract.file, method.clone(), false)
            } else {
                return Err(Diagnostic::new(
                    declaration.interface.offset,
                    "implementation is missing an interface method",
                ));
            };
            if !actual.generics.is_empty() {
                return Err(Diagnostic::new(
                    actual.name.offset,
                    "generic interface methods are not supported yet",
                ));
            }
            let mut required = method.clone();
            rewrite::signature(&mut required, &env, &self.project, contract.file);
            if from_impl {
                self.rewrite_signature(owner, &mut actual, &sig_env)?;
            } else {
                rewrite::signature(&mut actual, &env, &self.project, owner);
            }
            let signature = |types: &mut Types, owner, function: &Function| -> Result<Vec<Type>> {
                function
                    .parameters
                    .iter()
                    .map(|(_, t)| t)
                    .chain(std::iter::once(&function.result))
                    .map(|t| types.resolve(&self.project, owner, t))
                    .collect()
            };
            if signature(&mut self.types, contract.file, &required)?
                != signature(&mut self.types, owner, &actual)?
                || lifetime_contract(&required) != lifetime_contract(&actual)
            {
                return Err(Diagnostic::new(
                    actual.name.offset,
                    "implementation signature does not match its interface",
                ));
            }
            if from_impl {
                for lt in &declaration.lifetimes {
                    if !actual
                        .lifetimes
                        .iter()
                        .any(|existing| existing.text == lt.text)
                    {
                        actual.lifetimes.push(lt.clone());
                    }
                }
            }
            let name = self.implementation_name(interface, ty, &method.name.text);
            actual.name.text.clone_from(&name);
            actual.visibility = Visibility::Public;
            if let Some(candidate) = receiver_method(
                method,
                ty,
                owner,
                &name,
                &contract.declaration.name.text,
                interface,
            ) {
                implementation.candidates.push(candidate);
            }
            if impl_env.is_some() {
                deferred_bodies.push((owner, actual, from_impl));
            } else {
                self.project.sources[owner].unit.functions.push(actual);
            }
            implementation
                .methods
                .insert(method.name.text.clone(), (owner, name));
        }
        let body_env_base = if let Some(impl_env) = impl_env {
            let mut body_env = impl_env.clone();
            let self_env = implementation.environment("Self", &declaration.interface);
            for (k, v) in self_env.types {
                body_env.types.insert(k, v);
            }
            for (k, v) in self_env.type_origins {
                body_env.type_origins.insert(k, v);
            }
            for (k, v) in self_env.methods {
                body_env.methods.insert(k, v);
            }
            for (k, v) in self_env.constants {
                body_env.constants.insert(k, v);
            }
            for candidate in &self_env.candidates {
                body_env.methods.insert(
                    format!("Self.{}", candidate.qualification),
                    candidate.target.clone(),
                );
            }
            body_env.candidates.extend(self_env.candidates);
            Some(body_env)
        } else {
            None
        };
        self.implementations.push(implementation);
        if let Some(body_env) = body_env_base {
            for (owner, mut actual, from_impl) in deferred_bodies {
                if self.abstract_mode {
                    actual.signature_only = false;
                    if from_impl {
                        for parameter in &declaration.generics {
                            if let P::Value(name, param_ty) = parameter {
                                actual.parameters.push((name.clone(), param_ty.clone()));
                            }
                        }
                    }
                    self.rewrite_function(owner, &mut actual, &body_env)?;
                } else {
                    self.rewrite_function(owner, &mut actual, &body_env)?;
                    if from_impl && let Some(impl_env) = impl_env {
                        for (name, value) in &impl_env.values {
                            actual.body.insert(
                                0,
                                S::Local {
                                    name: renamed(&value.token, name.clone()),
                                    mutable: false,
                                    ty: Some(impl_env.value_types[name].clone()),
                                    value: Some(value.clone()),
                                },
                            );
                        }
                    }
                }
                self.project.sources[owner].unit.functions.push(actual);
            }
        }
        Ok(())
    }

    fn implementation_name(&self, interface: usize, ty: Type, name: &str) -> String {
        let contract = &self.interfaces[interface];
        let source = &self.project.sources[contract.file];
        let owner = if contract.declaration.visibility == Visibility::Private {
            &source.logical
        } else {
            &source.module
        };
        crate::identity::interface_implementation_symbol(
            owner,
            &contract.declaration.name.text,
            ty,
            name,
        )
    }

    fn check_owner(
        &mut self,
        file: usize,
        interface: usize,
        ty: Type,
        token: &Token,
    ) -> Result<()> {
        let package = |file: usize| {
            self.project.sources[file]
                .module
                .split_once(':')
                .map_or("", |(package, _)| package)
                .to_owned()
        };
        if package(file) == package(self.interfaces[interface].file) {
            return Ok(());
        }
        if let Type::Aggregate(key) = ty
            && let Some((owner, _, _, _)) = self.types.instantiated_from.get(&key.c_name())
            && package(*owner) == package(file)
        {
            return Ok(());
        }
        let declarations: Vec<_> = self
            .project
            .sources
            .iter()
            .enumerate()
            .flat_map(|(file, source)| {
                source
                    .unit
                    .records
                    .iter()
                    .filter(|r| r.generics.is_empty() && r.lifetimes.is_empty())
                    .map(move |r| (file, r.name.clone()))
                    .chain(
                        source
                            .unit
                            .enumerations
                            .iter()
                            .filter(|e| e.generics.is_empty() && e.lifetimes.is_empty())
                            .map(move |e| (file, e.name.clone())),
                    )
            })
            .collect();
        for (owner, name) in declarations {
            if package(owner) == package(file)
                && self.types.named(&self.project, owner, &name)? == ty
            {
                return Ok(());
            }
        }
        Err(Diagnostic::new(
            token.offset,
            "implementation package must own the interface or the type; use a local wrapper",
        ))
    }

    pub(super) fn method_environment(&self, file: usize, function: &Function) -> Environment {
        self.implementations
            .iter()
            .find(|i| {
                i.methods
                    .values()
                    .chain(i.constants.values())
                    .any(|(owner, name)| *owner == file && *name == function.name.text)
            })
            .map_or_else(Environment::default, |implementation| {
                let mut env = implementation.environment("Self", &function.name);
                for candidate in &env.candidates {
                    env.methods.insert(
                        format!("Self.{}", candidate.qualification),
                        candidate.target.clone(),
                    );
                }
                env
            })
    }

    pub(super) fn opaque(
        &mut self,
        file: usize,
        token: &Token,
        identity: &str,
    ) -> Result<TypeExpr> {
        let token = renamed(token, crate::identity::opaque_type_symbol(identity));
        self.project.sources[file]
            .unit
            .records
            .push(syntax::Record {
                local: false,
                representation: None,
                name: token.clone(),
                lifetimes: Vec::new(),
                generics: Vec::new(),
                visibility: Visibility::Private,
                fields: Vec::new(),
                resource: true,
            });
        let ty = self.types.named(&self.project, file, &token)?;
        Ok(TypeExpr {
            token,
            kind: TypeKind::Resolved(ty),
        })
    }

    pub(super) fn abstract_contract(
        &mut self,
        interface: usize,
        self_type: &TypeExpr,
        identity: &str,
        defaults: bool,
    ) -> Result<Environment> {
        let contract = self.interfaces[interface].clone();
        let file = contract.file;
        let mut env = Environment::default();
        env.types.insert("Self".into(), self_type.clone());
        if let TypeKind::Resolved(ty) = self_type.kind {
            env.bounds.push((ty, interface));
        }
        for item in &contract.declaration.types {
            let ty = self.opaque(file, &item.name, &format!("{identity}.{}", item.name.text))?;
            env.types.insert(format!("Self.{}", item.name.text), ty);
            if self.project.symbols.is_some() {
                env.type_origins.insert(
                    format!("Self.{}", item.name.text),
                    (file, item.name.clone()),
                );
            }
            if let Some(default) = &item.value {
                self.types.resolve(&self.project, file, default)?;
            }
        }
        for constant in &contract.declaration.constants {
            if !matches!(
                Type::parse(&constant.ty.token, self.project.settings.pointer_bits),
                Ok(Type::Bool | Type::Integer(_))
            ) {
                return Err(Diagnostic::new(
                    constant.ty.token.offset,
                    "associated constants currently require bool or integer types",
                ));
            }
            if let Some(value) = &constant.value {
                literal(value, &constant.ty, self.project.settings.pointer_bits)?;
            }
            let name = format!("$constant_{identity}_{}", constant.name.text);
            self.project.sources[file]
                .unit
                .functions
                .push(constant_function(&constant.name, &name, &constant.ty, None));
            env.constants
                .insert(format!("Self.{}", constant.name.text), (file, name));
        }
        for method in &contract.declaration.methods {
            let mut required = method.clone();
            rewrite::signature(&mut required, &env, &self.project, file);
            required.name.text = format!("$require_{identity}_{}", method.name.text);
            required.signature_only = true;
            required.visibility = Visibility::Public;
            env.methods.insert(
                format!("Self.{}", method.name.text),
                (file, required.name.text.clone()),
            );
            if let TypeKind::Resolved(ty) = self_type.kind
                && let Some(mut candidate) = receiver_method(
                    method,
                    ty,
                    file,
                    &required.name.text,
                    &contract.declaration.name.text,
                    interface,
                )
            {
                candidate.binding = Some(format!("Self.{}", candidate.qualification));
                env.methods.insert(
                    format!("Self.{}", candidate.qualification),
                    candidate.target.clone(),
                );
                env.candidates.push(candidate);
            }
            self.project.sources[file].unit.functions.push(required);
        }
        if defaults {
            for method in &contract.declaration.methods {
                if method.signature_only {
                    continue;
                }
                let mut body = method.clone();
                body.name.text = format!("$default_{identity}_{}", method.name.text);
                self.rewrite_function(file, &mut body, &env)?;
                self.project.sources[file].unit.functions.push(body);
            }
        }
        Ok(env)
    }
}

impl Implementation {
    pub(super) fn environment(&self, prefix: &str, token: &Token) -> Environment {
        let mut env = Environment {
            candidates: self.candidates.clone(),
            ..Environment::default()
        };
        env.types.insert(
            prefix.into(),
            TypeExpr {
                token: token.clone(),
                kind: TypeKind::Resolved(self.ty),
            },
        );
        for (name, ty) in &self.types {
            env.types.insert(format!("{prefix}.{name}"), ty.clone());
        }
        for (name, origin) in &self.type_origins {
            env.type_origins
                .insert(format!("{prefix}.{name}"), origin.clone());
        }
        for (name, method) in &self.methods {
            env.methods
                .insert(format!("{prefix}.{name}"), method.clone());
        }
        for (name, constant) in &self.constants {
            env.constants
                .insert(format!("{prefix}.{name}"), constant.clone());
        }
        env
    }
}

pub(super) fn merge_contract(
    env: &mut Environment,
    contract: Environment,
    prefix: &str,
    token: &Token,
) -> Result<()> {
    for (name, origin) in contract.type_origins {
        if let Some(suffix) = name.strip_prefix("Self.") {
            env.type_origins
                .insert(format!("{prefix}.{suffix}"), origin);
        }
    }
    for (name, ty) in contract.types {
        if let Some(suffix) = name.strip_prefix("Self.")
            && env.types.insert(format!("{prefix}.{suffix}"), ty).is_some()
        {
            return Err(Diagnostic::new(
                token.offset,
                "ambiguous associated type requires qualification",
            ));
        }
    }
    for (name, method) in contract.methods {
        let suffix = name.strip_prefix("Self.").unwrap_or(&name);
        if suffix.contains('.') {
            continue;
        }
        let plain = format!("{prefix}.{suffix}");
        env.methods
            .insert(format!("{prefix}.{}.{suffix}", token.text), method.clone());
        if env.methods.insert(plain.clone(), method).is_some() {
            env.ambiguous.insert(plain);
        }
    }
    for (name, constant) in contract.constants {
        if env
            .constants
            .insert(name.replacen("Self.", &format!("{prefix}."), 1), constant)
            .is_some()
        {
            return Err(Diagnostic::new(
                token.offset,
                "ambiguous associated constant requires qualification",
            ));
        }
    }
    for mut candidate in contract.candidates {
        candidate.binding = Some(format!("{prefix}.{}.{}", token.text, candidate.name));
        env.candidates.push(candidate);
    }
    Ok(())
}

impl Expansion {
    pub(super) fn install_methods(&mut self) -> std::result::Result<(), Failure> {
        for file in 0..self.project.sources.len() {
            let source = &self.project.sources[file];
            let mut methods = Vec::new();
            let mut runtime = Vec::new();
            for implementation in &self.implementations {
                let interface = &self.interfaces[implementation.interface];
                let owner = &self.project.sources[interface.file];
                let visible = if source.module == owner.module {
                    interface.declaration.visibility != Visibility::Private
                        || interface.file == file
                } else {
                    interface.declaration.visibility == Visibility::Public
                        && source.imports.values().any(|m| *m == owner.module)
                };
                if visible {
                    methods.extend(implementation.candidates.clone());
                    runtime.push(syntax::RuntimeImplementation {
                        interface_file: interface.file,
                        interface_name: interface.declaration.name.text.clone(),
                        concrete: implementation.ty,
                        associated: interface
                            .declaration
                            .types
                            .iter()
                            .map(|ty| {
                                let TypeKind::Resolved(ty) =
                                    implementation.types[&ty.name.text].kind
                                else {
                                    unreachable!()
                                };
                                ty
                            })
                            .collect(),
                        methods: implementation.methods.clone(),
                    });
                }
            }
            self.project.sources[file].unit.methods = methods;
            self.project.sources[file].unit.runtime_implementations = runtime;
        }
        Ok(())
    }
}

fn receiver_method(
    method: &Function,
    receiver: Type,
    file: usize,
    target: &str,
    interface: &str,
    interface_id: usize,
) -> Option<syntax::Method> {
    let mut first = &method.parameters.first()?.1;
    if let TypeKind::Reference { inner, .. } = &first.kind {
        first = inner;
    }
    if !matches!(first.kind, TypeKind::Name) || first.token.text != "Self" {
        return None;
    }
    Some(syntax::Method {
        interface: interface_id,
        receiver,
        name: method.name.text.clone(),
        target: (file, target.into()),
        qualification: format!("{interface}.{}", method.name.text),
        binding: None,
        operator: (interface == "Add" && method.name.text == "add").then(|| "+".into()),
    })
}

#[derive(Default)]
struct ImplBindings {
    declared_type_names: HashSet<String>,
    declared_value_names: BTreeMap<String, TypeExpr>,
    type_params: BTreeMap<String, Type>,
    type_exprs: BTreeMap<String, TypeExpr>,
    value_params: BTreeMap<String, (TypeExpr, String)>,
}

impl Expansion {
    fn impl_pattern(
        &self,
        interface: usize,
        target_ty: Type,
    ) -> Option<(usize, syntax::Implementation)> {
        self.impl_patterns
            .iter()
            .find(|((id, ty), _)| *id == interface && *ty == target_ty)
            .map(|(_, entry)| entry.clone())
    }

    fn record_impl_pattern(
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

    pub(super) fn ensure_all_matching_implementations(
        &mut self,
        target_ty: Type,
        parent_env: &Environment,
        target_expr: Option<&TypeExpr>,
    ) -> Result<()> {
        let interfaces: Vec<usize> = self
            .generic_implementations
            .iter()
            .filter_map(|(file, decl)| self.interface(*file, &decl.interface).ok())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for interface in interfaces {
            self.ensure_implementation(target_ty, interface, 0, Some(parent_env), target_expr)?;
        }
        Ok(())
    }

    pub(super) fn ensure_implementation(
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
            .any(|i| i.interface == interface && i.ty == target_ty);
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
                let Ok(decl_interface) = self.interface(impl_file, &decl.interface) else {
                    continue;
                };
                if decl_interface != interface {
                    continue;
                }
                let Some(bindings) =
                    self.impl_pattern_matches(impl_file, &decl, target_ty, target_expr)?
                else {
                    continue;
                };
                if bindings.type_params.len() != bindings.declared_type_names.len()
                    || bindings.value_params.len() != bindings.declared_value_names.len()
                {
                    return Err(Diagnostic::new(
                        decl.interface.offset,
                        "generic implementation parameters must all be constrained by the target type",
                    ));
                }
                let mut impl_env = Environment::default();
                let fallback_parent = Environment::default();
                let parent = parent_env.unwrap_or(&fallback_parent);
                let mut bounds_ok = true;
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
                                impl_env.type_origins.insert(
                                    param_name.text.clone(),
                                    (impl_file, param_name.clone()),
                                );
                            }
                            for bound in bounds {
                                if self
                                    .check_bound_requirement(
                                        BoundRequirement {
                                            owner: impl_file,
                                            ty: concrete_ty,
                                            target_expr: bindings.type_exprs.get(&param_name.text),
                                            param_name,
                                            bound,
                                            offset: if offset != 0 {
                                                offset
                                            } else {
                                                decl.interface.offset
                                            },
                                        },
                                        parent,
                                        &mut impl_env,
                                    )
                                    .is_err()
                                {
                                    bounds_ok = false;
                                    break;
                                }
                            }
                            if !bounds_ok {
                                break;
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
                if !bounds_ok {
                    continue;
                }
                if matched.is_some() {
                    return Err(Diagnostic::new(
                        decl.interface.offset,
                        "overlapping interface implementation",
                    ));
                }
                matched = Some((impl_file, decl, impl_env));
            }
            if let Some((impl_file, decl, impl_env)) = matched {
                if concrete_exists {
                    return Err(Diagnostic::new(
                        decl.interface.offset,
                        "overlapping interface implementation",
                    ));
                }
                if !self.instantiated_impls.contains(&(interface, target_ty)) {
                    self.instantiated_impls.push((interface, target_ty));
                }
                self.record_impl_pattern(interface, target_ty, impl_file, &decl);
                self.implementation_with(impl_file, &decl, Some(target_ty), Some(&impl_env))?;
            } else if concrete_exists && !self.instantiated_impls.contains(&(interface, target_ty))
            {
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

fn constant_function(
    token: &Token,
    name: &str,
    ty: &TypeExpr,
    value: Option<Expression>,
) -> Function {
    Function {
        asynchronous: false,
        portable: false,
        boundary: None,
        link_name: None,
        unsafe_call: false,
        name: renamed(token, name.into()),
        visibility: Visibility::Public,
        parameters: Vec::new(),
        result: ty.clone(),
        signature_only: value.is_none(),
        body: value.map_or_else(Vec::new, |value| {
            vec![S::Return(token.clone(), Some(value))]
        }),
        lifetimes: Vec::new(),
        outlives: Vec::new(),
        generics: Vec::new(),
        methods: Vec::new(),
        generator: None,
    }
}

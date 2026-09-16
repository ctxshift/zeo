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
        rewrite::ty(&mut ty, env, &self.project, file);
        let ty = self.types.resolve(&self.project, file, &ty)?;
        let selected = if self.abstract_mode && env.bounds.contains(&(ty, interface)) {
            env.candidates
                .iter()
                .find(|m| m.receiver == ty && m.interface == interface && m.name == method)
                .map(|m| m.target.clone())
        } else {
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
        let interface = self.interface(file, &declaration.interface)?;
        let ty = self.types.resolve(&self.project, file, &declaration.ty)?;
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
            let (owner, value) = actual
                .and_then(|t| t.value.as_ref())
                .map(|t| (file, t))
                .or_else(|| item.value.as_ref().map(|t| (contract.file, t)))
                .ok_or_else(|| {
                    Diagnostic::new(
                        declaration.interface.offset,
                        format!("missing associated type '{}'", item.name.text),
                    )
                })?;
            let resolved = self.types.resolve(&self.project, owner, value)?;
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
            let (owner, value) = actual
                .and_then(|c| c.value.as_ref())
                .map(|v| (file, v))
                .or_else(|| constant.value.as_ref().map(|v| (contract.file, v)))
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
            let value = literal(value, &constant.ty, self.project.settings.pointer_bits)?;
            let name = self.implementation_name(interface, ty, &constant.name.text);
            self.project.sources[owner]
                .unit
                .functions
                .push(constant_function(
                    actual.map_or(&constant.name, |item| &item.name),
                    &name,
                    &constant.ty,
                    Some(value),
                ));
            implementation
                .constants
                .insert(constant.name.text.clone(), (owner, name));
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
        for method in &contract.declaration.methods {
            let actual = declaration
                .methods
                .iter()
                .find(|m| m.name.text == method.name.text);
            let (owner, mut actual) = if let Some(actual) = actual {
                (file, actual.clone())
            } else if !method.signature_only {
                (contract.file, method.clone())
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
            rewrite::signature(&mut actual, &env, &self.project, owner);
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
            self.project.sources[owner].unit.functions.push(actual);
            implementation
                .methods
                .insert(method.name.text.clone(), (owner, name));
        }
        self.implementations.push(implementation);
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
        format!(
            "$impl_{}",
            crate::fingerprint::bytes(
                format!(
                    "{owner}\0{}\0{ty:?}\0{name}",
                    contract.declaration.name.text
                )
                .as_bytes()
            )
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
                    .map(move |r| (file, r.name.clone()))
                    .chain(
                        source
                            .unit
                            .enumerations
                            .iter()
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
        let token = renamed(
            token,
            format!("$opaque_{}", crate::fingerprint::bytes(identity.as_bytes())),
        );
        self.project.sources[file]
            .unit
            .records
            .push(syntax::Record {
                local: false,
                representation: None,
                name: token.clone(),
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

mod contracts;
mod generic_impls;

use super::*;
pub(super) use contracts::merge_contract;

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
}

pub(super) fn receiver_method(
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

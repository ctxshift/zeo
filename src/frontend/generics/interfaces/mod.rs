mod contracts;
mod generic_impls;

use super::{
    A, AssociatedConstant, BTreeMap, Diagnostic, E, Environment, Expansion, Expression, Function,
    HashSet, Implementation, P, Result, S, Token, Type, TypeExpr, TypeKind, Types, Visibility,
    lifetime_contract, literal, renamed, rewrite, syntax,
};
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
                .find(|m| m.receiver == ty && m.interface == Some(interface) && m.name == method)
                .map(|m| m.target.clone())
        } else {
            self.ensure_implementation(ty, interface, target.offset, Some(env), Some(&ty_expr))?;
            self.implementations
                .iter()
                .find(|i| i.interface == Some(interface) && i.ty == ty)
                .and_then(|i| i.methods.get(method))
                .cloned()
        }
        .ok_or_else(|| {
            Diagnostic::new(
                target.offset,
                if interface == self.builtin_eq {
                    "type does not implement Eq; add derive(Eq) or impl Eq"
                } else if interface == self.builtin_ord {
                    "type does not implement Ord; add derive(Ord) or impl Ord"
                } else {
                    "type does not provide the qualified interface method"
                },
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
        let Some(interface_token) = &declaration.interface else {
            return self.inherent_implementation_with(file, declaration, target_ty, impl_env);
        };
        let interface = self.interface(file, interface_token)?;
        let ty = if let Some(ty) = target_ty {
            ty
        } else {
            self.types.resolve(&self.project, file, &declaration.ty)?
        };
        self.check_owner(file, interface, ty, interface_token)?;
        if self
            .implementations
            .iter()
            .any(|i| i.interface == Some(interface) && i.ty == ty)
        {
            return Err(Diagnostic::new(
                interface_token.offset,
                "overlapping interface implementation",
            ));
        }
        if target_ty.is_none() {
            self.record_impl_pattern(interface, ty, file, declaration);
        }
        let contract = self.interfaces[interface].clone();
        let mut implementation = Implementation {
            file,
            interface: Some(interface),
            ty,
            methods: BTreeMap::new(),
            types: BTreeMap::new(),
            type_origins: BTreeMap::new(),
            constants: BTreeMap::new(),
            method_visibilities: BTreeMap::new(),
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
                        interface_token.offset,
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
                    Diagnostic::new(interface_token.offset, "missing associated constant")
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
                    const_value.clone(),
                ));
            let associated = AssociatedConstant {
                target: (owner, name),
                ty: constant.ty.clone(),
                value: const_value,
            };
            env.constants
                .insert(format!("Self.{}", constant.name.text), associated.clone());
            implementation
                .constants
                .insert(constant.name.text.clone(), associated);
        }
        let mut sig_env = impl_env.cloned().unwrap_or_default();
        for (k, v) in &env.types {
            sig_env.types.insert(k.clone(), v.clone());
        }
        for (k, v) in &env.type_origins {
            sig_env.type_origins.insert(k.clone(), v.clone());
        }
        sig_env.constants.extend(env.constants.clone());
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
                    interface_token.offset,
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
            rewrite::signature(&mut required, &env, &self.project, contract.file)?;
            if from_impl {
                self.rewrite_signature(owner, &mut actual, &sig_env)?;
            } else {
                rewrite::signature(&mut actual, &env, &self.project, owner)?;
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
                contract.builtin,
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
            let self_env = implementation.environment("Self", interface_token);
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
        if let (Some(impl_env), Some(body_env)) = (impl_env, body_env_base) {
            self.push_deferred_impl_bodies(declaration, impl_env, &body_env, deferred_bodies)?;
        }
        Ok(())
    }

    fn inherent_implementation_with(
        &mut self,
        file: usize,
        declaration: &syntax::Implementation,
        target_ty: Option<Type>,
        impl_env: Option<&Environment>,
    ) -> Result<()> {
        let ty = if let Some(ty) = target_ty {
            ty
        } else {
            self.types.resolve(&self.project, file, &declaration.ty)?
        };
        self.check_inherent_owner(file, ty, &declaration.ty.token)?;
        let mut supplied = HashSet::new();
        for method in &declaration.methods {
            if !supplied.insert(&method.name.text) {
                return Err(Diagnostic::new(
                    method.name.offset,
                    "duplicate implementation item",
                ));
            }
            if !method.generics.is_empty() {
                return Err(Diagnostic::new(
                    method.name.offset,
                    "generic methods inside impl blocks are not supported yet",
                ));
            }
            if self.implementations.iter().any(|existing| {
                existing.interface.is_none()
                    && existing.ty == ty
                    && existing.methods.contains_key(&method.name.text)
            }) {
                return Err(Diagnostic::new(
                    method.name.offset,
                    format!("duplicate inherent method '{}' for type", method.name.text),
                ));
            }
        }
        let mut sig_env = impl_env.cloned().unwrap_or_default();
        sig_env.types.insert(
            "Self".into(),
            TypeExpr {
                token: declaration.ty.token.clone(),
                kind: TypeKind::Resolved(ty),
            },
        );
        let mut implementation = Implementation {
            file,
            interface: None,
            ty,
            methods: BTreeMap::new(),
            types: BTreeMap::new(),
            type_origins: BTreeMap::new(),
            constants: BTreeMap::new(),
            method_visibilities: BTreeMap::new(),
            candidates: Vec::new(),
        };
        let mut deferred_bodies = Vec::new();
        for method in &declaration.methods {
            let method_visibility = method.visibility;
            let mut actual = method.clone();
            self.rewrite_signature(file, &mut actual, &sig_env)?;
            for lt in &declaration.lifetimes {
                if !actual
                    .lifetimes
                    .iter()
                    .any(|existing| existing.text == lt.text)
                {
                    actual.lifetimes.push(lt.clone());
                }
            }
            let name =
                self.inherent_implementation_name(file, method_visibility, ty, &method.name.text);
            actual.name.text.clone_from(&name);
            actual.visibility = Visibility::Public;
            implementation.candidates.push(syntax::Method {
                interface: None,
                receiver: ty,
                name: method.name.text.clone(),
                target: (file, name.clone()),
                qualification: method.name.text.clone(),
                binding: None,
                operator: None,
                has_receiver: is_self_receiver(method),
            });
            implementation
                .methods
                .insert(method.name.text.clone(), (file, name));
            implementation
                .method_visibilities
                .insert(method.name.text.clone(), method_visibility);
            if impl_env.is_some() {
                deferred_bodies.push((file, actual, true));
            } else {
                self.project.sources[file].unit.functions.push(actual);
            }
        }
        self.implementations.push(implementation);
        if let Some(impl_env) = impl_env {
            let mut body_env = self.inherent_environment(file, ty, &declaration.ty.token);
            for (k, v) in &impl_env.types {
                body_env.types.insert(k.clone(), v.clone());
            }
            for (k, v) in &impl_env.type_origins {
                body_env.type_origins.insert(k.clone(), v.clone());
            }
            for (k, v) in &impl_env.values {
                body_env.values.insert(k.clone(), v.clone());
            }
            for (k, v) in &impl_env.value_types {
                body_env.value_types.insert(k.clone(), v.clone());
            }
            for (k, v) in &impl_env.methods {
                body_env.methods.insert(k.clone(), v.clone());
            }
            for (k, v) in &impl_env.constants {
                body_env.constants.insert(k.clone(), v.clone());
            }
            body_env.bounds.extend(impl_env.bounds.clone());
            body_env.candidates.extend(impl_env.candidates.clone());
            self.push_deferred_impl_bodies(declaration, impl_env, &body_env, deferred_bodies)?;
        }
        Ok(())
    }

    fn push_deferred_impl_bodies(
        &mut self,
        declaration: &syntax::Implementation,
        impl_env: &Environment,
        body_env: &Environment,
        deferred_bodies: Vec<(usize, Function, bool)>,
    ) -> Result<()> {
        for (owner, mut actual, from_impl) in deferred_bodies {
            if self.abstract_mode {
                actual.signature_only = false;
                if from_impl {
                    let mut names = HashSet::new();
                    for parameter in &declaration.generics {
                        if let P::Value(name, param_ty) = parameter {
                            actual.parameters.push((name.clone(), param_ty.clone()));
                            names.insert(name.text.clone());
                        }
                    }
                    self.abstract_comptime_params
                        .insert((owner, actual.name.text.clone()), names);
                }
                self.rewrite_function(owner, &mut actual, body_env)?;
            } else {
                self.rewrite_function(owner, &mut actual, body_env)?;
                if from_impl {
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
        Ok(())
    }

    pub(in crate::frontend::generics) fn implementation_name(
        &self,
        interface: usize,
        ty: Type,
        name: &str,
    ) -> String {
        let contract = &self.interfaces[interface];
        let source = &self.project.sources[contract.file];
        let owner = if contract.builtin {
            "builtin"
        } else if contract.declaration.visibility == Visibility::Private {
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

    fn inherent_implementation_name(
        &self,
        file: usize,
        visibility: Visibility,
        ty: Type,
        name: &str,
    ) -> String {
        let source = &self.project.sources[file];
        let owner = if visibility == Visibility::Private {
            &source.logical
        } else {
            &source.module
        };
        crate::identity::inherent_implementation_symbol(owner, ty, name)
    }

    fn package_of(&self, file: usize) -> &str {
        self.project.sources[file]
            .module
            .split_once(':')
            .map_or("", |(package, _)| package)
    }

    fn package_owns_type(&mut self, file: usize, ty: Type) -> Result<bool> {
        let caller_package = self.package_of(file).to_owned();
        if let Type::Aggregate(key) = ty
            && let Some((owner, _, _, _)) = self.types.instantiated_from.get(&key.c_name())
            && self.package_of(*owner) == caller_package
        {
            return Ok(true);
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
            if self.package_of(owner) == caller_package
                && self.types.named(&self.project, owner, &name)? == ty
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn check_owner(
        &mut self,
        file: usize,
        interface: usize,
        ty: Type,
        token: &Token,
    ) -> Result<()> {
        if (!self.interfaces[interface].builtin
            && self.package_of(file) == self.package_of(self.interfaces[interface].file))
            || self.package_owns_type(file, ty)?
        {
            return Ok(());
        }
        Err(Diagnostic::new(
            token.offset,
            "implementation package must own the interface or the type; use a local wrapper",
        ))
    }

    fn check_inherent_owner(&mut self, file: usize, ty: Type, token: &Token) -> Result<()> {
        if self.package_owns_type(file, ty)? {
            return Ok(());
        }
        Err(Diagnostic::new(
            token.offset,
            "inherent implementation requires a type owned by this package",
        ))
    }

    pub(in crate::frontend::generics) fn is_inherent_method_visible(
        &self,
        caller_file: usize,
        impl_file: usize,
        visibility: Visibility,
    ) -> bool {
        match visibility {
            Visibility::Public => true,
            Visibility::Module => {
                self.project.sources[caller_file].module == self.project.sources[impl_file].module
            }
            Visibility::Private => {
                caller_file == impl_file
                    || crate::project::paired_private_access(&self.project, caller_file, impl_file)
            }
        }
    }

    pub(in crate::frontend::generics) fn find_inherent_method(
        &self,
        caller_file: usize,
        ty: Type,
        name: &str,
    ) -> Option<(usize, String)> {
        self.implementations.iter().find_map(|implementation| {
            if implementation.interface.is_some() || implementation.ty != ty {
                return None;
            }
            let target = implementation.methods.get(name)?;
            let visibility = implementation.method_visibilities.get(name).copied()?;
            self.is_inherent_method_visible(caller_file, implementation.file, visibility)
                .then(|| target.clone())
        })
    }

    fn inherent_environment(&self, file: usize, ty: Type, token: &Token) -> Environment {
        let mut env = Environment::default();
        env.types.insert(
            "Self".into(),
            TypeExpr {
                token: token.clone(),
                kind: TypeKind::Resolved(ty),
            },
        );
        for implementation in &self.implementations {
            if implementation.interface.is_some() || implementation.ty != ty {
                continue;
            }
            for (name, target) in &implementation.methods {
                if self.is_inherent_method_visible(
                    file,
                    implementation.file,
                    implementation.method_visibilities[name],
                ) {
                    env.methods.insert(format!("Self.{name}"), target.clone());
                }
            }
        }
        env
    }

    pub(super) fn method_environment(&self, file: usize, function: &Function) -> Environment {
        let Some(implementation) = self.implementations.iter().find(|i| {
            i.methods
                .values()
                .chain(i.constants.values().map(|constant| &constant.target))
                .any(|(owner, name)| *owner == file && *name == function.name.text)
        }) else {
            return Environment::default();
        };
        if implementation.interface.is_none() {
            return self.inherent_environment(file, implementation.ty, &function.name);
        }
        let mut env = implementation.environment("Self", &function.name);
        for candidate in &env.candidates {
            env.methods.insert(
                format!("Self.{}", candidate.qualification),
                candidate.target.clone(),
            );
        }
        env
    }
}

fn is_self_receiver(method: &Function) -> bool {
    let Some((_, mut first)) = method.parameters.first().map(|(n, ty)| (n, ty)) else {
        return false;
    };
    while let TypeKind::Reference { inner, .. } = &first.kind {
        first = inner;
    }
    matches!(first.kind, TypeKind::Name) && first.token.text == "Self"
}

pub(in crate::frontend::generics) fn receiver_method(
    method: &Function,
    receiver: Type,
    file: usize,
    target: &str,
    interface: &str,
    interface_id: usize,
    builtin: bool,
) -> Option<syntax::Method> {
    if !is_self_receiver(method) {
        return None;
    }
    let operator = if interface == "Add" && method.name.text == "add" {
        Some("+".into())
    } else if builtin && interface == "Eq" && method.name.text == "eq" {
        Some("==".into())
    } else if builtin && interface == "Ord" && method.name.text == "cmp" {
        Some("<=>".into())
    } else {
        None
    };
    Some(syntax::Method {
        interface: Some(interface_id),
        receiver,
        name: method.name.text.clone(),
        target: (file, target.into()),
        qualification: format!("{interface}.{}", method.name.text),
        binding: None,
        operator,
        has_receiver: true,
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
        inline: false,
        boundary: None,
        link_name: None,
        unsafe_call: false,
        name: renamed(token, name.into()),
        visibility: Visibility::Public,
        parameters: Vec::new(),
        result: ty.clone(),
        signature_only: value.is_none(),
        contracts: Vec::new(),
        associated_constant: true,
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

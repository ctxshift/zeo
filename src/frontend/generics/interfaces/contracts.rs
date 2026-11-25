use super::super::{
    AssociatedConstant, Diagnostic, Environment, Expansion, Implementation, Result, Token, Type,
    TypeExpr, TypeKind, Visibility, literal, renamed, rewrite, syntax,
};
use super::{constant_function, receiver_method};

impl Expansion {
    pub(in crate::frontend::generics) fn opaque(
        &mut self,
        file: usize,
        token: &Token,
        identity: &str,
        resource: bool,
    ) -> Result<TypeExpr> {
        let token = renamed(token, crate::identity::opaque_type_symbol(identity));
        self.project.sources[file]
            .unit
            .records
            .push(syntax::Record {
                local: false,
                representation: None,
                derives: Vec::new(),
                name: token.clone(),
                lifetimes: Vec::new(),
                generics: Vec::new(),
                visibility: Visibility::Private,
                fields: Vec::new(),
                tuple: false,
                resource,
            });
        let ty = self.types.named(&self.project, file, &token)?;
        Ok(TypeExpr {
            token,
            kind: TypeKind::Resolved(ty),
        })
    }

    pub(in crate::frontend::generics) fn abstract_contract(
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
            let ty = self.opaque(
                file,
                &item.name,
                &format!("{identity}.{}", item.name.text),
                true,
            )?;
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
            env.constants.insert(
                format!("Self.{}", constant.name.text),
                AssociatedConstant {
                    target: (file, name),
                    ty: constant.ty.clone(),
                    value: None,
                },
            );
        }
        for method in &contract.declaration.methods {
            let mut required = method.clone();
            rewrite::signature(&mut required, &env, &self.project, file)?;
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
                    contract.builtin,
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
    pub(in crate::frontend::generics) fn environment(
        &self,
        prefix: &str,
        token: &Token,
    ) -> Environment {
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

pub(in crate::frontend::generics) fn merge_contract(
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
    pub(in crate::frontend::generics) fn install_methods(&mut self) {
        for file in 0..self.project.sources.len() {
            let source = &self.project.sources[file];
            let mut methods = Vec::new();
            let mut runtime = Vec::new();
            for implementation in &self.implementations {
                match implementation.interface {
                    Some(interface_id) => {
                        let interface = &self.interfaces[interface_id];
                        let owner = &self.project.sources[interface.file];
                        let visible = if interface.builtin {
                            true
                        } else if source.module == owner.module {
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
                    None => {
                        for candidate in &implementation.candidates {
                            if self.is_inherent_method_visible(
                                file,
                                implementation.file,
                                implementation.method_visibilities[&candidate.name],
                            ) {
                                methods.push(candidate.clone());
                            }
                        }
                    }
                }
            }
            self.project.sources[file].unit.methods = methods;
            self.project.sources[file].unit.runtime_implementations = runtime;
        }
    }
}

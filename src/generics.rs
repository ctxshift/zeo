//! Check templates with opaque resource types, then elaborate static specializations.
use crate::aggregate::Types;
use crate::check::Type;
use crate::diagnostics::Failure;
use crate::project::Project;
use crate::syntax::{
    self, Diagnostic, Expression, ExpressionKind as E, Function, GenericArgument as A,
    GenericParameter as P, Result, Statement as S, Token, TypeExpr, TypeKind, Visibility,
};
use std::collections::{BTreeMap, HashMap, HashSet};

mod rewrite;

#[derive(Clone)]
struct Interface {
    file: usize,
    declaration: syntax::Interface,
}

#[derive(Clone)]
struct Implementation {
    interface: usize,
    ty: Type,
    file: usize,
    methods: BTreeMap<String, String>,
}

#[derive(Clone, Default)]
struct Environment {
    types: BTreeMap<String, TypeExpr>,
    values: BTreeMap<String, Expression>,
    value_types: BTreeMap<String, TypeExpr>,
    methods: BTreeMap<String, (usize, String)>,
    bounds: Vec<(Type, usize)>,
}

struct Expansion {
    project: Project,
    types: Types,
    templates: Vec<(usize, Function)>,
    interfaces: Vec<Interface>,
    implementations: Vec<Implementation>,
    specializations: HashMap<String, (usize, String)>,
    abstract_mode: bool,
}

pub struct Expanded {
    pub project: Project,
    pub types: Types,
}

pub fn expand(project: &Project) -> std::result::Result<Option<Expanded>, Failure> {
    if project.sources.iter().all(|source| {
        source.unit.interfaces.is_empty()
            && source.unit.implementations.is_empty()
            && source.unit.functions.iter().all(|f| f.generics.is_empty())
    }) {
        return Ok(None);
    }
    let mut expansion = Expansion::new(project)?;
    expansion.validate_templates()?;
    let functions: Vec<_> = expansion
        .project
        .sources
        .iter_mut()
        .enumerate()
        .flat_map(|(file, source)| {
            std::mem::take(&mut source.unit.functions)
                .into_iter()
                .map(move |f| (file, f))
        })
        .collect();
    for (file, mut function) in functions {
        let env = expansion.method_environment(file, &function);
        expansion
            .rewrite_function(file, &mut function, &env)
            .map_err(|e| expansion.project.sources[file].diagnostic(e))?;
        expansion.project.sources[file]
            .unit
            .functions
            .push(function);
    }
    Ok(Some(Expanded {
        project: expansion.project,
        types: expansion.types,
    }))
}

fn visible(
    project: &Project,
    caller: usize,
    owner: usize,
    name: &Token,
    visibility: Visibility,
    requested: &str,
) -> bool {
    let source = &project.sources[caller];
    let target = &project.sources[owner];
    if let Some((alias, item)) = requested.split_once('.') {
        visibility == Visibility::Public
            && item == name.text
            && source.imports.get(alias) == Some(&target.module)
    } else {
        requested == name.text
            && source.module == target.module
            && (visibility != Visibility::Private || caller == owner)
    }
}

fn renamed(token: &Token, text: String) -> Token {
    Token {
        text,
        ..token.clone()
    }
}

impl Expansion {
    fn new(project: &Project) -> std::result::Result<Self, Failure> {
        let mut expansion = Self {
            project: project.clone(),
            types: Types::default(),
            templates: Vec::new(),
            interfaces: Vec::new(),
            implementations: Vec::new(),
            specializations: HashMap::new(),
            abstract_mode: false,
        };
        let mut local = HashSet::new();
        let mut shared = HashSet::new();
        for (file, source) in project.sources.iter().enumerate() {
            for (kind, name, visibility) in source
                .unit
                .functions
                .iter()
                .map(|f| ("function", &f.name, f.visibility))
                .chain(
                    source
                        .unit
                        .interfaces
                        .iter()
                        .map(|i| ("interface", &i.name, i.visibility)),
                )
            {
                if !local.insert((file, kind, name.text.clone()))
                    || (visibility != Visibility::Private
                        && !shared.insert((source.module.clone(), kind, name.text.clone())))
                {
                    return Err(source.diagnostic(Diagnostic::new(
                        name.offset,
                        format!("duplicate {kind} '{}'", name.text),
                    )));
                }
            }
            for interface in &source.unit.interfaces {
                let mut names = HashSet::new();
                for method in &interface.methods {
                    if !names.insert(&method.name.text)
                        || !method.generics.is_empty()
                        || !method.signature_only
                    {
                        return Err(source.diagnostic(Diagnostic::new(
                            method.name.offset,
                            "interface requires unique non-generic method signatures in this slice",
                        )));
                    }
                }
                expansion.interfaces.push(Interface {
                    file,
                    declaration: interface.clone(),
                });
            }
            expansion.project.sources[file]
                .unit
                .functions
                .retain(|f| f.generics.is_empty());
            for function in &source.unit.functions {
                if !function.generics.is_empty() {
                    expansion.templates.push((file, function.clone()));
                }
            }
        }
        for (file, source) in project.sources.iter().enumerate() {
            for implementation in &source.unit.implementations {
                expansion
                    .implementation(file, implementation)
                    .map_err(|e| source.diagnostic(e))?;
            }
        }
        Ok(expansion)
    }

    fn interface(&self, file: usize, name: &Token) -> Result<usize> {
        let candidates: Vec<_> = self
            .interfaces
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                visible(
                    &self.project,
                    file,
                    i.file,
                    &i.declaration.name,
                    i.declaration.visibility,
                    &name.text,
                )
            })
            .collect();
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                name.offset,
                format!(
                    "interface '{}' must have one visible declaration",
                    name.text
                ),
            ));
        }
        Ok(candidates[0].0)
    }

    fn implementation(&mut self, file: usize, declaration: &syntax::Implementation) -> Result<()> {
        let interface = self.interface(file, &declaration.interface)?;
        let ty = self.types.resolve(&self.project, file, &declaration.ty)?;
        let package = |file: usize| {
            self.project.sources[file]
                .module
                .split_once(':')
                .map_or("", |(package, _)| package)
                .to_owned()
        };
        if package(file) != package(self.interfaces[interface].file) {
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
            let mut owns_type = false;
            for (owner, name) in declarations {
                if package(owner) == package(file)
                    && self.types.named(&self.project, owner, &name)? == ty
                {
                    owns_type = true;
                    break;
                }
            }
            if !owns_type {
                return Err(Diagnostic::new(
                    declaration.interface.offset,
                    "implementation package must own the interface or the type; use a local wrapper",
                ));
            }
        }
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
        let mut methods = BTreeMap::new();
        let mut env = Environment::default();
        env.types.insert(
            "Self".into(),
            TypeExpr {
                token: declaration.ty.token.clone(),
                kind: TypeKind::Resolved(ty),
            },
        );
        for method in &declaration.methods {
            if !method.generics.is_empty() {
                return Err(Diagnostic::new(
                    method.name.offset,
                    "generic interface methods are not supported yet",
                ));
            }
            let requirements: Vec<_> = contract
                .declaration
                .methods
                .iter()
                .filter(|f| f.name.text == method.name.text)
                .collect();
            if requirements.len() != 1 || methods.contains_key(&method.name.text) {
                return Err(Diagnostic::new(
                    method.name.offset,
                    "implementation method needs one matching interface requirement",
                ));
            }
            let mut required = requirements[0].clone();
            let mut actual = method.clone();
            rewrite::signature(&mut required, &env);
            rewrite::signature(&mut actual, &env);
            let signature = |types: &mut Types, owner, function: &Function| -> Result<Vec<Type>> {
                function
                    .parameters
                    .iter()
                    .map(|(_, t)| t)
                    .chain(std::iter::once(&function.result))
                    .map(|t| types.resolve(&self.project, owner, t))
                    .collect()
            };
            let expected = signature(&mut self.types, contract.file, &required)?;
            let found = signature(&mut self.types, file, &actual)?;
            if expected != found || lifetime_contract(&required) != lifetime_contract(&actual) {
                return Err(Diagnostic::new(
                    method.name.offset,
                    "implementation signature does not match its interface",
                ));
            }
            let identity = format!(
                "{}\0{}\0{ty:?}\0{}",
                if contract.declaration.visibility == Visibility::Private {
                    &self.project.sources[contract.file].logical
                } else {
                    &self.project.sources[contract.file].module
                },
                contract.declaration.name.text,
                method.name.text
            );
            let name = format!("$impl_{}", crate::fingerprint::bytes(identity.as_bytes()));
            actual.name.text.clone_from(&name);
            actual.visibility = Visibility::Public;
            self.project.sources[file].unit.functions.push(actual);
            methods.insert(method.name.text.clone(), name);
        }
        if methods.len() != contract.declaration.methods.len() {
            return Err(Diagnostic::new(
                declaration.interface.offset,
                "implementation is missing an interface method",
            ));
        }
        self.implementations.push(Implementation {
            interface,
            ty,
            file,
            methods,
        });
        Ok(())
    }

    fn method_environment(&self, file: usize, function: &Function) -> Environment {
        let mut env = Environment::default();
        if let Some(implementation) = self
            .implementations
            .iter()
            .find(|i| i.file == file && i.methods.values().any(|name| *name == function.name.text))
        {
            env.types.insert(
                "Self".into(),
                TypeExpr {
                    token: function.name.clone(),
                    kind: TypeKind::Resolved(implementation.ty),
                },
            );
            for (name, symbol) in &implementation.methods {
                env.methods
                    .insert(format!("Self.{name}"), (file, symbol.clone()));
            }
        }
        env
    }

    fn validate_templates(&mut self) -> std::result::Result<(), Failure> {
        let mut abstracted = Self {
            project: self.project.clone(),
            types: self.types.clone(),
            templates: self.templates.clone(),
            interfaces: self.interfaces.clone(),
            implementations: self.implementations.clone(),
            specializations: HashMap::new(),
            abstract_mode: true,
        };
        for source in &mut abstracted.project.sources {
            for function in &mut source.unit.functions {
                function.signature_only = true;
            }
        }
        for (id, interface) in self.interfaces.iter().enumerate() {
            let file = interface.file;
            let token = renamed(&interface.declaration.name, format!("$interface_self_{id}"));
            abstracted.project.sources[file]
                .unit
                .records
                .push(syntax::Record {
                    name: token.clone(),
                    visibility: Visibility::Private,
                    fields: Vec::new(),
                    resource: true,
                });
            let ty = abstracted
                .types
                .named(&abstracted.project, file, &token)
                .map_err(|e| self.project.sources[file].diagnostic(e))?;
            let mut env = Environment::default();
            env.types.insert(
                "Self".into(),
                TypeExpr {
                    token,
                    kind: TypeKind::Resolved(ty),
                },
            );
            for method in &interface.declaration.methods {
                let mut required = method.clone();
                rewrite::signature(&mut required, &env);
                required.name.text = format!("$interface_{id}_{}", method.name.text);
                abstracted.project.sources[file]
                    .unit
                    .functions
                    .push(required);
            }
        }
        for (id, (file, template)) in self.templates.iter().enumerate() {
            let result = (|| -> Result<()> {
                let mut env = Environment::default();
                let mut function = template.clone();
                let mut names = HashSet::new();
                for parameter in &template.generics {
                    let name = match parameter {
                        P::Type(name, _) | P::Value(name, _) => name,
                    };
                    if !names.insert(&name.text)
                        || template.parameters.iter().any(|(n, _)| n.text == name.text)
                    {
                        return Err(Diagnostic::new(name.offset, "duplicate generic parameter"));
                    }
                    match parameter {
                        P::Type(name, bounds) => {
                            let token = renamed(name, format!("$opaque_{id}_{}", name.text));
                            abstracted.project.sources[*file]
                                .unit
                                .records
                                .push(syntax::Record {
                                    name: token.clone(),
                                    visibility: Visibility::Private,
                                    fields: Vec::new(),
                                    resource: true,
                                });
                            let ty = abstracted.types.named(&abstracted.project, *file, &token)?;
                            let expression = TypeExpr {
                                token,
                                kind: TypeKind::Resolved(ty),
                            };
                            env.types.insert(name.text.clone(), expression.clone());
                            for bound in bounds {
                                let interface = abstracted.interface(*file, bound)?;
                                env.bounds.push((ty, interface));
                                let contract = abstracted.interfaces[interface].clone();
                                for method in &contract.declaration.methods {
                                    let mut required = method.clone();
                                    let mut method_env = Environment::default();
                                    method_env.types.insert("Self".into(), expression.clone());
                                    rewrite::signature(&mut required, &method_env);
                                    required.name.text = format!(
                                        "$require_{id}_{}_{}_{}",
                                        name.text, interface, method.name.text
                                    );
                                    required.signature_only = true;
                                    required.visibility = Visibility::Public;
                                    let key = format!("{}.{}", name.text, method.name.text);
                                    if env
                                        .methods
                                        .insert(key, (contract.file, required.name.text.clone()))
                                        .is_some()
                                    {
                                        return Err(Diagnostic::new(
                                            bound.offset,
                                            "ambiguous interface method requires qualification",
                                        ));
                                    }
                                    abstracted.project.sources[contract.file]
                                        .unit
                                        .functions
                                        .push(required);
                                }
                            }
                        }
                        P::Value(name, ty) => {
                            if !matches!(Type::parse(&ty.token), Ok(Type::Bool | Type::Integer(_)))
                            {
                                return Err(Diagnostic::new(
                                    ty.token.offset,
                                    "comptime value parameters currently require bool or integer types",
                                ));
                            }
                            function.parameters.push((name.clone(), ty.clone()));
                            env.value_types.insert(name.text.clone(), ty.clone());
                        }
                    }
                }
                function.generics.clear();
                function.name.text = format!("$abstract_{id}");
                abstracted.rewrite_function(*file, &mut function, &env)?;
                abstracted.project.sources[*file]
                    .unit
                    .functions
                    .push(function);
                Ok(())
            })();
            result.map_err(|e| self.project.sources[*file].diagnostic(e))?;
        }
        crate::check::check_expanded(&abstracted.project, abstracted.types)?;
        Ok(())
    }

    fn qualify(&mut self, caller: usize, owner: usize, name: &str, token: &Token) -> String {
        let module = self.project.sources[owner].module.clone();
        if self.project.sources[caller].module == module {
            return name.into();
        }
        let alias = format!("$module_{}", crate::fingerprint::bytes(module.as_bytes()));
        let source = &mut self.project.sources[caller];
        if !source.imports.contains_key(&alias) {
            source.imports.insert(alias.clone(), module.clone());
            source.unit.imports.push(syntax::Import {
                path: renamed(token, module),
                alias: renamed(token, alias.clone()),
            });
        }
        format!("{alias}.{name}")
    }

    fn specialize(
        &mut self,
        file: usize,
        callee: &Token,
        arguments: &[A],
        parent: &Environment,
    ) -> Result<String> {
        let candidates: Vec<_> = self
            .templates
            .iter()
            .enumerate()
            .filter(|(_, (owner, f))| {
                visible(
                    &self.project,
                    file,
                    *owner,
                    &f.name,
                    f.visibility,
                    &callee.text,
                )
            })
            .map(|(id, _)| id)
            .collect();
        if candidates.len() != 1 {
            return Err(Diagnostic::new(
                callee.offset,
                "generic call requires one visible generic function",
            ));
        }
        let id = candidates[0];
        let (owner, mut function) = self.templates[id].clone();
        if arguments.len() != function.generics.len() {
            return Err(Diagnostic::new(
                callee.offset,
                "generic argument count does not match parameters",
            ));
        }
        let mut env = Environment::default();
        let mut identity = format!(
            "{}\0{}",
            self.project.sources[owner].logical, function.name.text
        );
        for (parameter, argument) in function.generics.iter().zip(arguments) {
            match (parameter, argument) {
                (P::Type(name, bounds), A::Type(expression)) => {
                    let mut expression = expression.clone();
                    rewrite::ty(&mut expression, parent);
                    let ty = self.types.resolve(&self.project, file, &expression)?;
                    if ty == Type::Void
                        || self.types.carries_borrow(ty)
                        || self.types.contains_result(ty)
                    {
                        return Err(Diagnostic::new(
                            expression.token.offset,
                            "generic type arguments currently require values without embedded borrows or pending Results",
                        ));
                    }
                    identity.push_str(&format!("\0{ty:?}"));
                    expression.kind = TypeKind::Resolved(ty);
                    env.types.insert(name.text.clone(), expression);
                    for bound in bounds {
                        let interface = self.interface(owner, bound)?;
                        if self.abstract_mode && parent.bounds.contains(&(ty, interface)) {
                            env.bounds.push((ty, interface));
                            continue;
                        }
                        let implementation = self
                            .implementations
                            .iter()
                            .find(|i| i.interface == interface && i.ty == ty)
                            .ok_or_else(|| {
                                Diagnostic::new(
                                    callee.offset,
                                    format!(
                                        "type does not implement required interface '{}'",
                                        bound.text
                                    ),
                                )
                            })?;
                        for (method, symbol) in &implementation.methods {
                            if env
                                .methods
                                .insert(
                                    format!("{}.{}", name.text, method),
                                    (implementation.file, symbol.clone()),
                                )
                                .is_some()
                            {
                                return Err(Diagnostic::new(
                                    callee.offset,
                                    "ambiguous interface method requires qualification",
                                ));
                            }
                        }
                    }
                }
                (P::Value(name, ty), A::Value(value)) => {
                    let value = if matches!(value.kind, E::Name) {
                        parent.values.get(&value.token.text).unwrap_or(value)
                    } else {
                        value
                    };
                    if self.abstract_mode && matches!(value.kind, E::Name) {
                        let actual = parent.value_types.get(&value.token.text)
                            .ok_or_else(|| Diagnostic::new(value.token.offset, "comptime argument must be a declared comptime parameter or literal"))?;
                        if Type::parse(&actual.token)? != Type::parse(&ty.token)? {
                            return Err(Diagnostic::new(
                                value.token.offset,
                                "comptime argument type does not match parameter",
                            ));
                        }
                        continue;
                    }
                    let value = literal(value, ty)?;
                    identity.push_str(&format!("\0{}:{}", ty.token.text, value.token.text));
                    env.values.insert(name.text.clone(), value);
                    env.value_types.insert(name.text.clone(), ty.clone());
                }
                _ => {
                    return Err(Diagnostic::new(
                        callee.offset,
                        "generic argument kind does not match type/comptime parameter",
                    ));
                }
            }
        }
        if let Some((owner, name)) = self.specializations.get(&identity).cloned() {
            return Ok(self.qualify(file, owner, &name, callee));
        }
        if self.specializations.len() >= 256 {
            return Err(Diagnostic::new(
                callee.offset,
                "generic specialization limit exceeded (256)",
            ));
        }
        let name = format!(
            "$specialize_{}",
            crate::fingerprint::bytes(identity.as_bytes())
        );
        self.specializations.insert(identity, (owner, name.clone()));
        function.name.text.clone_from(&name);
        function.visibility = Visibility::Public;
        function.generics.clear();
        function.signature_only = self.abstract_mode;
        if self.abstract_mode {
            function.body.clear();
        }
        self.rewrite_function(owner, &mut function, &env)?;
        if !self.abstract_mode {
            for (name, value) in &env.values {
                function.body.insert(
                    0,
                    S::Local {
                        name: renamed(&value.token, name.clone()),
                        mutable: false,
                        ty: Some(env.value_types[name].clone()),
                        value: Some(value.clone()),
                    },
                );
            }
        }
        self.project.sources[owner].unit.functions.push(function);
        Ok(self.qualify(file, owner, &name, callee))
    }
}

fn literal(value: &Expression, ty: &TypeExpr) -> Result<Expression> {
    let invalid = || {
        Diagnostic::new(
            value.token.offset,
            "comptime argument must be a literal matching its parameter type",
        )
    };
    if !matches!(value.kind, E::Literal) {
        return Err(invalid());
    }
    let mut value = value.clone();
    match Type::parse(&ty.token)? {
        Type::Bool if matches!(value.token.text.as_str(), "true" | "false") => {}
        Type::Integer(integer) => {
            use crate::arithmetic::{
                convert::{Mode, Number},
                number_literal,
            };
            let (checked, error) =
                number_literal::convert(&value.token.text, Number::Integer(integer), Mode::Exact)
                    .map_err(|_| invalid())?;
            if error {
                return Err(invalid());
            }
            if let crate::check::ExpressionKind::Integer(text) = checked.kind {
                value.token.text = text;
            }
        }
        _ => return Err(invalid()),
    }
    Ok(value)
}

fn lifetime_contract(function: &Function) -> String {
    fn name(token: &Token, function: &Function) -> String {
        function
            .lifetimes
            .iter()
            .position(|n| n.text == token.text)
            .map_or_else(|| token.text.clone(), |index| index.to_string())
    }
    fn visit(ty: &TypeExpr, function: &Function, output: &mut String) {
        match &ty.kind {
            TypeKind::Name if ty.token.text.starts_with('\'') => {
                output.push_str(&format!("lifetime:{}", name(&ty.token, function)))
            }
            TypeKind::Reference {
                inner, lifetime, ..
            } => {
                output.push_str(&format!(
                    "&{:?}",
                    lifetime.as_ref().map(|n| name(n, function))
                ));
                visit(inner, function, output);
            }
            TypeKind::Applied(types) | TypeKind::Tuple(types) => {
                for ty in types {
                    visit(ty, function, output);
                }
            }
            TypeKind::Array(inner, _) => visit(inner, function, output),
            _ => {}
        }
    }
    let mut result = format!("{}", function.lifetimes.len());
    for ty in function
        .parameters
        .iter()
        .map(|(_, t)| t)
        .chain(std::iter::once(&function.result))
    {
        result.push('|');
        visit(ty, function, &mut result);
    }
    let mut relations: Vec<_> = function
        .outlives
        .iter()
        .map(|(a, b)| (name(a, function), name(b, function)))
        .collect();
    relations.sort();
    result.push_str(&format!("{relations:?}"));
    result
}

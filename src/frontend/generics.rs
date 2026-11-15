//! Check templates with opaque resource types, then elaborate static specializations.
use crate::aggregate::Types;
use crate::check::Type;
use crate::diagnostics::Failure;
use crate::project::{Project, visible};
use crate::syntax::{
    self, Diagnostic, Expression, ExpressionKind as E, Function, GenericArgument as A,
    GenericParameter as P, Result, Statement as S, Token, TypeExpr, TypeKind, Visibility,
};
use std::collections::{BTreeMap, HashMap, HashSet};

mod interfaces;
mod rewrite;
mod validation;

#[derive(Clone)]
struct Interface {
    file: usize,
    declaration: syntax::Interface,
}

#[derive(Clone)]
struct Implementation {
    interface: usize,
    ty: Type,
    methods: BTreeMap<String, (usize, String)>,
    types: BTreeMap<String, TypeExpr>,
    type_origins: BTreeMap<String, (usize, Token)>,
    constants: BTreeMap<String, (usize, String)>,
    candidates: Vec<syntax::Method>,
}

#[derive(Clone, Default)]
struct Environment {
    types: BTreeMap<String, TypeExpr>,
    type_origins: BTreeMap<String, (usize, Token)>,
    values: BTreeMap<String, Expression>,
    value_types: BTreeMap<String, TypeExpr>,
    methods: BTreeMap<String, (usize, String)>,
    bounds: Vec<(Type, usize)>,
    constants: BTreeMap<String, (usize, String)>,
    ambiguous: HashSet<String>,
    candidates: Vec<syntax::Method>,
}

pub(super) struct BoundRequirement<'a> {
    pub(super) owner: usize,
    pub(super) ty: Type,
    pub(super) target_expr: Option<&'a TypeExpr>,
    pub(super) param_name: &'a Token,
    pub(super) bound: &'a Token,
    pub(super) offset: usize,
}

struct Expansion {
    project: Project,
    types: Types,
    templates: Vec<(usize, Function)>,
    interfaces: Vec<Interface>,
    implementations: Vec<Implementation>,
    generic_implementations: Vec<(usize, syntax::Implementation)>,
    instantiated_impls: Vec<(usize, Type)>,
    impl_patterns: Vec<((usize, Type), (usize, syntax::Implementation))>,
    checking_impls: Vec<(usize, Type)>,
    checking_types: HashSet<String>,
    specializations: HashMap<String, (usize, String)>,
    abstract_mode: bool,
    bindings: HashMap<(usize, usize), crate::check::DispatchBinding>,
}

pub struct Expanded {
    pub project: Project,
    pub types: Types,
    pub validation_bindings: HashMap<(usize, usize), crate::check::DispatchBinding>,
}

pub fn expand(
    project: &Project,
    types: Types,
    validated_bindings: Option<HashMap<(usize, usize), crate::check::DispatchBinding>>,
) -> std::result::Result<Expanded, Failure> {
    let _phase = crate::metrics::phase("generics");
    if !requires_expansion(project) {
        return Ok(Expanded {
            project: project.clone(),
            types,
            validation_bindings: HashMap::new(),
        });
    }
    let mut expansion = Expansion::new(project, types)?;
    if let Some(bindings) = validated_bindings {
        expansion.bindings = bindings;
        crate::metrics::count("generic_validations_reused", 1);
    } else {
        expansion.validate_templates()?;
    }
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
    expansion.check_non_generic_type_uses()?;
    expansion.install_methods()?;
    crate::metrics::count(
        "specializations_created",
        expansion.specializations.len() as u64,
    );
    Ok(Expanded {
        project: expansion.project,
        types: expansion.types,
        validation_bindings: expansion.bindings,
    })
}

pub(crate) fn validation_fingerprint(project: &Project) -> String {
    if !requires_expansion(project) {
        return "no-generic-validation".into();
    }
    #[derive(serde::Serialize)]
    struct Source<'a> {
        logical: &'a str,
        module: &'a str,
        imports: &'a BTreeMap<String, String>,
        unit: syntax::Unit,
    }
    let sources = project
        .sources
        .iter()
        .map(|source| {
            let mut unit = source.unit.clone();
            for function in &mut unit.functions {
                // Abstract validation observes every ordinary declaration for
                // lookup and signature checking, but only checks template
                // bodies. Excluding ordinary bodies keeps private edits from
                // invalidating an otherwise identical validation result.
                if function.generics.is_empty() {
                    function.body.clear();
                    function.generator = None;
                }
            }
            for implementation in &mut unit.implementations {
                if implementation.generics.is_empty() && implementation.lifetimes.is_empty() {
                    for method in &mut implementation.methods {
                        method.body.clear();
                    }
                }
            }
            Source {
                logical: &source.logical,
                module: &source.module,
                imports: &source.imports,
                unit,
            }
        })
        .collect::<Vec<_>>();
    let binding_inputs = project
        .sources
        .iter()
        .enumerate()
        .flat_map(|(file, source)| {
            source
                .unit
                .functions
                .iter()
                .filter(|function| !function.generics.is_empty())
                .chain(
                    source
                        .unit
                        .interfaces
                        .iter()
                        .flat_map(|interface| interface.methods.iter())
                        .filter(|method| !method.signature_only),
                )
                .map(move |function| (file, function))
        })
        .collect::<Vec<_>>();
    // Validation bindings are keyed by (file, byte offset). Keep the complete
    // position-bearing template/default inputs alongside the normalized
    // semantic contract so shifted syntax can never replay stale keys.
    let binding_input_fingerprint = crate::fingerprint::bytes(
        &serde_json::to_vec(&binding_inputs)
            .expect("generic binding inputs have infallible encodings"),
    );
    let mut value = serde_json::to_value((
        "zeo-generic-validation-v2",
        project.kind,
        &project.settings,
        sources,
    ))
    .expect("generic validation inputs have infallible encodings");
    strip_locations(&mut value);
    crate::fingerprint::bytes(
        &serde_json::to_vec(&(value, binding_input_fingerprint))
            .expect("generic validation inputs have infallible encodings"),
    )
}

fn requires_expansion(project: &Project) -> bool {
    project.sources.iter().any(|source| {
        !source.unit.interfaces.is_empty()
            || !source.unit.implementations.is_empty()
            || source.unit.functions.iter().any(|f| !f.generics.is_empty())
            || source
                .unit
                .records
                .iter()
                .any(|r| !r.generics.is_empty() || !r.lifetimes.is_empty())
            || source
                .unit
                .enumerations
                .iter()
                .any(|e| !e.generics.is_empty() || !e.lifetimes.is_empty())
    })
}

fn strip_locations(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(values) => {
            for value in values {
                strip_locations(value);
            }
        }
        serde_json::Value::Object(fields) => {
            fields.remove("offset");
            fields.remove("end");
            for value in fields.values_mut() {
                strip_locations(value);
            }
        }
        _ => {}
    }
}

fn renamed(token: &Token, text: String) -> Token {
    Token {
        text,
        ..token.clone()
    }
}

impl Expansion {
    fn new(project: &Project, types: Types) -> std::result::Result<Self, Failure> {
        let mut expansion = Self {
            project: project.clone(),
            types,
            templates: Vec::new(),
            interfaces: Vec::new(),
            implementations: Vec::new(),
            generic_implementations: Vec::new(),
            instantiated_impls: Vec::new(),
            impl_patterns: Vec::new(),
            checking_impls: Vec::new(),
            checking_types: HashSet::new(),
            specializations: HashMap::new(),
            abstract_mode: false,
            bindings: HashMap::new(),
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
                        if kind == "function" {
                            format!("duplicate function '{}'; one signature per name is allowed in each scope; use distinct names or interface methods", name.text)
                        } else {
                            format!("duplicate {kind} '{}'", name.text)
                        },
                    )));
                }
            }
            for interface in &source.unit.interfaces {
                let mut names = HashSet::new();
                for method in &interface.methods {
                    if interface.name.text == "Add" && method.name.text == "add" {
                        let is_self = |ty: &TypeExpr| {
                            matches!(ty.kind, TypeKind::Name) && ty.token.text == "Self"
                        };
                        if method.parameters.len() != 2
                            || !method.parameters.iter().all(|(_, ty)| is_self(ty))
                            || !is_self(&method.result)
                        {
                            return Err(source.diagnostic(Diagnostic::new(method.name.offset, "Add requires add(left: Self, right: Self) -> Self without conversions")));
                        }
                    }
                    if !names.insert(&method.name.text) || !method.generics.is_empty() {
                        return Err(source.diagnostic(Diagnostic::new(
                            method.name.offset,
                            "interface requires unique non-generic method signatures in this slice",
                        )));
                    }
                }
                for name in interface
                    .types
                    .iter()
                    .map(|t| &t.name)
                    .chain(interface.constants.iter().map(|c| &c.name))
                {
                    if !names.insert(&name.text) {
                        return Err(source
                            .diagnostic(Diagnostic::new(name.offset, "duplicate interface item")));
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
                if !implementation.generics.is_empty() || !implementation.lifetimes.is_empty() {
                    expansion
                        .generic_implementations
                        .push((file, implementation.clone()));
                } else {
                    expansion
                        .implementation(file, implementation)
                        .map_err(|e| source.diagnostic(e))?;
                }
            }
        }
        expansion.install_methods()?;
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

    fn qualify(&mut self, caller: usize, owner: usize, name: &str, token: &Token) -> String {
        let module = self.project.sources[owner].module.clone();
        if self.project.sources[caller].module == module {
            return name.into();
        }
        let alias = crate::identity::generic_module_alias(&module);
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
        let mut identity = crate::identity::GenericSpecializationIdentity::new(
            &self.project.sources[owner].logical,
            &function.name.text,
        );
        for (parameter, argument) in function.generics.iter().zip(arguments) {
            match (parameter, argument) {
                (P::Type(name, bounds), A::Type(expression)) => {
                    let mut expression = expression.clone();
                    self.rewrite_ty(file, &mut expression, parent)?;
                    let ty = self.types.resolve(&self.project, file, &expression)?;
                    if ty == Type::Void || self.types.contains_result(ty) {
                        return Err(Diagnostic::new(
                            expression.token.offset,
                            "generic type arguments currently require values without pending Results",
                        ));
                    }
                    let target_expr = expression.clone();
                    identity.push_type(&format!("{ty:?}"));
                    expression.kind = TypeKind::Resolved(ty);
                    env.types.insert(name.text.clone(), expression);
                    if self.project.symbols.is_some() {
                        env.type_origins
                            .insert(name.text.clone(), (owner, name.clone()));
                    }
                    for bound in bounds {
                        self.check_bound_requirement(
                            BoundRequirement {
                                owner,
                                ty,
                                target_expr: Some(&target_expr),
                                param_name: name,
                                bound,
                                offset: callee.offset,
                            },
                            parent,
                            &mut env,
                        )?;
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
                        if Type::parse(&actual.token, self.project.settings.pointer_bits)?
                            != Type::parse(&ty.token, self.project.settings.pointer_bits)?
                        {
                            return Err(Diagnostic::new(
                                value.token.offset,
                                "comptime argument type does not match parameter",
                            ));
                        }
                        env.value_types.insert(name.text.clone(), ty.clone());
                        continue;
                    }
                    let value = literal(value, ty, self.project.settings.pointer_bits)?;
                    identity.push_value(&ty.token.text, &value.token.text);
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
        let identity_key = identity.key();
        if let Some((owner, name)) = self.specializations.get(&identity_key).cloned() {
            return Ok(self.qualify(file, owner, &name, callee));
        }
        if self.specializations.len() >= 256 {
            return Err(Diagnostic::new(
                callee.offset,
                "generic specialization limit exceeded (256)",
            ));
        }
        let name = identity.symbol();
        self.specializations
            .insert(identity_key, (owner, name.clone()));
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

    pub(super) fn check_bound_requirement(
        &mut self,
        requirement: BoundRequirement<'_>,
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
        } = requirement;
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
                if candidate.receiver == ty && candidate.interface == interface {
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
            .find(|i| i.interface == interface && i.ty == ty)
            .ok_or_else(|| {
                Diagnostic::new(
                    offset,
                    format!(
                        "type does not implement required interface '{}'",
                        bound.text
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
                                rewrite::substitute_abstract_values_in(&mut arg_copy, env);
                            }
                            let arg_ty = self.types.resolve(&self.project, file, &arg_copy)?;
                            if arg_ty == Type::Void || self.types.contains_result(arg_ty) {
                                return Err(Diagnostic::new(
                                    argument.token.offset,
                                    "generic type arguments currently require values without pending Results",
                                ));
                            }
                            check_key.push_str(&format!("|{arg_ty:?}"));
                            for bound in bounds {
                                self.check_bound_requirement(
                                    BoundRequirement {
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
                            rewrite::ty(&mut param_ty, &child_env, &self.project, decl_file);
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
                                check_key.push_str(&format!("|abs:{actual_resolved:?}"));
                                continue;
                            }
                            let value = Types::resolve_comptime_type_arg(
                                &self.project,
                                file,
                                argument,
                                expected_ty,
                            )?;
                            check_key.push_str(&format!("|val:{expected_ty:?}={value}"));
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
                        );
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
                rewrite::substitute_abstract_values_in(&mut expr_copy, env);
            }
            if let Ok(resolved) = self.types.resolve(&self.project, file, &expr_copy) {
                self.ensure_all_matching_implementations(resolved, env, Some(&expr_copy))?;
            }
        }
        Ok(())
    }

    fn check_non_generic_type_uses(&mut self) -> std::result::Result<(), Failure> {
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

fn literal(value: &Expression, ty: &TypeExpr, pointer_bits: u8) -> Result<Expression> {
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
    match Type::parse(&ty.token, pointer_bits)? {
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

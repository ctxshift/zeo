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
use std::fmt::Write as _;

mod bounds;
mod derive;
mod interfaces;
mod rewrite;
mod specialize;
mod validation;

use specialize::literal;

#[derive(Clone)]
struct Interface {
    file: usize,
    builtin: bool,
    declaration: syntax::Interface,
}

#[derive(Clone)]
struct AssociatedConstant {
    target: (usize, String),
    ty: TypeExpr,
    value: Option<Expression>,
}

#[derive(Clone)]
struct Implementation {
    file: usize,
    interface: Option<usize>,
    ty: Type,
    methods: BTreeMap<String, (usize, String)>,
    types: BTreeMap<String, TypeExpr>,
    type_origins: BTreeMap<String, (usize, Token)>,
    constants: BTreeMap<String, AssociatedConstant>,
    method_visibilities: BTreeMap<String, Visibility>,
    candidates: Vec<syntax::Method>,
}

#[derive(Clone, Default)]
struct Environment {
    specialization_depth: usize,
    types: BTreeMap<String, TypeExpr>,
    type_origins: BTreeMap<String, (usize, Token)>,
    values: BTreeMap<String, Expression>,
    value_types: BTreeMap<String, TypeExpr>,
    methods: BTreeMap<String, (usize, String)>,
    bounds: Vec<(Type, usize)>,
    constants: BTreeMap<String, AssociatedConstant>,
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
    builtin_eq: usize,
    builtin_ord: usize,
    implementations: Vec<Implementation>,
    generic_implementations: Vec<(usize, syntax::Implementation)>,
    instantiated_impls: Vec<(usize, Type)>,
    instantiated_inherent_impls: Vec<(usize, Type)>,
    impl_patterns: Vec<((usize, Type), (usize, syntax::Implementation))>,
    checking_impls: Vec<(usize, Type)>,
    checking_inherent_impls: Vec<(usize, Type)>,
    checking_types: HashSet<String>,
    specializations: HashMap<String, (usize, String)>,
    abstract_mode: bool,
    abstract_comptime_params: crate::check::AbstractComptimeParams,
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
    expansion.install_methods();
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
    #[derive(serde::Serialize)]
    struct Source<'a> {
        logical: &'a str,
        module: &'a str,
        imports: &'a BTreeMap<String, String>,
        unit: syntax::Unit,
    }
    if !requires_expansion(project) {
        return "no-generic-validation".into();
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
        "zeo-generic-validation-v4",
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
                .any(|r| !r.generics.is_empty() || !r.lifetimes.is_empty() || !r.derives.is_empty())
            || source
                .unit
                .enumerations
                .iter()
                .any(|e| !e.generics.is_empty() || !e.lifetimes.is_empty() || !e.derives.is_empty())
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
            builtin_eq: 0,
            builtin_ord: 0,
            implementations: Vec::new(),
            generic_implementations: Vec::new(),
            instantiated_impls: Vec::new(),
            instantiated_inherent_impls: Vec::new(),
            impl_patterns: Vec::new(),
            checking_impls: Vec::new(),
            checking_inherent_impls: Vec::new(),
            checking_types: HashSet::new(),
            specializations: HashMap::new(),
            abstract_mode: false,
            abstract_comptime_params: HashMap::new(),
            bindings: HashMap::new(),
        };
        let builtin_token = |text: &str| Token {
            text: text.into(),
            offset: 0,
            end: 0,
        };
        let ref_self = TypeExpr {
            token: builtin_token("&"),
            kind: TypeKind::Reference {
                inner: Box::new(TypeExpr {
                    token: builtin_token("Self"),
                    kind: TypeKind::Name,
                }),
                mutable: false,
                lifetime: None,
            },
        };
        let eq_decl = syntax::Interface {
            name: builtin_token("Eq"),
            visibility: Visibility::Public,
            methods: vec![Function {
                asynchronous: false,
                portable: false,
                inline: false,
                boundary: None,
                link_name: None,
                unsafe_call: false,
                name: builtin_token("eq"),
                visibility: Visibility::Public,
                parameters: vec![
                    (builtin_token("left"), ref_self.clone()),
                    (builtin_token("right"), ref_self.clone()),
                ],
                result: TypeExpr {
                    token: builtin_token("bool"),
                    kind: TypeKind::Name,
                },
                body: Vec::new(),
                lifetimes: Vec::new(),
                outlives: Vec::new(),
                generics: Vec::new(),
                signature_only: true,
                contracts: Vec::new(),
                associated_constant: false,
                methods: Vec::new(),
                generator: None,
            }],
            types: Vec::new(),
            constants: Vec::new(),
        };
        let ord_decl = syntax::Interface {
            name: builtin_token("Ord"),
            visibility: Visibility::Public,
            methods: vec![Function {
                asynchronous: false,
                portable: false,
                inline: false,
                boundary: None,
                link_name: None,
                unsafe_call: false,
                name: builtin_token("cmp"),
                visibility: Visibility::Public,
                parameters: vec![
                    (builtin_token("left"), ref_self.clone()),
                    (builtin_token("right"), ref_self),
                ],
                result: TypeExpr {
                    token: builtin_token("Order"),
                    kind: TypeKind::Name,
                },
                body: Vec::new(),
                lifetimes: Vec::new(),
                outlives: Vec::new(),
                generics: Vec::new(),
                signature_only: true,
                contracts: Vec::new(),
                associated_constant: false,
                methods: Vec::new(),
                generator: None,
            }],
            types: Vec::new(),
            constants: Vec::new(),
        };
        expansion.builtin_eq = expansion.interfaces.len();
        expansion.interfaces.push(Interface {
            file: 0,
            builtin: true,
            declaration: eq_decl,
        });
        expansion.builtin_ord = expansion.interfaces.len();
        expansion.interfaces.push(Interface {
            file: 0,
            builtin: true,
            declaration: ord_decl,
        });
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
                    builtin: false,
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
        expansion.register_derived_implementations()?;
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
        expansion.install_methods();
        Ok(expansion)
    }

    fn interface(&self, file: usize, name: &Token) -> Result<usize> {
        if name.text == "$builtin_Eq" {
            return Ok(self.builtin_eq);
        }
        if name.text == "$builtin_Ord" {
            return Ok(self.builtin_ord);
        }
        let candidates: Vec<_> = self
            .interfaces
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                !i.builtin
                    && visible(
                        &self.project,
                        file,
                        i.file,
                        &i.declaration.name,
                        i.declaration.visibility,
                        &name.text,
                    )
            })
            .collect();
        if candidates.len() == 1 {
            return Ok(candidates[0].0);
        }
        if candidates.is_empty() {
            if name.text == "Eq" {
                return Ok(self.builtin_eq);
            }
            if name.text == "Ord" {
                return Ok(self.builtin_ord);
            }
        }
        Err(Diagnostic::new(
            name.offset,
            format!(
                "interface '{}' must have one visible declaration",
                name.text
            ),
        ))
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
                let _ = write!(output, "lifetime:{}", name(&ty.token, function));
            }
            TypeKind::Reference {
                inner, lifetime, ..
            } => {
                let _ = write!(
                    output,
                    "&{:?}",
                    lifetime.as_ref().map(|n| name(n, function))
                );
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
    let _ = write!(result, "{relations:?}");
    result
}

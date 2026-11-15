use crate::arithmetic::convert::{Mode, Number, Rounding};
use crate::arithmetic::integer::Integer;
use crate::project::{Project, symbol};
use crate::syntax::Visibility;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

mod borrow;
mod cancellation;
mod cleanup;
mod closures;
mod completion;
mod cpu;
mod dynamic;
mod flow;
mod incremental;
mod interior;
mod interop;
mod lifetimes;
mod liveness;
mod memory;
mod methods;
mod ownership;
mod permissions;
mod region;
mod region_owners;
mod statements;
mod statics;
mod tasks;
mod text;
mod vector;

use crate::syntax::{self, Diagnostic, ExpressionKind as E, Result, Statement as S, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    Bool,
    Integer(Integer),
    Checked(Number),
    Float(crate::arithmetic::float::Format),
    Void,
    Aggregate(crate::aggregate::Key),
}

impl Type {
    pub const I32: Self = Self::Integer(Integer {
        signed: true,
        bits: 32,
        index: false,
    });
    pub(crate) fn parse(token: &Token, pointer_bits: u8) -> Result<Self> {
        match token.text.as_str() {
            "bool" => Ok(Self::Bool),
            "f32" => Ok(Self::Float(crate::arithmetic::float::Format::F32)),
            "f64" => Ok(Self::Float(crate::arithmetic::float::Format::F64)),
            text if Integer::parse(text, pointer_bits).is_some() => {
                Ok(Self::Integer(Integer::parse(text, pointer_bits).unwrap()))
            }
            "void" => Ok(Self::Void),
            _ => Err(
                Diagnostic::new(token.offset, format!("unsupported type '{}'", token.text))
                    .end(token.end),
            ),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Bool => "bool".into(),
            Self::Integer(integer) => integer.name(),
            Self::Checked(integer) => format!("checked {}", integer.name()),
            Self::Float(format) => format.name().into(),
            Self::Void => "void".into(),
            Self::Aggregate(_) => "structured value".into(),
        }
    }
    pub fn is_index(self) -> bool {
        matches!(
            self,
            Self::Integer(Integer { index: true, .. })
                | Self::Checked(Number::Integer(Integer { index: true, .. }))
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Program {
    pub statics: Vec<crate::statics::Static>,
    pub types: crate::aggregate::Types,
    pub functions: Vec<Function>,
    pub main: Option<usize>,
    #[serde(skip)]
    pub dispatch_bindings: HashMap<(usize, usize), DispatchBinding>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DispatchBinding {
    pub method: String,
    pub receiver: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Function {
    pub portable: bool,
    pub transfer: bool,
    pub task: Option<Type>,
    pub boundary: Option<syntax::Boundary>,
    pub offset: usize,
    pub symbol: String,
    pub file: usize,
    pub private: bool,
    #[serde(default)]
    pub public: bool,
    pub specialization: bool,
    #[serde(default)]
    pub generated: bool,
    pub parameters: Vec<(usize, Type)>,
    pub result: Type,
    pub body: Vec<Statement>,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Statement {
    Local(usize, Expression),
    Uninitialized(usize, Type),
    Return {
        value: Option<Expression>,
        cleanup: ExitCleanup,
    },
    If(Expression, Vec<Statement>, Vec<Statement>),
    While(Expression, Vec<Statement>),
    Break,
    Continue,
    Block(Vec<Statement>),
    Expression(Expression),
    Match(Expression, Vec<Arm>),
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ExitCleanup {
    pub normal: Vec<Statement>,
    pub error: Vec<Statement>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Arm {
    pub tag: Option<usize>,
    pub bindings: Vec<(usize, usize, Type)>,
    pub guard: Option<Expression>,
    pub body: Vec<Statement>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Expression {
    pub ty: Type,
    pub kind: ExpressionKind,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum ExpressionKind {
    Static(usize),
    Cpu(crate::cpu::Operation, Vec<Expression>, usize),
    Interior(crate::interior::Operation, Vec<Expression>),
    Permission {
        shared: bool,
        ty: Type,
        offset: usize,
        value: Box<Expression>,
    },
    TaskCreate(usize, Vec<Expression>),
    Task(crate::tasks::Operation, Vec<Expression>),
    Cancellation(crate::cancellation::Operation, Vec<Expression>),
    Await(Box<Expression>),
    ScopedTasks(Vec<Expression>),
    Yield,
    Closure(Vec<Expression>),
    ClosureCall {
        function: usize,
        environment: Box<Expression>,
        arguments: Vec<Expression>,
    },
    View {
        data: Box<Expression>,
        methods: Vec<usize>,
    },
    OwnView {
        data: Box<Expression>,
        view: Type,
        methods: Vec<usize>,
        release: usize,
    },
    BorrowView(Box<Expression>),
    ReleaseView(Box<Expression>),
    DynamicCall {
        view: Box<Expression>,
        slot: usize,
        arguments: Vec<Expression>,
    },
    FunctionPointer(usize),
    Bool(bool),
    Integer(String),
    Float(u64),
    String(Vec<u8>),
    Comptime(Box<Expression>, usize),
    Void,
    Local(usize),
    Not(Box<Expression>),
    Unary(String, Box<Expression>),
    Binary(String, Box<Expression>, Box<Expression>),
    Call(usize, Vec<Expression>),
    Numeric(String, Vec<Expression>),
    TestExpect(Box<Expression>, String),
    Convert(crate::arithmetic::convert::Mode, Number, Box<Expression>),
    ConvertedLiteral(crate::arithmetic::convert::Mode, Box<Expression>, bool),
    Assign(Box<Expression>, Box<Expression>),
    Aggregate(Vec<(usize, Expression)>),
    Repeat(Box<Expression>, usize),
    Field(Box<Expression>, usize),
    Index(Box<Expression>, Box<Expression>, usize),
    Borrow(Box<Expression>),
    Deref(Box<Expression>),
    Variant(usize, Option<Box<Expression>>),
    Try(Box<Expression>, Type, Vec<Statement>, Option<String>),
    Discard(Box<Expression>),
    Reference(Box<Expression>, #[serde(skip)] usize),
    Memory(crate::memory::Operation, Vec<Expression>),
    SliceIndex(Box<Expression>, Box<Expression>),
}

#[derive(Clone)]
struct Signature {
    task: Option<Type>,
    boundary: Option<syntax::Boundary>,
    unsafe_call: bool,
    id: usize,
    parameters: Vec<Type>,
    result: Type,
    file: usize,
    offset: usize,
    parameter_offsets: Vec<usize>,
    lifetimes: lifetimes::Contract,
}

#[derive(Clone, Copy)]
struct Binding {
    id: usize,
    ty: Type,
    mutable: bool,
    offset: usize,
    type_offset: usize,
}

struct Place {
    expression: Expression,
    binding: Binding,
    /// Static projections before the first dynamic index. A dynamic read needs
    /// this entire ancestor initialized; a dynamic write proves no new field.
    path: Vec<usize>,
    dynamic: bool,
    borrowed: Option<borrow::Loan>,
}

struct Loop {
    live: liveness::LoopNames,
    locals: usize,
    cleanup_depth: usize,
    scope_depth: usize,
    entry: flow::State,
    breaks: Vec<flow::State>,
    before_borrowed: HashMap<usize, borrow::Loan>,
    break_borrowed: Vec<HashMap<usize, borrow::Loan>>,
    accesses: Vec<borrow::LoopAccess>,
}

struct Checker<'a> {
    statics: &'a [crate::statics::Static],
    asynchronous: bool,
    methods: Vec<syntax::Method>,
    dispatch_bindings: &'a mut HashMap<(usize, usize), DispatchBinding>,
    project: &'a Project,
    signatures: &'a HashMap<String, Signature>,
    forbidden: &'a HashMap<String, (String, usize, usize, String)>,
    scopes: Vec<HashMap<String, Binding>>,
    constant_values: HashMap<usize, crate::constants::Data>,
    next_local: usize,
    result: Type,
    result_offset: usize,
    loops: Vec<Loop>,
    loop_boundary: usize,
    numeric_builtins: bool,
    test_entry: bool,
    types: &'a mut crate::aggregate::Types,
    file: usize,
    flow: flow::State,
    borrowed: HashMap<usize, borrow::Loan>,
    loans: HashMap<usize, borrow::Loan>,
    next_loan: usize,
    active_bindings: std::collections::BTreeSet<usize>,
    live_names: liveness::Names,
    pinned_bindings: std::collections::BTreeSet<usize>,
    temporary_loans: Vec<borrow::Loan>,
    protected_loans: Vec<borrow::Loan>,
    cleanups: Vec<Vec<cleanup::Deferred<'a>>>,
    in_deferred: bool,
    validating_deferred: bool,
    deferred_binding_start: Option<usize>,
    deferred_loan_start: Option<usize>,
    pending_values: Vec<(Type, usize)>,
    unsafe_depth: usize,
    deferred_moves: Vec<ownership::Move>,
    lifetimes: lifetimes::Contract,
    binding_lifetimes: HashMap<usize, syntax::TypeExpr>,
    pending_loop_accesses: Vec<Vec<borrow::LoopAccess>>,
}

pub fn check(project: &Project) -> std::result::Result<Program, crate::diagnostics::Failure> {
    crate::metrics::count("checker_invocations", 1);
    analyze(project, None)
}

pub(crate) use incremental::SemanticState;

pub(crate) fn check_incremental(
    project: &Project,
    previous: Option<SemanticState>,
) -> std::result::Result<(Program, SemanticState), crate::diagnostics::Failure> {
    crate::metrics::count("checker_invocations", 1);
    analyze_incremental(project, previous, None, true)
}

pub(crate) struct ResolvedSignature {
    pub file: usize,
    pub offset: usize,
    pub parameters: Vec<String>,
    pub result: String,
}

pub(crate) fn analyze(
    project: &Project,
    signatures: Option<&mut Vec<ResolvedSignature>>,
) -> std::result::Result<Program, crate::diagnostics::Failure> {
    analyze_incremental(project, None, signatures, true).map(|(program, _)| program)
}

pub(crate) fn analyze_module(
    project: &Project,
    signatures: Option<&mut Vec<ResolvedSignature>>,
) -> std::result::Result<Program, crate::diagnostics::Failure> {
    analyze_incremental(project, None, signatures, false).map(|(program, _)| program)
}

fn analyze_incremental(
    project: &Project,
    previous: Option<SemanticState>,
    signatures: Option<&mut Vec<ResolvedSignature>>,
    validate_artifact: bool,
) -> std::result::Result<(Program, SemanticState), crate::diagnostics::Failure> {
    for source in &project.sources {
        if let Some(import) = source.unit.c_imports.first()
            && project.settings.platform != crate::config::Platform::Host
        {
            return Err(source.diagnostic(
                Diagnostic::new(import.alias.offset, "C imports require a host target")
                    .code("E0205"),
            ));
        }
        if let Some(import) = source.unit.cpp_imports.first()
            && project.settings.platform != crate::config::Platform::Host
        {
            return Err(source.diagnostic(
                Diagnostic::new(import.alias.offset, "C++ imports require a host target")
                    .code("E0205"),
            ));
        }
        if let Some(import) = source
            .unit
            .cpp_imports
            .iter()
            .find(|import| !source.imports.contains_key(&import.alias.text))
        {
            return Err(source.diagnostic(
                Diagnostic::new(
                    import.alias.offset,
                    "C++ import bindings are not prepared yet",
                )
                .code("E0205")
                .note("C++ header inspection and generated modules are being implemented."),
            ));
        }
    }
    if project.settings.cancelled() {
        return Err("analysis cancelled".into());
    }
    crate::constants::validate(project)?;
    let (reflected, types) = crate::reflection::expand(project)?;
    if project.settings.cancelled() {
        return Err("analysis cancelled".into());
    }
    let generic_validation_fingerprint = crate::generics::validation_fingerprint(&reflected);
    let generic_bindings = previous
        .as_ref()
        .and_then(|state| state.generic_bindings(&generic_validation_fingerprint));
    let expanded = crate::generics::expand(&reflected, types, generic_bindings)?;
    if project.settings.cancelled() {
        return Err("analysis cancelled".into());
    }
    let (mut program, contract) = {
        let _phase = crate::metrics::phase("expanded_check");
        check_expanded_collect(
            &expanded.project,
            expanded.types,
            signatures,
            previous,
            validate_artifact,
        )?
    };
    // Persist the pre-postpass form. Comptime rewrites expressions in place, so
    // caching the final program would lose the inputs needed to reevaluate a
    // changed comptime callee on the next compiler process.
    let raw = {
        let _phase = crate::metrics::phase("semantic_snapshot");
        program.clone()
    };
    {
        let _phase = crate::metrics::phase("statics_validate");
        crate::statics::validate(&program, project)?;
    }
    {
        let _phase = crate::metrics::phase("permissions_validate");
        crate::permissions::validate(&mut program, project)?;
    }
    crate::comptime::evaluate(&mut program, project)?;
    let state = SemanticState::new(
        contract,
        generic_validation_fingerprint,
        &expanded.validation_bindings,
        raw,
        &expanded.project,
        &program,
    );
    Ok((program, state))
}

pub(crate) fn check_expanded(
    project: &Project,
    types: crate::aggregate::Types,
) -> std::result::Result<Program, crate::diagnostics::Failure> {
    check_expanded_collect(project, types, None, None, true).map(|(program, _)| program)
}

fn check_expanded_collect(
    project: &Project,
    mut types: crate::aggregate::Types,
    mut resolved: Option<&mut Vec<ResolvedSignature>>,
    previous: Option<SemanticState>,
    validate_artifact: bool,
) -> std::result::Result<(Program, String), crate::diagnostics::Failure> {
    for (file, source) in project.sources.iter().enumerate() {
        for name in source
            .unit
            .records
            .iter()
            .map(|r| &r.name)
            .chain(source.unit.enumerations.iter().map(|e| &e.name))
        {
            if Type::parse(name, project.settings.pointer_bits).is_ok() {
                return Err(source.diagnostic(
                    Diagnostic::new(name.offset, "cannot redeclare a built-in type").end(name.end),
                ));
            }
        }
        for record in &source.unit.records {
            if !record.generics.is_empty() || !record.lifetimes.is_empty() {
                continue;
            }
            types
                .named(project, file, &record.name)
                .map_err(|e| source.diagnostic(e))?;
        }
        for enumeration in &source.unit.enumerations {
            if !enumeration.generics.is_empty() || !enumeration.lifetimes.is_empty() {
                continue;
            }
            types
                .named(project, file, &enumeration.name)
                .map_err(|e| source.diagnostic(e))?;
        }
    }
    let declarations: Vec<_> = project
        .sources
        .iter()
        .enumerate()
        .flat_map(|(file, source)| {
            source
                .unit
                .functions
                .iter()
                .map(move |function| (file, function))
        })
        .collect();
    let mut signatures = Vec::new();
    let mut shared = HashMap::new();
    let mut local = HashMap::new();
    let mut failures = crate::diagnostics::Failure::default();
    for (id, &(file, function)) in declarations.iter().enumerate() {
        let source = &project.sources[file];
        let result = (|| -> Result<Signature> {
            let previous = local.insert((file, function.name.text.clone()), (file, function.name.offset));
            let previous = previous.or_else(|| if function.visibility != Visibility::Private {
                shared.insert((source.module.clone(), function.name.text.clone()), (file, function.name.offset))
            } else { None });
            if let Some((earlier_file, earlier_offset)) = previous {
                return Err(Diagnostic::new(function.name.offset, format!("duplicate function '{}'; each scope permits one declaration with this name", function.name.text)).code("E0202").related(project.sources[earlier_file].label(earlier_offset, "first declared here")));
            }
            let mut parameters = Vec::new();
            for (_, token) in &function.parameters {
                let ty = types.resolve(project, file, token)?;
                if ty == Type::Void {
                    return Err(Diagnostic::new(
                        token.token.offset,
                        "void parameters are not supported",
                    ));
                }
                parameters.push(ty);
            }
            Ok(Signature {
                task: if function.asynchronous {Some(types.task_type(project,file,&function.name,crate::tasks::Kind::Value)?)} else {None},
                boundary: function.boundary,
                unsafe_call: function.unsafe_call,
                lifetimes: lifetimes::Contract::check(project, file, &mut types, function)?,
                id,
                parameters,
                result: types.resolve(project, file, &function.result)?,
                file,
                offset: function.name.offset,
                parameter_offsets: function.parameters.iter().map(|(_, ty)| ty.token.offset).collect(),
            })
        })()
        .map_err(|e| source.diagnostic(e.default_code("E0302")));
        match result {
            Ok(signature) => {
                if let Some(resolved) = &mut resolved
                    && !function.name.text.starts_with('$')
                {
                    resolved.push(ResolvedSignature {
                        file,
                        offset: function.name.offset,
                        parameters: signature
                            .parameters
                            .iter()
                            .map(|ty| types.name(*ty))
                            .collect(),
                        result: types.name(signature.result),
                    });
                }
                signatures.push(signature);
            }
            Err(error) => failures.append(error),
        }
        if failures.diagnostics.len() == crate::diagnostics::LIMIT {
            break;
        }
    }
    if !failures.diagnostics.is_empty() {
        return Err(failures);
    }
    crate::interop::validate(
        project,
        &types,
        &declarations,
        &signatures
            .iter()
            .map(|s| (s.parameters.clone(), s.result))
            .collect::<Vec<_>>(),
    )?;
    let entries: Vec<_> = declarations
        .iter()
        .enumerate()
        .filter(|(_, (file, function))| {
            project.sources[*file].module == project.entry && function.name.text == "main"
        })
        .map(|(id, _)| id)
        .collect();
    let executable = project.kind == crate::config::ArtifactKind::Executable
        || (project.kind == crate::config::ArtifactKind::Component
            && project
                .settings
                .world
                .as_deref()
                .and_then(crate::config::command_world_version)
                .is_some());
    if validate_artifact && executable && entries.len() != 1 {
        return Err(project.sources[0].diagnostic(Diagnostic::new(
            0,
            if entries.is_empty() {
                "missing entry point: fn main() -> i32"
            } else {
                "ambiguous entry point: fn main() -> i32"
            },
        )));
    }
    let main = if validate_artifact && executable {
        Some(entries[0])
    } else {
        None
    };
    if let Some(main) = main
        && (!signatures[main].parameters.is_empty()
            || (signatures[main].result != Type::I32
                && !(project.test_entry.is_some()
                    && types.result_parts(signatures[main].result)
                        == Some((Type::Void, Type::I32))))
            || signatures[main].task.is_some())
    {
        return Err(
            project.sources[declarations[main].0].diagnostic(Diagnostic::new(
                declarations[main].1.name.offset,
                "entry point must be fn main() -> i32",
            )),
        );
    }
    if validate_artifact
        && matches!(
            project.kind,
            crate::config::ArtifactKind::StaticLibrary | crate::config::ArtifactKind::SharedLibrary
        )
        && !declarations
            .iter()
            .any(|(_, f)| f.boundary == Some(syntax::Boundary::Export))
    {
        return Err(project.sources[0].diagnostic(Diagnostic::new(
            0,
            "a library requires at least one export C function",
        )));
    }
    let statics = crate::statics::declarations(
        project,
        &signatures.iter().map(|s| s.result).collect::<Vec<_>>(),
    )?;
    let contract = {
        let _phase = crate::metrics::phase("semantic_contract");
        incremental::contract_fingerprint(project, &types, &statics, &declarations, &signatures)
    };
    let mut plan = {
        let _phase = crate::metrics::phase("semantic_plan");
        incremental::Plan::new(previous, project, &contract, &declarations)
    };
    plan.merge_types(&mut types);
    let mut checked = Vec::new();
    let mut dispatch_bindings = HashMap::new();
    for (function_id, &(file, function)) in declarations.iter().enumerate() {
        let source = &project.sources[file];
        if let Some(reused) = plan.take_reused(function_id) {
            checked.push(reused);
            crate::metrics::count("semantic_units_reused", 1);
            continue;
        }
        crate::metrics::count("semantic_units_rechecked", 1);
        let signature = &signatures[function_id];
        if function.signature_only {
            let mut names = HashSet::new();
            let mut parameters = Vec::with_capacity(function.parameters.len());
            for ((name, _), &ty) in function.parameters.iter().zip(&signature.parameters) {
                if !names.insert(&name.text) {
                    failures.append(
                        source.diagnostic(
                            Diagnostic::new(name.offset, "duplicate parameter name")
                                .end(name.end)
                                .default_code("E0302"),
                        ),
                    );
                    break;
                }
                parameters.push((parameters.len(), ty));
            }
            if parameters.len() == function.parameters.len() {
                let identity = if function.visibility == Visibility::Private {
                    &source.logical
                } else {
                    &source.module
                };
                checked.push(Function {
                    portable: function.portable,
                    transfer: false,
                    task: signature.task,
                    boundary: function.boundary,
                    offset: function.name.offset,
                    symbol: if function.boundary.is_some() {
                        function
                            .link_name
                            .clone()
                            .unwrap_or_else(|| function.name.text.clone())
                    } else {
                        symbol(&format!("{identity}\0{}", function.name.text))
                    },
                    file,
                    private: function.visibility == Visibility::Private,
                    public: function.visibility == Visibility::Public,
                    specialization: function.name.text.starts_with("$specialize_")
                        || function.generator.is_some(),
                    generated: function.generator.is_some(),
                    parameters,
                    result: signature.result,
                    body: Vec::new(),
                });
            }
            continue;
        }
        let mut visible = HashMap::new();
        let mut forbidden = HashMap::new();
        // Shared module declarations first; this file's private declarations
        // then take precedence within their own visibility boundary.
        for private in [false, true] {
            for (id, &(other_file, other)) in declarations.iter().enumerate() {
                if (other.visibility == Visibility::Private) != private {
                    continue;
                }
                if project.sources[other_file].module == source.module {
                    if !private
                        || other_file == file
                        || crate::project::paired_unit_test(project, file, other_file)
                    {
                        visible.insert(other.name.text.clone(), signatures[id].clone());
                    } else {
                        forbidden.insert(other.name.text.clone(), (format!("function '{}' is not visible: file-private functions can only be called from their defining file or its paired _test.zeo unit test; move this test next to the declaration or expose a public API for integration tests", other.name.text), other_file, other.name.offset, "private function declared here".into()));
                    }
                }
                for import in &source.unit.imports {
                    if project.sources[other_file].module == source.imports[&import.alias.text] {
                        let name = format!("{}.{}", import.alias.text, other.name.text);
                        if other.visibility == Visibility::Public {
                            visible.insert(name, signatures[id].clone());
                        } else {
                            forbidden.insert(name.clone(), (format!("function '{name}' is not visible: only public functions can be called across modules"), other_file, other.name.offset, format!("{} function declared here", if private { "file-private" } else { "module-visible" })));
                        }
                    }
                }
            }
        }
        let methods: Vec<_> = function
            .methods
            .iter()
            .chain(&source.unit.methods)
            .cloned()
            .collect();
        for method in &methods {
            if let Some((id, _)) = declarations
                .iter()
                .enumerate()
                .find(|(_, (file, function))| {
                    *file == method.target.0 && function.name.text == method.target.1
                })
            {
                visible.insert(method.target.1.clone(), signatures[id].clone());
            }
        }
        let signature = &visible[&function.name.text];
        let body = (|| -> Result<Function> {
            let mut checker = Checker {
                statics: &statics,
                asynchronous: function.asynchronous,
                methods: methods.clone(),
                dispatch_bindings: &mut dispatch_bindings,
                types: &mut types,
                file,
                flow: Default::default(),
                borrowed: HashMap::new(),
                loans: HashMap::new(),
                next_loan: 0,
                active_bindings: Default::default(),
                live_names: Default::default(),
                pinned_bindings: Default::default(),
                temporary_loans: Vec::new(),
                protected_loans: Vec::new(),
                cleanups: Vec::new(),
                in_deferred: false,
                validating_deferred: false,
                deferred_binding_start: None,
                deferred_loan_start: None,
                pending_values: Vec::new(),
                unsafe_depth: 0,
                deferred_moves: Vec::new(),
                lifetimes: signature.lifetimes.clone(),
                binding_lifetimes: HashMap::new(),
                pending_loop_accesses: Vec::new(),
                project,
                signatures: &visible,
                forbidden: &forbidden,
                scopes: vec![HashMap::new()],
                constant_values: HashMap::new(),
                next_local: 0,
                result: signature.result,
                result_offset: function.result.token.offset,
                loops: Vec::new(),
                loop_boundary: 0,
                numeric_builtins: source
                    .imports
                    .get("num")
                    .is_none_or(|module| module.starts_with("builtin:")),
                test_entry: project.test_entry.is_some()
                    && source.module == project.entry
                    && function.name.text == "main",
            };
            let mut parameters = Vec::new();
            for ((name, token), &ty) in function.parameters.iter().zip(&signature.parameters) {
                let id = checker.bind(name, ty, false, token.token.offset)?;
                checker.flow.initialize(id, &[], ty, checker.types);
                if checker.types.carries_borrow(ty) {
                    let mutable =
                        checker.types.exclusive_reference(ty) || checker.types.owns_resources(ty);
                    let loan = checker.new_loan(
                        vec![borrow::Origin {
                            root: borrow::Root::Parameter(id),
                            path: Some(Vec::new()),
                            opaque: false,
                            region_slot: None,
                            shared: false,
                        }],
                        mutable,
                        Default::default(),
                    );
                    checker.borrowed.insert(id, loan);
                    checker.active_bindings.insert(id);
                }
                parameters.push((id, ty));
            }
            let (body, returns) = if function.signature_only {
                (Vec::new(), true)
            } else {
                checker.statements(&function.body)?
            };
            if signature.result != Type::Void && !returns {
                return Err(Diagnostic::new(
                    function.name.offset,
                    format!(
                        "function may reach its end without returning {}",
                        signature.result.name()
                    ),
                ));
            }
            let identity = if function.visibility == Visibility::Private {
                &source.logical
            } else {
                &source.module
            };
            Ok(Function {
                portable: function.portable,
                transfer: false,
                task: signature.task,
                boundary: function.boundary,
                offset: function.name.offset,
                symbol: if function.boundary.is_some() {
                    function.name.text.clone()
                } else {
                    symbol(&format!("{identity}\0{}", function.name.text))
                },
                file,
                private: function.visibility == Visibility::Private,
                public: function.visibility == Visibility::Public,
                specialization: function.name.text.starts_with("$specialize_")
                    || function.generator.is_some(),
                generated: function.generator.is_some(),
                parameters,
                result: signature.result,
                body,
            })
        })()
        .map_err(|e| source.diagnostic(e.default_code("E0302")));
        match body {
            Ok(body) => checked.push(body),
            Err(error) => failures.append(error),
        }
        if failures.diagnostics.len() == crate::diagnostics::LIMIT {
            break;
        }
    }
    if !failures.diagnostics.is_empty() {
        return Err(failures);
    }
    Ok((
        Program {
            statics,
            types,
            functions: checked,
            main,
            dispatch_bindings,
        },
        contract,
    ))
}

impl Checker<'_> {
    fn intrinsic_name<'a>(&self, name: &'a str) -> std::borrow::Cow<'a, str> {
        crate::intrinsics::qualified(name, &self.project.sources[self.file].imports)
    }
    fn intrinsic_shadowed(&self, namespace: &str, token: &Token) -> bool {
        if self.intrinsic_name(&token.text) != token.text {
            return false;
        }
        self.lookup(&Token {
            text: namespace.into(),
            ..token.clone()
        })
        .is_some()
    }
    fn reject_bare_intrinsic(&self, token: &Token) -> Result<()> {
        let Some((namespace, _)) = token.text.split_once('.') else {
            return Ok(());
        };
        if !crate::intrinsics::is_namespace(namespace)
            || self.project.sources[self.file]
                .imports
                .contains_key(namespace)
            || self
                .lookup(&Token {
                    text: namespace.into(),
                    ..token.clone()
                })
                .is_some()
        {
            return Ok(());
        }
        let package = if self.project.sources[self.file].imports.contains_key("core") {
            "core"
        } else {
            "std"
        };
        Err(Diagnostic::new(
            token.offset,
            format!(
                "unqualified intrinsic namespace '{namespace}'; write 'use {package};' and call '{package}.{}'",
                token.text
            ),
        )
        .end(token.end)
        .code("E0302"))
    }
    fn require(&self, actual: Type, expected: Type, span: std::ops::Range<usize>) -> Result<()> {
        if actual == expected {
            Ok(())
        } else {
            Err(Diagnostic::new(
                span.start,
                format!(
                    "expected {}, found {}",
                    self.types.name(expected),
                    self.types.name(actual)
                ),
            )
            .end(span.end)
            .code("E0301"))
        }
    }

    fn pattern_bindings(
        &mut self,
        arm: &syntax::Arm,
        payload: Option<Type>,
    ) -> Result<Vec<(usize, usize, Type)>> {
        use crate::aggregate::Shape;
        use syntax::PatternBindings;
        let invalid = || {
            Diagnostic::new(
                arm.name.offset,
                "pattern bindings do not match the variant payload",
            )
        };
        let fields = match (&arm.bindings, payload) {
            (PatternBindings::Unit, None) => return Ok(Vec::new()),
            (PatternBindings::Tuple(names), Some(Type::Aggregate(key))) => {
                let Shape::Tuple(types) = self.types.get(key) else {
                    return Err(invalid());
                };
                if names.len() != types.len() {
                    return Err(invalid());
                }
                names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| (name, i, types[i]))
                    .collect::<Vec<_>>()
            }
            (PatternBindings::Record(names), Some(ty @ Type::Aggregate(key))) => {
                if !matches!(self.types.get(key), Shape::Record { .. }) {
                    return Err(invalid());
                }
                let mut fields = Vec::new();
                for (field, name) in names {
                    let (index, ty) = self.types.field(self.project, self.file, ty, field)?;
                    if fields.iter().any(|(_, i, _)| *i == index) {
                        return Err(Diagnostic::new(field.offset, "duplicate pattern field"));
                    }
                    fields.push((name, index, ty));
                }
                if (0..self.types.children(ty).0).any(|i| {
                    self.types.owns_resources(self.types.child(ty, i))
                        && !fields.iter().any(|(_, field, _)| *field == i)
                }) {
                    return Err(Diagnostic::new(
                        arm.name.offset,
                        "pattern must bind every owning payload field",
                    ));
                }
                if (0..self.types.children(ty).0).any(|i| {
                    self.types.contains_result(self.types.child(ty, i))
                        && !fields.iter().any(|(_, field, _)| *field == i)
                }) {
                    return Err(Diagnostic::new(
                        arm.name.offset,
                        "pattern must handle or explicitly discard every Result field",
                    ));
                }
                fields
            }
            _ => return Err(invalid()),
        };
        let mut bindings = Vec::new();
        for (name, field, ty) in fields {
            if name.text == "_" {
                if self.types.owns_resources(ty) {
                    return Err(Diagnostic::new(
                        name.offset,
                        "cannot discard an owning payload; bind and release or transfer it",
                    ));
                }
                continue;
            }
            let id = self.bind(name, ty, false, name.offset)?;
            self.flow.initialize(id, &[], ty, self.types);
            bindings.push((id, field, ty));
        }
        Ok(bindings)
    }

    fn record_value(
        &mut self,
        ty: Type,
        fields: &[(Token, syntax::Expression)],
        token: &Token,
    ) -> Result<Expression> {
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                token.offset,
                "record construction requires a record type",
            ));
        };
        let crate::aggregate::Shape::Record {
            fields: declared, ..
        } = self.types.get(key)
        else {
            return Err(Diagnostic::new(
                token.offset,
                "record construction requires a record type",
            ));
        };
        let count = declared.len();
        let mut values = Vec::new();
        for (name, value) in fields {
            let (index, expected) = self.types.field(self.project, self.file, ty, name)?;
            if values.iter().any(|(i, _)| *i == index) {
                return Err(Diagnostic::new(name.offset, "duplicate field initializer"));
            }
            let checked = self.expression_with(value, Some(expected))?;
            self.require(checked.ty, expected, value.span())?;
            values.push((index, checked));
        }
        if values.len() != count {
            return Err(Diagnostic::new(
                token.offset,
                "record construction must initialize every field",
            ));
        }
        self.reference_value(Expression {
            ty,
            kind: ExpressionKind::Aggregate(values),
        })
    }

    fn variant_call(
        &mut self,
        name: &Token,
        args: &[syntax::Expression],
        expected: Option<Type>,
    ) -> Result<Option<Expression>> {
        let inferred = if name.text == "Option.Some"
            && expected.is_none()
            && args.len() == 1
            && crate::aggregate::Types::builtin_generic(self.project, self.file, "Option")
        {
            let value = self.expression(&args[0])?;
            let ty = self.types.optional(value.ty, name)?;
            Some((ty, value))
        } else {
            None
        };
        let Some((ty, tag, variant)) = self.types.variant(
            self.project,
            self.file,
            name,
            expected.or(inferred.as_ref().map(|(ty, _)| *ty)),
        )?
        else {
            return Ok(None);
        };
        let payload = if let Some(payload) = variant.payload {
            let Type::Aggregate(key) = payload else {
                unreachable!()
            };
            let crate::aggregate::Shape::Tuple(types) = self.types.get(key) else {
                return Err(Diagnostic::new(
                    name.offset,
                    "named variant payload requires new Type.Variant { fields }",
                ));
            };
            let types = types.clone();
            if args.len() != types.len() {
                return Err(Diagnostic::new(
                    name.offset,
                    "wrong number of variant payload arguments",
                ));
            }
            let mut values = Vec::new();
            if let Some((_, value)) = inferred {
                values.push((0, value));
            } else {
                for (index, (value, ty)) in args.iter().zip(types).enumerate() {
                    let checked = self.expression_with(value, Some(ty))?;
                    self.require(checked.ty, ty, value.span())?;
                    values.push((index, checked));
                }
            }
            Some(Box::new(self.reference_value(Expression {
                ty: payload,
                kind: ExpressionKind::Aggregate(values),
            })?))
        } else {
            if !args.is_empty() {
                return Err(Diagnostic::new(
                    name.offset,
                    "unit variant does not take payload arguments",
                ));
            }
            None
        };
        Ok(Some(Expression {
            ty,
            kind: ExpressionKind::Variant(tag, payload),
        }))
    }

    fn is_place(value: &syntax::Expression) -> bool {
        match &value.kind {
            E::Name | E::Deref(_) => true,
            E::Field(base, _) | E::Index(base, _) => Self::is_place(base),
            _ => false,
        }
    }

    fn place(&mut self, value: &syntax::Expression) -> Result<Place> {
        match &value.kind {
            E::Name => {
                if let Some(place) = self.static_place(value)? {
                    return Ok(place);
                }
                let mut names = value.token.text.split('.');
                let name = Token {
                    text: names.next().unwrap().into(),
                    ..value.token.clone()
                };
                let binding = self.lookup(&name).ok_or_else(|| {
                    self.unknown(
                        &name,
                        "binding",
                        self.scopes
                            .iter()
                            .flat_map(|scope| scope.keys().map(String::as_str)),
                    )
                })?;
                if self.project.symbols.is_some() && !name.text.starts_with('$') {
                    let reference = Token {
                        end: name.offset + name.text.len(),
                        ..name.clone()
                    };
                    let target = self.project.source_token(self.file, binding.offset);
                    self.project.record_symbol(
                        self.file,
                        &reference,
                        (self.file, &target),
                        crate::analysis::SymbolKind::Variable,
                        self.project.display_type(&self.types.name(binding.ty)),
                    );
                }
                let mut place = Expression {
                    ty: binding.ty,
                    kind: ExpressionKind::Local(binding.id),
                };
                let mut path = Vec::new();
                for (component, name) in names.enumerate() {
                    let token = self
                        .project
                        .source_component(self.file, &value.token, component + 1)
                        .unwrap_or_else(|| Token {
                            text: name.into(),
                            ..value.token.clone()
                        });
                    let (index, ty) = self
                        .types
                        .field(self.project, self.file, place.ty, &token)
                        .map_err(|mut error| {
                            error.offset = value.token.offset;
                            error
                        })?;
                    path.push(index);
                    place = Expression {
                        ty,
                        kind: ExpressionKind::Field(Box::new(place), index),
                    };
                }
                Ok(Place {
                    expression: place,
                    binding,
                    path,
                    dynamic: false,
                    borrowed: None,
                })
            }
            E::Field(base, token) => {
                let Place {
                    expression: base,
                    binding,
                    mut path,
                    dynamic,
                    mut borrowed,
                } = self.place(base)?;
                let (index, ty) = self.types.field(self.project, self.file, base.ty, token)?;
                if !dynamic {
                    path.push(index);
                }
                if let Some(loan) = &mut borrowed {
                    loan.project(Some(index));
                }
                Ok(Place {
                    expression: Expression {
                        ty,
                        kind: ExpressionKind::Field(Box::new(base), index),
                    },
                    binding,
                    path,
                    dynamic,
                    borrowed,
                })
            }
            E::Index(base, index) => {
                if self.hint(base).is_some_and(|ty| {
                    matches!(
                        self.types.memory_kind(ty),
                        Some(crate::memory::Kind::Slice | crate::memory::Kind::SliceMut)
                    )
                }) {
                    return self.slice_place(base, index, &value.token);
                }
                let Place {
                    expression: base,
                    binding,
                    mut path,
                    dynamic,
                    mut borrowed,
                } = self.place(base)?;
                let (ty, length) = self.array_element(base.ty, &value.token)?;
                let index = self.index(index, length)?;
                let constant = if let ExpressionKind::Integer(text) = &index.kind {
                    text.parse::<usize>().ok()
                } else {
                    None
                };
                if !dynamic && let Some(index) = constant {
                    path.push(index);
                }
                if let Some(loan) = &mut borrowed {
                    loan.project(constant);
                }
                Ok(Place {
                    expression: Expression {
                        ty,
                        kind: ExpressionKind::Index(Box::new(base), Box::new(index), length),
                    },
                    binding,
                    path,
                    dynamic: dynamic || constant.is_none(),
                    borrowed,
                })
            }
            E::Deref(inner) => {
                let inner = if Self::is_place(inner) {
                    let inner = self.read_place(inner, false)?;
                    self.reference_value(inner)?
                } else {
                    self.expression(inner)?
                };
                let (ty, _) = self.types.reference_parts(inner.ty).ok_or_else(|| {
                    Diagnostic::new(
                        value.token.offset,
                        "dereference requires a checked reference",
                    )
                })?;
                let loan = self
                    .reference_origin(&inner)
                    .expect("checked dereference origin");
                let first = &loan.origins[0];
                let (id, parameter) = match first.root {
                    borrow::Root::Local(id) => (id, false),
                    borrow::Root::Parameter(id) => (id, true),
                    borrow::Root::Static(id) => (statics::binding_id(id), false),
                };
                let mut binding = self.binding_by_id(id).ok_or_else(|| {
                    Diagnostic::new(value.token.offset, "borrow outlives its local storage")
                })?;
                if parameter {
                    binding.ty = self.types.reference_parts(binding.ty).unwrap().0;
                }
                let path = first.path.clone().unwrap_or_default();
                let dynamic = first.path.is_none();
                Ok(Place {
                    expression: Expression {
                        ty,
                        kind: ExpressionKind::Deref(Box::new(inner)),
                    },
                    binding,
                    path,
                    dynamic,
                    borrowed: Some(loan),
                })
            }
            _ => Err(Diagnostic::new(
                value.token.offset,
                "assignment or borrow requires a local place",
            )),
        }
    }

    fn read_place(&mut self, value: &syntax::Expression, consume: bool) -> Result<Expression> {
        if matches!(value.kind, E::Name)
            && let Some(constant) = self.module_constant(&value.token)?
        {
            return Ok(constant);
        }
        let place = self.place(value)?;
        self.check_place_read(&place, value.token.offset)?;
        let access = if self.types.exclusive_reference(place.expression.ty) {
            borrow::Access::Write
        } else {
            borrow::Access::Read
        };
        let origins = self.place_origins(&place);
        self.record_loop_access(
            &origins,
            access,
            place.borrowed.is_some().then_some(place.binding.id),
            value.token.offset,
        );
        if consume && self.types.noncopy(place.expression.ty) {
            return Err(Diagnostic::new(value.token.offset, "non-copy resource or exclusive reference transfer requires explicit move or reborrow").local(place.binding.offset, "binding declared here"));
        }
        if consume && self.types.contains_result(place.expression.ty) {
            self.handle_result_read(&place);
        }
        Ok(place.expression)
    }

    fn constant_length(&self, token: &Token) -> Result<usize> {
        let first = token.text.split('.').next().unwrap_or("");
        if let Some(binding) = self.scopes.iter().rev().find_map(|scope| scope.get(first)) {
            let Some(crate::constants::Data::Integer(value)) =
                self.constant_values.get(&binding.id)
            else {
                return Err(Diagnostic::new(
                    token.offset,
                    "array length requires a compile-time integer constant",
                ));
            };
            if first != token.text {
                return Err(Diagnostic::new(
                    token.offset,
                    "array length cannot access fields of a local constant",
                ));
            }
            return crate::constants::integer_length(
                &value.to_string(),
                token,
                self.project.settings.pointer_bits,
            );
        }
        crate::constants::length(self.project, self.file, token)
    }

    fn resolve_local_type(&mut self, ty: &syntax::TypeExpr) -> Result<Type> {
        let mut ty = ty.clone();
        self.replace_local_lengths(&mut ty)?;
        self.types.resolve(self.project, self.file, &ty)
    }

    fn replace_local_lengths(&self, ty: &mut syntax::TypeExpr) -> Result<()> {
        match &mut ty.kind {
            syntax::TypeKind::Array(element, count) => {
                self.replace_local_lengths(element)?;
                count.text = self.constant_length(count)?.to_string();
            }
            syntax::TypeKind::Applied(arguments) | syntax::TypeKind::Tuple(arguments) => {
                for argument in arguments {
                    self.replace_local_lengths(argument)?;
                }
            }
            syntax::TypeKind::Reference { inner, .. } => self.replace_local_lengths(inner)?,
            syntax::TypeKind::Name | syntax::TypeKind::Resolved(_) => {}
        }
        Ok(())
    }

    fn array_element(&self, ty: Type, token: &Token) -> Result<(Type, usize)> {
        if let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Array { element, length } = self.types.get(key)
        {
            return Ok((*element, *length));
        }
        Err(Diagnostic::new(token.offset, "indexing requires an array"))
    }

    fn index(&mut self, value: &syntax::Expression, length: usize) -> Result<Expression> {
        let checked = self.expression_with(
            value,
            Some(Type::Integer(Integer {
                signed: false,
                bits: self.project.settings.pointer_bits,
                index: true,
            })),
        )?;
        if !matches!(checked.ty, Type::Integer(_)) {
            return Err(Diagnostic::new(
                value.token.offset,
                "array index must be an integer",
            ));
        }
        if let ExpressionKind::Integer(text) = &checked.kind
            && text.parse::<usize>().ok().is_none_or(|i| i >= length)
        {
            return Err(
                Diagnostic::new(value.token.offset, "array index is out of bounds")
                    .end(value.token.end),
            );
        }
        Ok(checked)
    }

    fn unknown<'a>(
        &self,
        token: &Token,
        kind: &str,
        names: impl Iterator<Item = &'a str>,
    ) -> Diagnostic {
        let mut diagnostic =
            Diagnostic::new(token.offset, format!("unknown {kind} '{}'", token.text))
                .end(token.end)
                .code("E0201");
        let mut candidates: Vec<_> = names
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter_map(|name| {
                if token.text.len() > 128 || name.len() > 128 {
                    return None;
                }
                let distance = edit_distance(&token.text, name);
                (distance <= 2).then_some((distance, name))
            })
            .collect();
        candidates.sort();
        if let Some(&(distance, name)) = candidates.first()
            && candidates.get(1).is_none_or(|next| next.0 > distance)
        {
            diagnostic = diagnostic.suggestion(
                token.offset,
                token.end,
                name,
                &format!(
                    "If you meant '{name}', replace '{}' with '{name}'.",
                    token.text
                ),
            );
        } else {
            diagnostic = diagnostic.note(format!(
                "Check the spelling and ensure the {kind} is declared and visible in this scope."
            ));
        }
        diagnostic
    }
    fn bind(&mut self, name: &Token, ty: Type, mutable: bool, type_offset: usize) -> Result<usize> {
        let scope = self.scopes.last_mut().unwrap();
        if let Some(previous) = scope.get(&name.text) {
            return Err(
                Diagnostic::new(name.offset, "duplicate binding in this scope")
                    .code("E0202")
                    .local(previous.offset, "first binding declared here"),
            );
        }
        let id = self.next_local;
        self.next_local += 1;
        scope.insert(
            name.text.clone(),
            Binding {
                id,
                ty,
                mutable,
                offset: name.offset,
                type_offset,
            },
        );
        if self.project.symbols.is_some() && !name.text.starts_with('$') {
            self.project.record_symbol(
                self.file,
                name,
                (self.file, name),
                crate::analysis::SymbolKind::Variable,
                format!(
                    "{}: {}",
                    name.text,
                    self.project.display_type(&self.types.name(ty))
                ),
            );
        }
        Ok(id)
    }

    fn lookup(&self, name: &Token) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name.text).copied())
            .or_else(|| {
                self.static_name(&name.text)
                    .filter(|(_, fields)| fields.is_empty())
                    .and_then(|(id, _)| self.static_binding(id))
            })
    }

    fn condition(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let checked = self.expression(value)?;
        self.require(checked.ty, Type::Bool, value.span())?;
        Ok(checked)
    }

    fn test_expect(
        &mut self,
        arguments: &[syntax::Expression],
        token: &Token,
    ) -> Result<Expression> {
        if arguments.len() != 1 {
            return Err(Diagnostic::new(
                token.offset,
                format!("expected 1 argument, found {}", arguments.len()),
            ));
        }
        let condition = self.condition(&arguments[0])?;
        let label = self.project.sources[self.file].label(token.offset, "assertion failed");
        Ok(Expression {
            ty: Type::Void,
            kind: ExpressionKind::TestExpect(
                Box::new(condition),
                format!("{}:{}:{}", label.path, label.line, label.column),
            ),
        })
    }

    fn module_constant(&mut self, token: &Token) -> Result<Option<Expression>> {
        if self
            .scopes
            .iter()
            .any(|scope| scope.contains_key(token.text.split('.').next().unwrap_or("")))
        {
            return Ok(None);
        }
        let Some(constant) = crate::constants::lookup(self.project, self.file, token)? else {
            return Ok(None);
        };
        if self.project.symbols.is_some() {
            let target = self.project.source_token(constant.file, constant.offset);
            self.project.record_symbol(
                self.file,
                token,
                (constant.file, &target),
                crate::analysis::SymbolKind::Static,
                constant.ty.name(),
            );
        }
        let (ty, kind) = match (constant.ty, constant.data) {
            (crate::constants::Kind::Scalar(ty), crate::constants::Data::Integer(value)) => {
                (ty, ExpressionKind::Integer(value.to_string()))
            }
            (crate::constants::Kind::Scalar(ty), crate::constants::Data::Bool(value)) => {
                (ty, ExpressionKind::Bool(value))
            }
            (crate::constants::Kind::Scalar(ty), crate::constants::Data::Float(value)) => {
                (ty, ExpressionKind::Float(value))
            }
            (crate::constants::Kind::Text, crate::constants::Data::Text(value)) => (
                self.types.memory(crate::memory::Kind::Text),
                ExpressionKind::String(value),
            ),
            _ => unreachable!(),
        };
        Ok(Some(Expression { ty, kind }))
    }

    fn expression(&mut self, value: &syntax::Expression) -> Result<Expression> {
        self.expression_with(value, None)
    }

    fn hint(&self, value: &syntax::Expression) -> Option<Type> {
        match &value.kind {
            E::Name => {
                if let Some((id, fields)) = self.static_name(&value.token.text) {
                    let mut ty = self.statics[id].ty;
                    for name in fields {
                        ty = self
                            .types
                            .field(
                                self.project,
                                self.file,
                                ty,
                                &Token {
                                    text: name.into(),
                                    ..value.token.clone()
                                },
                            )
                            .ok()?
                            .1;
                    }
                    return Some(ty);
                }
                let mut names = value.token.text.split('.');
                let root = Token {
                    text: names.next()?.into(),
                    ..value.token.clone()
                };
                let mut ty = self.lookup(&root)?.ty;
                for name in names {
                    ty = self
                        .types
                        .field(
                            self.project,
                            self.file,
                            ty,
                            &Token {
                                text: name.into(),
                                ..value.token.clone()
                            },
                        )
                        .ok()?
                        .1;
                }
                Some(ty)
            }
            E::Field(base, token) => self
                .types
                .field(self.project, self.file, self.hint(base)?, token)
                .ok()
                .map(|(_, ty)| ty),
            E::Index(base, _) => self
                .array_element(self.hint(base)?, &value.token)
                .ok()
                .map(|(ty, _)| ty),
            E::Deref(inner) => {
                let Type::Aggregate(key) = self.hint(inner)? else {
                    return None;
                };
                if let crate::aggregate::Shape::Reference { inner: ty, .. } = self.types.get(key) {
                    Some(*ty)
                } else {
                    None
                }
            }
            E::Try(inner) => self
                .hint(inner)
                .and_then(|ty| self.types.result_parts(ty).map(|(ty, _)| ty)),
            E::Call(callee, args) => self
                .signatures
                .get(&callee.token.text)
                .map(|signature| signature.task.unwrap_or(signature.result))
                .or_else(|| {
                    let intrinsic = self.intrinsic_name(&callee.token.text);
                    if self.numeric_builtins && intrinsic.starts_with("num.") {
                        let name = &intrinsic[4..];
                        if name == "from_bits" {
                            return Type::parse(
                                &args.first()?.token,
                                self.project.settings.pointer_bits,
                            )
                            .ok();
                        }
                        if name == "to_bits" {
                            let Type::Float(format) = self.hint(args.first()?)? else {
                                return None;
                            };
                            return Some(Type::Integer(Integer {
                                signed: false,
                                bits: format.bits(),
                                index: false,
                            }));
                        }
                        if let Some(mode) = Mode::parse(name) {
                            let target = Number::from_type(
                                Type::parse(
                                    &args.first()?.token,
                                    self.project.settings.pointer_bits,
                                )
                                .ok()?,
                            )?;
                            return Some(if mode.checked() {
                                Type::Checked(target)
                            } else {
                                target.ty()
                            });
                        }
                        if matches!(name, "is_ok" | "is_nan" | "is_inf" | "signbit") {
                            return Some(Type::Bool);
                        }
                        let ty = if name.ends_with("_shl") || name.ends_with("_shr") {
                            args.first().and_then(|arg| self.hint(arg))
                        } else {
                            args.iter().find_map(|arg| self.hint(arg))
                        }?;
                        match (name, ty) {
                            ("value_or", Type::Checked(number)) => Some(number.ty()),
                            (name, Type::Integer(integer)) if name.starts_with("checked_") => {
                                Some(Type::Checked(Number::Integer(integer)))
                            }
                            (_, ty) => Some(ty),
                        }
                    } else {
                        None
                    }
                }),
            E::Binary(left, right) => self.hint(left).or_else(|| {
                if matches!(value.token.text.as_str(), "<<" | ">>") {
                    None
                } else {
                    self.hint(right)
                }
            }),
            E::Unary(inner) => self.hint(inner),
            _ => None,
        }
    }

    fn expression_with(
        &mut self,
        value: &syntax::Expression,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let depth = self.pending_values.len();
        let loan_depth = self.temporary_loans.len();
        let checked = self.expression_inner(value, expected)?;
        let checked = self.reference_value(checked)?;
        self.pending_values.truncate(depth);
        self.temporary_loans.truncate(loan_depth);
        if let Some(loan) = self.reference_origin(&checked) {
            self.temporary_loans.push(loan);
        }
        if self.types.contains_result(checked.ty) || self.types.owns_resources(checked.ty) {
            self.pending_values.push((checked.ty, value.token.offset));
        }
        Ok(checked)
    }

    fn expression_inner(
        &mut self,
        value: &syntax::Expression,
        expected: Option<Type>,
    ) -> Result<Expression> {
        if matches!(value.kind, E::Binary(_, _)) && matches!(value.token.text.as_str(), "&&" | "||")
        {
            return self.logical_chain(value);
        }
        self.complete_expression(value);
        let offset = value.token.offset;
        if let E::Call(callee, _) = &value.kind {
            self.reject_bare_intrinsic(&callee.token)?;
        } else if matches!(value.kind, E::Name) {
            self.reject_bare_intrinsic(&value.token)?;
        }
        if let E::Call(callee, arguments) = &value.kind {
            let intrinsic = self.intrinsic_name(&callee.token.text);
            if let Some(operation) = intrinsic.strip_prefix("text.")
                && crate::aggregate::Types::builtin_generic(self.project, self.file, "text")
                && !self.intrinsic_shadowed("text", &callee.token)
            {
                return self.text_operation(operation, arguments, &callee.token);
            }

            if let Some((namespace, operation)) = intrinsic.split_once('.')
                && matches!(namespace, "atomic" | "cell")
                && crate::aggregate::Types::builtin_generic(self.project, self.file, namespace)
                && !self.intrinsic_shadowed(namespace, &callee.token)
            {
                return self.interior_operation(
                    if namespace == "atomic" {
                        crate::interior::Kind::Atomic
                    } else {
                        crate::interior::Kind::Cell
                    },
                    operation,
                    arguments,
                    &callee.token,
                );
            }
            if let Some(operation) = intrinsic.strip_prefix("cpu.")
                && crate::aggregate::Types::builtin_generic(self.project, self.file, "cpu")
                && !self.intrinsic_shadowed("cpu", &callee.token)
            {
                return self.cpu_operation(operation, arguments, &callee.token, false);
            }
            if let Some(operation) = intrinsic.strip_prefix("thread.")
                && crate::aggregate::Types::builtin_generic(self.project, self.file, "thread")
                && !self.intrinsic_shadowed("thread", &callee.token)
            {
                return self.permission(operation, arguments, &callee.token);
            }
            if let Some(operation) = intrinsic.strip_prefix("cancel.")
                && crate::aggregate::Types::builtin_generic(self.project, self.file, "cancel")
                && !self.intrinsic_shadowed("cancel", &callee.token)
            {
                return self.cancellation_operation(operation, arguments, &callee.token);
            }

            if let Some(operation) = intrinsic.strip_prefix("task.")
                && crate::aggregate::Types::builtin_generic(self.project, self.file, "task")
                && !self.intrinsic_shadowed("task", &callee.token)
            {
                return self.task_operation(operation, arguments, &callee.token, expected);
            }

            if let Some(function) = callee.token.text.strip_prefix("$closure.") {
                return self.make_closure(
                    &Token {
                        text: function.into(),
                        ..callee.token.clone()
                    },
                    arguments,
                );
            }
            if intrinsic == "closure.call" {
                return self.call_closure(arguments, &callee.token);
            }

            if let Some(interface) = callee.token.text.strip_prefix("$owner_view.") {
                return self.owned_dynamic_view(
                    &Token {
                        text: interface.into(),
                        ..callee.token.clone()
                    },
                    arguments,
                );
            }
            if let Some(operation) = intrinsic.strip_prefix("view.")
                && crate::aggregate::Types::builtin_generic(self.project, self.file, "view")
                && !self.intrinsic_shadowed("view", &callee.token)
            {
                return self.owned_view_operation(operation, arguments, &callee.token);
            }
            if let Some(interface) = callee.token.text.strip_prefix("$view.") {
                return self.dynamic_view(
                    &Token {
                        text: interface.into(),
                        ..callee.token.clone()
                    },
                    arguments,
                );
            }
            if intrinsic == "comptime.pointer_bits" || intrinsic.starts_with("comptime.input.") {
                if !arguments.is_empty() {
                    return Err(Diagnostic::new(
                        offset,
                        "comptime property expects no arguments",
                    ));
                }
                let text = if intrinsic == "comptime.pointer_bits" {
                    self.project.settings.pointer_bits.to_string()
                } else {
                    let name = &intrinsic[15..];
                    self.project.settings.inputs.get(name).ok_or_else(|| Diagnostic::new(offset, format!("undeclared comptime input '{name}'; declare it with --comptime-input NAME=FILE")))?.trim().to_owned()
                };
                return self.expression_with(
                    &syntax::Expression {
                        token: Token {
                            text,
                            ..value.token.clone()
                        },
                        kind: E::Literal,
                    },
                    expected,
                );
            }
            if intrinsic == "comptime.eval" {
                if arguments.len() != 1 {
                    return Err(Diagnostic::new(
                        offset,
                        "comptime.eval expects one expression",
                    ));
                }
                let inner = self.expression_with(&arguments[0], expected)?;
                if !matches!(inner.ty, Type::Bool | Type::Integer(_)) {
                    return Err(Diagnostic::new(
                        offset,
                        "comptime currently returns an integer or boolean",
                    ));
                }
                return Ok(Expression {
                    ty: inner.ty,
                    kind: ExpressionKind::Comptime(Box::new(inner), offset),
                });
            }
        }
        if let E::Call(callee, arguments) = &value.kind {
            let intrinsic = self.intrinsic_name(&callee.token.text);
            if let Some(name) = intrinsic.strip_prefix("arena.")
                && self.project.sources[self.file]
                    .imports
                    .get("arena")
                    .is_none_or(|module| module.starts_with("builtin:"))
            {
                return self.region_operation(true, name, arguments, &value.token);
            }
            if let Some(name) = intrinsic.strip_prefix("region.")
                && self.project.sources[self.file]
                    .imports
                    .get("region")
                    .is_none_or(|module| module.starts_with("builtin:"))
            {
                return self.region_operation(false, name, arguments, &value.token);
            }
            if let Some(name) = intrinsic.strip_prefix("mem.")
                && self.project.sources[self.file]
                    .imports
                    .get("mem")
                    .is_none_or(|module| module.starts_with("builtin:"))
            {
                return self.memory_operation(name, arguments, &value.token);
            }
            if let Some(name) = intrinsic.strip_prefix("storage.")
                && self.project.sources[self.file]
                    .imports
                    .get("storage")
                    .is_none_or(|module| module.starts_with("builtin:"))
            {
                return self.vector_operation(name, arguments, &value.token, expected);
            }
        }
        if let Some(call) = self.dynamic_call(value)? {
            return Ok(call);
        }
        if let Some(call) = self.method_call(value)? {
            return self.expression_inner(&call, expected);
        }
        if let Some(call) = self.cpp_method_call(value)? {
            return self.expression_inner(&call, expected);
        }
        if let Some(call) = self.operator_call(value)? {
            return self.expression_inner(&call, expected);
        }
        if matches!(value.kind, E::Name)
            && self
                .lookup(&Token {
                    text: value.token.text.split('.').next().unwrap().into(),
                    ..value.token.clone()
                })
                .is_none()
            && let Some((ty, tag, variant)) =
                self.types
                    .variant(self.project, self.file, &value.token, expected)?
        {
            if variant.payload.is_some() {
                return Err(Diagnostic::new(
                    offset,
                    "variant requires payload construction",
                ));
            }
            return Ok(Expression {
                ty,
                kind: ExpressionKind::Variant(tag, None),
            });
        }
        if Self::is_place(value) {
            return self.read_place(value, true);
        }
        let (ty, kind) = match &value.kind {
            E::Specialize(..) => {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "generic specialization requires a direct function call",
                ));
            }
            E::Move(inner) => return self.move_value(inner),
            E::Try(inner) => {
                if self.in_deferred {
                    return Err(Diagnostic::new(
                        offset,
                        "deferred code must handle errors locally; try cannot propagate",
                    ));
                }
                let (_, expected_error) =
                    self.types.result_parts(self.result).ok_or_else(|| {
                        Diagnostic::new(offset, "try requires a function returning Result")
                    })?;
                let inner_expected = expected
                    .map(|ty| self.types.result(ty, expected_error, &value.token))
                    .transpose()?;
                let inner = self.expression_with(inner, inner_expected)?;
                let (ty, error) = self
                    .types
                    .result_parts(inner.ty)
                    .ok_or_else(|| Diagnostic::new(offset, "try requires a Result value"))?;
                self.require(error, expected_error, value.span())?;
                // The tried Result is handled by this branch. Earlier operands
                // remain live until their enclosing call/construction executes.
                self.pending_values.pop();
                if let Some((ty, offset)) = self.pending_values.first() {
                    return Err(Diagnostic::new(
                        *offset,
                        if self.types.owns_resources(*ty) {
                            "resource temporary would be lost on propagation; finish its transfer before evaluating a later try"
                        } else {
                            "unhandled Result temporary on propagation; bind and handle it before evaluating a later try"
                        },
                    ));
                }
                let state = self.flow.clone();
                // Propagation abandons reference temporaries from the current
                // expression; the successful payload does not exist on Err.
                let temporary_loans = std::mem::take(&mut self.temporary_loans);
                let protected_loans = std::mem::take(&mut self.protected_loans);
                let cleanup = self.exit_cleanup(0, true)?;
                self.temporary_loans = temporary_loans;
                self.protected_loans = protected_loans;
                self.check_exit_obligations(0)?;
                self.flow = state;
                (
                    ty,
                    ExpressionKind::Try(
                        Box::new(inner),
                        self.result,
                        cleanup,
                        self.test_entry.then(|| {
                            let label =
                                self.project.sources[self.file].label(offset, "test failure");
                            format!("{}:{}:{}", label.path, label.line, label.column)
                        }),
                    ),
                )
            }
            E::Await(inner) => {
                return self.await_task(inner, &value.token);
            }

            E::Record(name, fields) => {
                if matches!(name.kind, crate::syntax::TypeKind::Name)
                    && let Some((ty, tag, variant)) =
                        self.types
                            .variant(self.project, self.file, &name.token, expected)?
                {
                    let payload = variant.payload.ok_or_else(|| {
                        Diagnostic::new(offset, "unit variant has no named payload")
                    })?;
                    let payload = self.record_value(payload, fields, &value.token)?;
                    return Ok(Expression {
                        ty,
                        kind: ExpressionKind::Variant(tag, Some(Box::new(payload))),
                    });
                }
                let ty = self.types.resolve(self.project, self.file, name)?;
                return self.record_value(ty, fields, &value.token);
            }
            E::Tuple(values) | E::Array(values) => {
                let tuple = matches!(value.kind, E::Tuple(_));
                let mut checked = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    let context = expected
                        .and_then(|ty| {
                            let Type::Aggregate(key) = ty else {
                                return None;
                            };
                            match self.types.get(key) {
                                crate::aggregate::Shape::Tuple(elements) if tuple => {
                                    elements.get(index).copied()
                                }
                                crate::aggregate::Shape::Array { element, .. } if !tuple => {
                                    Some(*element)
                                }
                                _ => None,
                            }
                        })
                        .or_else(|| {
                            if tuple {
                                None
                            } else {
                                checked.first().map(|(_, v): &(usize, Expression)| v.ty)
                            }
                        });
                    let item = self.expression_with(value, context)?;
                    if let Some(context) = context {
                        self.require(item.ty, context, value.span())?;
                    }
                    checked.push((index, item));
                }
                let ty = if tuple {
                    self.types
                        .tuple(checked.iter().map(|(_, v)| v.ty).collect(), &value.token)?
                } else {
                    let element = checked
                        .first()
                        .map(|(_, v)| v.ty)
                        .or_else(|| {
                            expected.and_then(|ty| {
                                self.array_element(ty, &value.token).ok().map(|(ty, _)| ty)
                            })
                        })
                        .ok_or_else(|| {
                            Diagnostic::new(
                                offset,
                                "empty array requires a contextual element type",
                            )
                        })?;
                    self.types.array(element, checked.len(), &value.token)?
                };
                (ty, ExpressionKind::Aggregate(checked))
            }
            E::Repeat(inner, count) => {
                let length = self.constant_length(count)?;
                let context = expected
                    .and_then(|ty| self.array_element(ty, &value.token).ok().map(|(ty, _)| ty));
                let inner = self.expression_with(inner, context)?;
                if length == 0 && self.types.contains_result(inner.ty) {
                    return Err(Diagnostic::new(
                        offset,
                        "zero-length repetition would discard an unhandled Result",
                    ));
                }
                let ty = self.types.array(inner.ty, length, &value.token)?;
                if self.types.noncopy(inner.ty) && length != 1 {
                    return Err(Diagnostic::new(
                        offset,
                        "resource repetition requires exactly one element; owners cannot be copied or discarded",
                    ));
                }
                (ty, ExpressionKind::Repeat(Box::new(inner), length))
            }
            E::Field(base, token) => {
                let base = self.expression(base)?;
                let (index, ty) = self.types.field(self.project, self.file, base.ty, token)?;
                if self.types.is_resource(base.ty)
                    || (0..self.types.children(base.ty).0).any(|i| {
                        i != index && self.types.owns_resources(self.types.child(base.ty, i))
                    })
                {
                    return Err(Diagnostic::new(
                        offset,
                        "field selection would discard a resource owner; bind the aggregate first",
                    ));
                }
                if (0..self.types.children(base.ty).0)
                    .any(|i| i != index && self.types.contains_result(self.types.child(base.ty, i)))
                {
                    return Err(Diagnostic::new(
                        offset,
                        "field selection would discard an unhandled Result; bind the aggregate first",
                    ));
                }
                (ty, ExpressionKind::Field(Box::new(base), index))
            }
            E::Index(base, index) => {
                let base = self.expression(base)?;
                let (ty, length) = self.array_element(base.ty, &value.token)?;
                if length > 1 && self.types.owns_resources(ty) {
                    return Err(Diagnostic::new(
                        offset,
                        "index selection would discard resource owners; bind the array first",
                    ));
                }
                if length > 1 && self.types.contains_result(ty) {
                    return Err(Diagnostic::new(
                        offset,
                        "index selection would discard an unhandled Result; bind the array first",
                    ));
                }
                let index = self.index(index, length)?;
                (
                    ty,
                    ExpressionKind::Index(Box::new(base), Box::new(index), length),
                )
            }
            E::Borrow { inner, mutable } => {
                return self.borrow_place(inner, *mutable, &value.token);
            }
            E::Deref(_) => unreachable!(),
            E::Literal => match value.token.text.as_str() {
                "true" | "false" => (Type::Bool, ExpressionKind::Bool(value.token.text == "true")),
                text if text.starts_with("b'") => (
                    Type::Integer(Integer {
                        signed: false,
                        bits: 8,
                        index: false,
                    }),
                    ExpressionKind::Integer(
                        syntax::decode_byte_character(&value.token)?.to_string(),
                    ),
                ),
                text if text.starts_with('"') || text.starts_with("b\"") => {
                    let bytes = syntax::decode_string(&value.token)?;
                    (
                        self.types.memory(if text.starts_with("b\"") {
                            crate::memory::Kind::Slice
                        } else {
                            crate::memory::Kind::Text
                        }),
                        ExpressionKind::String(bytes),
                    )
                }
                text => {
                    if matches!(expected, Some(Type::Float(_)))
                        || crate::arithmetic::float::is_literal(text)
                    {
                        let bits = match expected {
                            Some(Type::Float(bits)) => bits,
                            _ => crate::arithmetic::float::Format::F64,
                        };
                        let encoded =
                            crate::arithmetic::float::literal(text, bits).map_err(|message| {
                                Diagnostic::new(offset, message).end(value.token.end)
                            })?;
                        return Ok(Expression {
                            ty: Type::Float(bits),
                            kind: ExpressionKind::Float(encoded),
                        });
                    }
                    let ty = expected
                        .filter(|ty| matches!(ty, Type::Integer(_)))
                        .unwrap_or(Type::I32);
                    let Type::Integer(int) = ty else {
                        unreachable!()
                    };
                    (
                        ty,
                        ExpressionKind::Integer(
                            integer(text, offset, int)
                                .map_err(|error| error.end(value.token.end))?,
                        ),
                    )
                }
            },
            E::Void => (Type::Void, ExpressionKind::Void),
            E::Name => unreachable!("places checked before values"),
            E::Not(inner) => (
                Type::Bool,
                ExpressionKind::Not(Box::new(self.condition(inner)?)),
            ),
            E::Unary(inner) => {
                let inner = self.expression_with(inner, expected)?;
                if !(matches!(inner.ty, Type::Integer(_))
                    || matches!(inner.ty, Type::Float(_)) && value.token.text == "-")
                {
                    return Err(Diagnostic::new(offset, "integer operand required"));
                }
                (
                    inner.ty,
                    ExpressionKind::Unary(value.token.text.clone(), Box::new(inner)),
                )
            }
            E::Binary(left, right) => {
                let left_span = left.span();
                let right_span = right.span();
                let op = &value.token.text;
                let comparison = matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=");
                let shift = matches!(op.as_str(), "<<" | ">>");
                let context = self
                    .hint(left)
                    .or_else(|| if shift { None } else { self.hint(right) })
                    .or(if comparison { None } else { expected });
                let left = self.expression_with(left, context)?;
                let before_right = self.flow.clone();
                let right =
                    self.expression_with(right, if shift { None } else { Some(left.ty) })?;
                if matches!(op.as_str(), "&&" | "||") {
                    self.flow = before_right.merge(&self.flow);
                }
                match op.as_str() {
                    "&&" | "||" => {
                        self.require(left.ty, Type::Bool, left_span)?;
                        self.require(right.ty, Type::Bool, right_span)?;
                    }
                    "==" | "!="
                        if matches!(left.ty, Type::Bool | Type::Integer(_) | Type::Float(_)) =>
                    {
                        self.require(right.ty, left.ty, right_span).map_err(|e| {
                            e.local(
                                left_span.start,
                                "left operand establishes the comparison type",
                            )
                        })?
                    }
                    "<" | "<=" | ">" | ">=" => {
                        if !matches!(left.ty, Type::Integer(_) | Type::Float(_)) {
                            return Err(Diagnostic::new(offset, "integer operands required"));
                        }
                        self.require(right.ty, left.ty, right_span)?;
                    }
                    "==" | "!=" => {
                        return Err(Diagnostic::new(
                            offset,
                            "cannot compare void or checked-result values",
                        ));
                    }
                    _ => {
                        if matches!(left.ty, Type::Float(_))
                            && matches!(op.as_str(), "+" | "-" | "*" | "/")
                        {
                            self.require(right.ty, left.ty, right_span)?;
                        } else {
                            if !matches!(left.ty, Type::Integer(_))
                                || !matches!(right.ty, Type::Integer(_))
                            {
                                return Err(Diagnostic::new(offset, "integer operands required"));
                            }
                            if !shift {
                                self.require(right.ty, left.ty, right_span)?;
                            }
                        }
                    }
                }
                (
                    if comparison || matches!(op.as_str(), "&&" | "||") {
                        Type::Bool
                    } else {
                        left.ty
                    },
                    ExpressionKind::Binary(op.clone(), Box::new(left), Box::new(right)),
                )
            }
            E::Call(callee, arguments) => {
                let intrinsic = self.intrinsic_name(&callee.token.text);
                if !matches!(callee.kind, E::Name)
                    || self
                        .lookup(&Token {
                            text: callee.token.text.split('.').next().unwrap().into(),
                            offset: callee.token.offset,
                            end: callee.token.end,
                        })
                        .is_some()
                {
                    return Err(
                        Diagnostic::new(callee.token.offset, "expected a function name")
                            .end(callee.token.end),
                    );
                }
                if intrinsic == "test.expect"
                    && !self.project.sources[self.file].imports.contains_key("test")
                {
                    return self.test_expect(arguments, &callee.token);
                }
                if self.numeric_builtins
                    && let Some(name) = intrinsic.strip_prefix("num.")
                {
                    return self.numeric(name, arguments, expected, &callee.token);
                }
                if crate::aggregate::Types::builtin_generic(self.project, self.file, "ffi")
                    && intrinsic == "ffi.callback"
                {
                    return self.callback(arguments, &callee.token);
                }
                if crate::aggregate::Types::builtin_generic(self.project, self.file, "ownership")
                    && let Some(name) = intrinsic.strip_prefix("ownership.")
                {
                    return self.ownership_operation(name, arguments, &callee.token);
                }
                if !self.signatures.contains_key(&callee.token.text)
                    && let Some(value) = self.variant_call(&callee.token, arguments, expected)?
                {
                    return Ok(value);
                }
                let signature = self.signatures.get(&callee.token.text).ok_or_else(|| {
                    if let Some((message, file, offset, label)) =
                        self.forbidden.get(&callee.token.text)
                    {
                        Diagnostic::new(callee.token.offset, message.clone())
                            .end(callee.token.end)
                            .code("E0203")
                            .related(self.project.sources[*file].label(*offset, label))
                    } else {
                        self.unknown(
                            &callee.token,
                            "function",
                            self.signatures.keys().map(String::as_str),
                        )
                    }
                })?;
                if self.project.symbols.is_some() {
                    let target = self.project.source_token(signature.file, signature.offset);
                    self.project.record_symbol(
                        self.file,
                        &callee.token,
                        (signature.file, &target),
                        crate::analysis::SymbolKind::Function,
                        self.project.function_detail(
                            signature.file,
                            signature.offset,
                            &signature
                                .parameters
                                .iter()
                                .map(|ty| self.types.name(*ty))
                                .collect::<Vec<_>>(),
                            &self.types.name(signature.result),
                        ),
                    );
                }
                if (signature.boundary == Some(syntax::Boundary::Import) || signature.unsafe_call)
                    && self.unsafe_depth == 0
                {
                    return Err(Diagnostic::new(
                        callee.token.offset,
                        "foreign calls require an unsafe block and a reviewed C safety contract",
                    ));
                }
                if arguments.len() != signature.parameters.len() {
                    return Err(Diagnostic::new(
                        offset,
                        format!(
                            "expected {} arguments, found {}",
                            signature.parameters.len(),
                            arguments.len()
                        ),
                    )
                    .code("E0302")
                    .related(
                        self.project.sources[signature.file]
                            .label(signature.offset, "function declared here"),
                    ));
                }
                let mut checked = Vec::new();
                for (index, (argument, &ty)) in
                    arguments.iter().zip(&signature.parameters).enumerate()
                {
                    let value = self.expression_with(argument, Some(ty))?;
                    self.require(value.ty, ty, argument.span()).map_err(|e| {
                        e.related(self.project.sources[signature.file].label(
                            signature.parameter_offsets[index],
                            "parameter type declared here",
                        ))
                    })?;
                    checked.push(value);
                }
                if let Some(task) = signature.task {
                    return self.task_value(task, signature.id, checked);
                }
                (
                    signature.result,
                    ExpressionKind::Call(signature.id, checked),
                )
            }
            E::Assign(target, value) => {
                if matches!(target.kind, E::Name)
                    && target.token.text == "_"
                    && self.lookup(&target.token).is_none()
                {
                    let value = self.expression(value)?;
                    if self.types.owns_resources(value.ty) {
                        return Err(Diagnostic::new(
                            offset,
                            "cannot discard a resource owner; release, transfer, or explicitly leak it",
                        ));
                    }
                    return Ok(Expression {
                        ty: Type::Void,
                        kind: ExpressionKind::Discard(Box::new(value)),
                    });
                }
                let target_place = self.place(target)?;
                if target_place.borrowed.is_some() {
                    return self.assign_borrowed(target_place, value, &target.token);
                }
                let origins = self.place_origins(&target_place);
                let through_binding = target_place
                    .borrowed
                    .is_some()
                    .then_some(target_place.binding.id);
                self.check_access(&origins, None, borrow::Access::Write, offset)?;
                self.record_loop_access(&origins, borrow::Access::Write, through_binding, offset);
                let Place {
                    expression: place,
                    binding,
                    path,
                    dynamic,
                    ..
                } = target_place;
                if !binding.mutable
                    && (self.static_index(binding.id).is_some()
                        || dynamic
                        || self.flow.overlaps(binding.id, &path)
                        || self
                            .loops
                            .last()
                            .is_some_and(|frame| binding.id < frame.locals))
                {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot assign to a const binding or parameter",
                    ).code("E0302").local(binding.offset, "immutable binding declared here").note("If this value is intended to change, declare a mutable local with var; parameters cannot be reassigned."));
                }
                if !path.is_empty() || dynamic {
                    self.check_moved(binding, &path, offset)?;
                }
                let protected_depth = self.protected_loans.len();
                if !path.is_empty() || dynamic {
                    let protected_loan = self.new_loan(origins.clone(), false, Default::default());
                    self.protected_loans.push(protected_loan);
                }
                let checked = self.expression_with(value, Some(place.ty));
                self.protected_loans.truncate(protected_depth);
                let checked = checked?;
                self.require(checked.ty, place.ty, value.span())
                    .map_err(|e| e.local(binding.type_offset, "binding type established here"))?;
                if !path.is_empty() || dynamic {
                    self.check_moved(binding, &path, offset)?;
                }
                self.check_access(&origins, None, borrow::Access::Write, offset)?;
                self.record_loop_access(&origins, borrow::Access::Write, through_binding, offset);
                if self.types.carries_borrow(checked.ty) {
                    if dynamic {
                        return Err(Diagnostic::new(
                            offset,
                            "assigning borrowed values through dynamic indexing is not supported",
                        ));
                    }
                    let loan = self
                        .reference_origin(&checked)
                        .expect("reassigned borrow origin");
                    if path.is_empty()
                        && let Some(declared) = self.binding_lifetimes.get(&binding.id).cloned()
                    {
                        self.check_local_lifetime(&declared, &checked)?;
                    }
                    let combined = if path.is_empty() {
                        loan
                    } else if let Some(existing) = self.borrowed.get(&binding.id).cloned() {
                        self.combine_loans(
                            vec![existing, loan],
                            self.types.exclusive_reference(binding.ty),
                        )
                    } else {
                        loan
                    };
                    self.borrowed.insert(binding.id, combined);
                    self.active_bindings.insert(binding.id);
                }
                if self
                    .flow
                    .has_result(binding.id, &path, binding.ty, self.types)
                {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot overwrite an unhandled Result",
                    )
                    .local(binding.offset, "Result binding declared here"));
                }
                if self
                    .flow
                    .has_owner(binding.id, &path, binding.ty, self.types)
                {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot overwrite an unreleased resource owner",
                    )
                    .local(binding.offset, "owner declared here"));
                }
                if dynamic && self.types.owns_resources(place.ty) {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "resource assignment requires a statically known field or index",
                    ));
                }
                if !dynamic {
                    self.flow
                        .initialize(binding.id, &path, binding.ty, self.types);
                } else if self.types.contains_result(place.ty) {
                    self.flow
                        .store_result(binding.id, &path, binding.ty, self.types);
                }
                (
                    Type::Void,
                    ExpressionKind::Assign(Box::new(place), Box::new(checked)),
                )
            }
        };
        Ok(Expression { ty, kind })
    }

    fn logical_chain(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let operator = value.token.text.as_str();
        let mut tail = value;
        let mut right_operands = Vec::new();
        while let E::Binary(left, right) = &tail.kind {
            if tail.token.text != operator {
                break;
            }
            right_operands.push(right.as_ref());
            tail = left;
        }
        let mut checked = self.condition(tail)?;
        for right in right_operands.into_iter().rev() {
            let before_right = self.flow.clone();
            let next = self.condition(right)?;
            self.flow = before_right.merge(&self.flow);
            checked = Expression {
                ty: Type::Bool,
                kind: ExpressionKind::Binary(operator.into(), Box::new(checked), Box::new(next)),
            };
        }
        Ok(checked)
    }

    fn numeric(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        expected: Option<Type>,
        token: &Token,
    ) -> Result<Expression> {
        let invalid = |message: &str| {
            Diagnostic::new(token.offset, message)
                .end(token.end)
                .code("E0302")
        };
        if name == "to_bits" {
            if args.len() != 1 {
                return Err(invalid("to_bits expects one floating value"));
            }
            let value = self.expression(&args[0])?;
            let Type::Float(format) = value.ty else {
                return Err(invalid("to_bits requires f32 or f64"));
            };
            return Ok(Expression {
                ty: Type::Integer(Integer {
                    signed: false,
                    bits: format.bits(),
                    index: false,
                }),
                kind: ExpressionKind::Numeric(name.into(), vec![value]),
            });
        }
        if name == "from_bits" {
            if args.len() != 2 || !matches!(args[0].kind, E::Name) {
                return Err(invalid(
                    "from_bits expects f32 or f64 and its unsigned bits",
                ));
            }
            let Type::Float(format) =
                Type::parse(&args[0].token, self.project.settings.pointer_bits)?
            else {
                return Err(invalid("from_bits destination must be f32 or f64"));
            };
            let bits = Type::Integer(Integer {
                signed: false,
                bits: format.bits(),
                index: false,
            });
            let value = self.expression_with(&args[1], Some(bits))?;
            self.require(value.ty, bits, args[1].span())?;
            return Ok(Expression {
                ty: Type::Float(format),
                kind: ExpressionKind::Numeric(name.into(), vec![value]),
            });
        }
        if let Some(mut mode) = Mode::parse(name) {
            let arity = if name == "round" { 3 } else { 2 };
            if args.len() != arity {
                return Err(invalid(
                    "conversion expects a destination type, a value, and an explicit mode for round",
                ));
            }
            if !matches!(args[0].kind, E::Name) {
                return Err(invalid("conversion destination must be a numeric type"));
            }
            let target = Number::from_type(Type::parse(
                &args[0].token,
                self.project.settings.pointer_bits,
            )?)
            .ok_or_else(|| invalid("numeric conversion destination required"))?;
            if name == "round" {
                if !matches!(args[2].kind, E::Name) {
                    return Err(invalid("explicit rounding mode required"));
                }
                self.reject_bare_intrinsic(&args[2].token)?;
                mode = Mode::Round(
                    Rounding::parse(&self.intrinsic_name(&args[2].token.text))
                        .ok_or_else(|| invalid("unknown rounding mode"))?,
                );
            }
            if let Some(spelling) = literal_spelling(&args[1]) {
                let (value, error) = crate::arithmetic::number_literal::convert(
                    &spelling, target, mode,
                )
                .map_err(|message| {
                    Diagnostic::new(args[1].token.offset, message).end(args[1].token.end)
                })?;
                return Ok(Expression {
                    ty: if mode.checked() {
                        Type::Checked(target)
                    } else {
                        target.ty()
                    },
                    kind: ExpressionKind::ConvertedLiteral(mode, Box::new(value), error),
                });
            }
            let value = self.expression(&args[1])?;
            let source = Number::from_type(value.ty)
                .ok_or_else(|| invalid("numeric conversion source required"))?;
            if mode == Mode::Truncate
                && (!matches!(source, Number::Integer(_)) || !matches!(target, Number::Integer(_)))
            {
                return Err(invalid("truncate requires integer source and destination"));
            }
            return Ok(Expression {
                ty: if mode.checked() {
                    Type::Checked(target)
                } else {
                    target.ty()
                },
                kind: ExpressionKind::Convert(mode, target, Box::new(value)),
            });
        }
        if matches!(name, "fma" | "is_nan" | "is_inf" | "signbit") {
            let arity = if name == "fma" { 3 } else { 1 };
            if args.len() != arity {
                return Err(invalid(&format!(
                    "expected {arity} arguments, found {}",
                    args.len()
                )));
            }
            let context = args
                .iter()
                .find_map(|arg| self.hint(arg))
                .or(expected.filter(|ty| matches!(ty, Type::Float(_))))
                .unwrap_or(Type::Float(crate::arithmetic::float::Format::F64));
            let Type::Float(_) = context else {
                return Err(invalid("floating operands required"));
            };
            let mut checked = Vec::new();
            for arg in args {
                let value = self.expression_with(arg, Some(context))?;
                self.require(value.ty, context, arg.span())?;
                checked.push(value);
            }
            return Ok(Expression {
                ty: if name == "fma" { context } else { Type::Bool },
                kind: ExpressionKind::Numeric(name.into(), checked),
            });
        }
        let arity = if name == "is_ok" || name.ends_with("_neg") {
            1
        } else {
            2
        };
        let operation = name.split_once('_');
        if !matches!(name, "is_ok" | "value_or")
            && !operation.is_some_and(|(mode, op)| {
                matches!(mode, "checked" | "wrapping" | "saturating")
                    && matches!(
                        op,
                        "add" | "sub" | "mul" | "div" | "rem" | "neg" | "shl" | "shr"
                    )
            })
        {
            return Err(invalid("unknown numeric primitive"));
        }
        if args.len() != arity {
            return Err(invalid(&format!(
                "expected {arity} arguments, found {}",
                args.len()
            )));
        }
        if matches!(name, "is_ok" | "value_or") {
            let context = if name == "value_or" {
                self.hint(&args[1])
                    .or(expected)
                    .and_then(Number::from_type)
                    .map(Type::Checked)
            } else {
                None
            };
            let value = self.expression_with(&args[0], context)?;
            let Type::Checked(number) = value.ty else {
                return Err(invalid("expected a checked numeric result"));
            };
            let mut checked = vec![value];
            let ty = if name == "is_ok" {
                Type::Bool
            } else {
                let fallback = self.expression_with(&args[1], Some(number.ty()))?;
                self.require(fallback.ty, number.ty(), args[1].span())?;
                checked.push(fallback);
                number.ty()
            };
            return Ok(Expression {
                ty,
                kind: ExpressionKind::Numeric(name.into(), checked),
            });
        }
        let shift = name.ends_with("_shl") || name.ends_with("_shr");
        let context = self
            .hint(&args[0])
            .or_else(|| {
                if shift {
                    None
                } else {
                    args.get(1).and_then(|arg| self.hint(arg))
                }
            })
            .or(expected.map(|ty| match ty {
                Type::Checked(number) => number.ty(),
                ty => ty,
            }));
        let first = self.expression_with(&args[0], context)?;
        let Type::Integer(integer) = first.ty else {
            return Err(invalid("integer operands required"));
        };
        let mut checked = vec![first];
        if let Some(arg) = args.get(1) {
            let second = self.expression_with(
                arg,
                if shift {
                    None
                } else {
                    Some(Type::Integer(integer))
                },
            )?;
            if !matches!(second.ty, Type::Integer(_)) {
                return Err(invalid("integer operands required"));
            }
            if !shift {
                self.require(second.ty, Type::Integer(integer), arg.span())?;
            }
            checked.push(second);
        }
        Ok(Expression {
            ty: if name.starts_with("checked_") {
                Type::Checked(Number::Integer(integer))
            } else {
                Type::Integer(integer)
            },
            kind: ExpressionKind::Numeric(name.into(), checked),
        })
    }
}

fn literal_spelling(value: &syntax::Expression) -> Option<String> {
    match &value.kind {
        E::Literal if value.token.text.starts_with(|c: char| c.is_ascii_digit()) => {
            Some(value.token.text.clone())
        }
        E::Unary(inner) if value.token.text == "-" => {
            let spelling = literal_spelling(inner)?;
            Some(
                spelling
                    .strip_prefix('-')
                    .map_or_else(|| format!("-{spelling}"), str::to_owned),
            )
        }
        _ => None,
    }
}

fn edit_distance(left: &str, right: &str) -> usize {
    let mut row: Vec<_> = (0..=right.len()).collect();
    for (i, a) in left.bytes().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, b) in right.bytes().enumerate() {
            let old = row[j + 1];
            row[j + 1] = (previous + usize::from(a != b))
                .min(row[j] + 1)
                .min(old + 1);
            previous = old;
        }
    }
    row[right.len()]
}

pub(crate) fn integer(text: &str, offset: usize, ty: Integer) -> Result<String> {
    let (negative, digits) = text
        .strip_prefix('-')
        .map_or((false, text), |digits| (true, digits));
    let (radix, digits) = if let Some(digits) = digits.strip_prefix("0x") {
        (16, digits)
    } else if let Some(digits) = digits.strip_prefix("0o") {
        (8, digits)
    } else if let Some(digits) = digits.strip_prefix("0b") {
        (2, digits)
    } else {
        (10, digits)
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c == '_' || c.is_digit(radix))
    {
        return Err(Diagnostic::new(offset, "malformed integer literal"));
    }
    let outside = || {
        Diagnostic::new(
            offset,
            format!("integer literal is outside {} range", ty.name()),
        )
    };
    let magnitude = u128::from_str_radix(&digits.replace('_', ""), radix).map_err(|_| outside())?;
    let limit = if negative && ty.signed {
        1_u128 << (ty.bits - 1)
    } else {
        ty.max()
    };
    if magnitude > limit || (negative && !ty.signed && magnitude != 0) {
        return Err(outside());
    }
    Ok(if negative && magnitude != 0 {
        format!("-{magnitude}")
    } else {
        magnitude.to_string()
    })
}

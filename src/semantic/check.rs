use crate::arithmetic::convert::{Mode, Number, Rounding};
use crate::arithmetic::integer::Integer;
use crate::project::{Project, symbol};
use crate::syntax::Visibility;
use std::collections::{BTreeMap, HashMap, HashSet};

mod borrow;
mod borrow_scopes;
mod calls;
mod cancellation;
mod cleanup;
mod closures;
mod completion;
mod comptime_values;
mod contracts;
mod cpu;
mod declarations;
mod deferred_specializations;
mod dynamic;
mod expression_hints;
mod expressions;
mod flow;
mod host_os;
mod incremental;
mod interior;
mod interop;
mod ir;
mod lifetimes;
mod liveness;
mod loop_payloads;
mod map;
mod memory;
mod methods;
mod net;
mod ownership;
mod permissions;
mod places;
mod region;
mod region_owners;
mod statements;
mod statics;
mod sync;
mod tasks;
mod text;
mod vector;

use crate::syntax::{self, Diagnostic, ExpressionKind as E, Result, Statement as S, Token};

pub use contracts::{Contract, ContractExpression, ContractKind};
pub(crate) use declarations::ResolvedSignature;
use declarations::{Signature, check_expanded_collect};
pub(crate) use incremental::SemanticState;
#[cfg(feature = "host")]
pub(crate) use incremental::references_function;
#[cfg(feature = "host")]
pub(crate) use incremental::{ContractFingerprint, UnitState, edge_list_digest, shape_children};
pub use ir::*;
#[cfg(feature = "host")]
pub(crate) use memory::MEM_OPERATIONS;
pub(crate) use places::integer;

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

#[derive(Clone)]
struct Loop {
    id: usize,
    label: Option<String>,
    targeted: bool,
    accepts_control: bool,
    live: liveness::LoopNames,
    locals: usize,
    cleanup_depth: usize,
    scope_depth: usize,
    pending_depth: usize,
    entry: flow::State,
    breaks: Vec<flow::State>,
    before_borrowed: HashMap<usize, borrow::Loan>,
    break_borrowed: Vec<HashMap<usize, borrow::Loan>>,
    continue_borrowed: Vec<HashMap<usize, borrow::Loan>>,
    accesses: Vec<borrow::LoopAccess>,
    returned_loans: Vec<(borrow::Loan, usize)>,
    payload_sources: BTreeMap<usize, Vec<loop_payloads::PayloadSource>>,
}

pub(crate) type AbstractComptimeParams = HashMap<(usize, String), HashSet<String>>;

#[cfg(feature = "host")]
pub(crate) type CallTargets = BTreeMap<(usize, usize), std::collections::BTreeSet<(usize, usize)>>;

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
    abstract_validation: bool,
    abstract_comptime_locals: HashSet<usize>,
    function_constants: &'a [comptime_values::AssociatedConstantValue],
    next_local: usize,
    result: Type,
    result_offset: usize,
    loops: Vec<Loop>,
    loop_boundary: usize,
    next_loop_id: usize,
    dispatch_depth: usize,
    numeric_builtins: bool,
    test_entry: bool,
    types: &'a mut crate::aggregate::Types,
    file: usize,
    flow: flow::State,
    borrowed: HashMap<usize, borrow::Loan>,
    loans: HashMap<usize, borrow::Loan>,
    variant_loans: HashMap<usize, Vec<Vec<Option<borrow::Loan>>>>,
    field_loans: HashMap<usize, Vec<Option<borrow::Loan>>>,
    joined_loans: HashMap<usize, Vec<borrow::Loan>>,
    derived_loans: HashMap<usize, Vec<borrow::Loan>>,
    next_loan: usize,
    active_bindings: std::collections::BTreeSet<usize>,
    live_names: liveness::Names,
    pinned_bindings: std::collections::BTreeSet<usize>,
    temporary_loans: Vec<borrow::Loan>,
    protected_loans: Vec<borrow::Loan>,
    cleanups: Vec<Vec<cleanup::Deferred>>,
    deferred_referent_loans: HashMap<usize, (borrow::Loan, Option<Type>)>,
    in_deferred: bool,
    validating_deferred: bool,
    deferred_binding_start: Option<usize>,
    deferred_loan_start: Option<usize>,
    pending_values: Vec<(Type, usize)>,
    checking_unreachable: bool,
    folded_verification_barriers: Vec<Statement>,
    unsafe_depth: usize,
    deferred_moves: Vec<ownership::Move>,
    lifetimes: lifetimes::Contract,
    binding_lifetimes: HashMap<usize, syntax::TypeExpr>,
}

pub fn check(project: &Project) -> std::result::Result<Program, crate::diagnostics::Failure> {
    crate::metrics::count("checker_invocations", 1);
    analyze(project, None)
}

pub(crate) fn check_incremental(
    project: &Project,
    previous: Option<SemanticState>,
) -> std::result::Result<(Program, SemanticState), crate::diagnostics::Failure> {
    crate::metrics::count("checker_invocations", 1);
    analyze_incremental(project, previous, None, true)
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
            None,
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

pub(crate) fn check_generic_templates(
    project: &Project,
    types: crate::aggregate::Types,
    abstract_comptime_params: &AbstractComptimeParams,
) -> std::result::Result<Program, crate::diagnostics::Failure> {
    check_expanded_collect(
        project,
        types,
        None,
        None,
        false,
        Some(abstract_comptime_params),
    )
    .map(|(program, _)| program)
}

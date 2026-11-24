//! Persistent function-body reuse after reflection and generic expansion.
//!
//! The complete checked program remains the authority for an unchanged source
//! graph. This snapshot is only a restart-safe input to checking after a source
//! edit. Its contract fingerprint covers the global declaration/type
//! environment; function bodies have separate inputs and verified dependency
//! edges. Any uncertainty rejects the snapshot and performs the ordinary full
//! check.

use super::{Expression, ExpressionKind as E, Function, Program, Signature, Statement as S, Type};
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SemanticState {
    pub(crate) contract_fingerprint: String,
    generic_validation_fingerprint: String,
    generic_validation_digest: String,
    generic_bindings: Vec<((usize, usize), super::DispatchBinding)>,
    pub(crate) raw_program: Program,
    edge_digest: String,
    units: Vec<UnitState>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnitState {
    identity: String,
    body_input: String,
    safety_fingerprint: String,
    dependencies: Vec<Edge>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edge {
    target: String,
    kind: EdgeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum EdgeKind {
    Call,
    Comptime,
    AsyncContract,
}

impl SemanticState {
    pub(crate) fn new(
        contract_fingerprint: String,
        generic_validation_fingerprint: String,
        validation_bindings: &HashMap<(usize, usize), super::DispatchBinding>,
        raw_program: Program,
        project: &Project,
        final_program: &Program,
    ) -> Self {
        let declarations: Vec<_> = project
            .sources
            .iter()
            .flat_map(|source| source.unit.functions.iter())
            .collect();
        let units = raw_program
            .functions
            .iter()
            .enumerate()
            .map(|(id, function)| UnitState {
                identity: function.symbol.clone(),
                body_input: declarations
                    .get(id)
                    .map_or_else(String::new, |declaration| body_input(declaration)),
                safety_fingerprint: digest(&(
                    final_program.functions[id].portable,
                    final_program.functions[id].inline,
                    final_program.functions[id].transfer,
                    final_program.functions[id].task,
                    final_program.functions[id].parameters.clone(),
                    final_program.functions[id].result,
                )),
                dependencies: dependencies(&raw_program, function),
            })
            .collect::<Vec<_>>();
        let edge_digest = digest(
            &units
                .iter()
                .map(|unit| (&unit.identity, &unit.dependencies))
                .collect::<Vec<_>>(),
        );
        let mut generic_bindings: Vec<_> = validation_bindings
            .iter()
            .map(|(key, value)| (*key, value.clone()))
            .collect();
        generic_bindings.sort_by_key(|(key, _)| *key);
        let generic_validation_digest =
            digest(&(&generic_validation_fingerprint, &generic_bindings));
        Self {
            contract_fingerprint,
            generic_validation_fingerprint,
            generic_validation_digest,
            generic_bindings,
            raw_program,
            edge_digest,
            units,
        }
    }

    pub(crate) fn generic_bindings(
        &self,
        fingerprint: &str,
    ) -> Option<HashMap<(usize, usize), super::DispatchBinding>> {
        (self.generic_validation_fingerprint == fingerprint
            && self.generic_validation_digest
                == digest(&(&self.generic_validation_fingerprint, &self.generic_bindings)))
        .then(|| self.generic_bindings.iter().cloned().collect())
    }

    fn valid_for(&self, project: &Project, expected: &[String]) -> bool {
        if self.contract_fingerprint.is_empty()
            || self.units.len() != self.raw_program.functions.len()
            || self.units.len() != expected.len()
            || self.raw_program.functions.len() > u32::MAX as usize
        {
            return false;
        }
        let identities: HashSet<_> = self
            .raw_program
            .functions
            .iter()
            .map(|function| function.symbol.as_str())
            .collect();
        if identities.len() != self.units.len() {
            return false;
        }
        if self.edge_digest
            != digest(
                &self
                    .units
                    .iter()
                    .map(|unit| (&unit.identity, &unit.dependencies))
                    .collect::<Vec<_>>(),
            )
        {
            return false;
        }
        let permissions = crate::permissions::infer(&self.raw_program);
        self.units.iter().enumerate().all(|(id, unit)| {
            let function = &self.raw_program.functions[id];
            function.file < project.sources.len()
                && unit.identity == function.symbol
                && unit.identity == expected[id]
                && unit.safety_fingerprint
                    == digest(&(
                        function.portable,
                        function.inline,
                        permissions[id],
                        function.task,
                        function.parameters.clone(),
                        function.result,
                    ))
                && unit.dependencies == dependencies(&self.raw_program, function)
                && unit
                    .dependencies
                    .iter()
                    .all(|edge| identities.contains(edge.target.as_str()))
        })
    }
}

pub(super) struct Plan {
    previous_types: Option<crate::aggregate::Types>,
    reused: Vec<Option<Function>>,
    affected: BTreeSet<usize>,
}

impl Plan {
    pub(super) fn new(
        previous: Option<SemanticState>,
        project: &Project,
        contract: &str,
        declarations: &[(usize, &crate::syntax::Function)],
    ) -> Self {
        let expected: Vec<_> = declarations
            .iter()
            .map(|(file, function)| symbol(project, *file, function))
            .collect();
        let Some(previous) = previous else {
            crate::metrics::count("semantic_snapshot_missing", 1);
            return Self {
                previous_types: None,
                reused: Vec::new(),
                affected: BTreeSet::new(),
            };
        };
        if previous.contract_fingerprint != contract {
            crate::metrics::count("semantic_contract_misses", 1);
            return Self {
                previous_types: None,
                reused: Vec::new(),
                affected: BTreeSet::new(),
            };
        }
        if !previous.valid_for(project, &expected) {
            crate::metrics::count("semantic_snapshot_invalid", 1);
            return Self {
                previous_types: None,
                reused: Vec::new(),
                affected: BTreeSet::new(),
            };
        }
        let mut affected: BTreeSet<_> = declarations
            .iter()
            .enumerate()
            .filter(|(id, (_, function))| previous.units[*id].body_input != body_input(function))
            .map(|(id, _)| id)
            .collect();

        // Async bodies publish caller-owned frame and inferred transfer
        // contracts, so conservatively check the complete program.
        if affected.iter().any(|id| {
            previous.raw_program.functions[*id].task.is_some() || declarations[*id].1.asynchronous
        }) {
            affected.extend(0..declarations.len());
        } else {
            // A comptime root observes every callee body reachable from a call
            // inside its comptime expression. Recheck that root when any such
            // body changes; ordinary runtime calls intentionally remain private
            // implementation boundaries.
            let changed = affected.clone();
            for root in 0..previous.units.len() {
                if reaches_changed_comptime(&previous, root, &changed) {
                    affected.insert(root);
                }
            }
        }
        let previous_types = Some(previous.raw_program.types);
        let reused = previous
            .raw_program
            .functions
            .into_iter()
            .map(Some)
            .collect();
        Self {
            previous_types,
            reused,
            affected,
        }
    }

    pub(super) fn merge_types(&self, current: &mut crate::aggregate::Types) {
        if let Some(previous) = &self.previous_types {
            merge_types(current, previous);
        }
    }

    pub(super) fn take_reused(&mut self, id: usize) -> Option<Function> {
        if self.affected.contains(&id) {
            None
        } else {
            self.reused.get_mut(id).and_then(Option::take)
        }
    }
}

fn reaches_changed_comptime(state: &SemanticState, root: usize, changed: &BTreeSet<usize>) -> bool {
    let ids: HashMap<_, _> = state
        .units
        .iter()
        .enumerate()
        .map(|(id, unit)| (unit.identity.as_str(), id))
        .collect();
    let initial: Vec<_> = state.units[root]
        .dependencies
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Comptime)
        .filter_map(|edge| ids.get(edge.target.as_str()).copied())
        .collect();
    if initial.is_empty() {
        return false;
    }
    let mut pending = initial;
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if changed.contains(&id) {
            return true;
        }
        if !visited.insert(id) {
            continue;
        }
        pending.extend(
            state.units[id]
                .dependencies
                .iter()
                .filter_map(|edge| ids.get(edge.target.as_str()).copied()),
        );
    }
    false
}

pub(super) fn merge_types(
    current: &mut crate::aggregate::Types,
    previous: &crate::aggregate::Types,
) {
    let mut present: BTreeSet<_> = current
        .definitions
        .iter()
        .map(|definition| definition.key)
        .collect();
    for definition in &previous.definitions {
        if present.insert(definition.key) {
            current.definitions.push(definition.clone());
        }
    }
}

pub(super) fn contract_fingerprint(
    project: &Project,
    types: &crate::aggregate::Types,
    statics: &[crate::statics::Static],
    declarations: &[(usize, &crate::syntax::Function)],
    signatures: &[Signature],
) -> String {
    #[derive(Serialize)]
    struct SourceContract<'a> {
        logical: &'a str,
        module: &'a str,
        imports: &'a std::collections::BTreeMap<String, String>,
        // These declarations influence lookup, visibility, layout, generated
        // code and specialization even when their resolved representation is
        // otherwise identical. Keep them in the global contract so a cached
        // body cannot bypass (for example) a public-to-module type change.
        statics: &'a [crate::syntax::Static],
        constants: &'a [crate::syntax::Constant],
        runtime_implementations: &'a [crate::syntax::RuntimeImplementation],
        records: &'a [crate::syntax::Record],
        enumerations: &'a [crate::syntax::Enumeration],
        interfaces: Vec<InterfaceContract<'a>>,
        implementations: Vec<ImplementationContract<'a>>,
        methods: &'a [crate::syntax::Method],
        schemas: &'a [crate::syntax::Generator],
        generated_records: &'a [crate::syntax::Generator],
    }
    #[derive(Serialize)]
    struct DeclaredFunctionContract<'a> {
        asynchronous: bool,
        portable: bool,
        inline: bool,
        boundary: Option<crate::syntax::Boundary>,
        link_name: &'a Option<String>,
        unsafe_call: bool,
        name: &'a crate::syntax::Token,
        visibility: crate::syntax::Visibility,
        parameters: &'a [(crate::syntax::Token, crate::syntax::TypeExpr)],
        result: &'a crate::syntax::TypeExpr,
        lifetimes: &'a [crate::syntax::Token],
        outlives: &'a [(crate::syntax::Token, crate::syntax::Token)],
        generics: &'a [crate::syntax::GenericParameter],
        signature_only: bool,
    }
    #[derive(Serialize)]
    struct InterfaceContract<'a> {
        name: &'a crate::syntax::Token,
        visibility: crate::syntax::Visibility,
        methods: Vec<DeclaredFunctionContract<'a>>,
        types: &'a [crate::syntax::AssociatedType],
        constants: &'a [crate::syntax::AssociatedConstant],
    }
    #[derive(Serialize)]
    struct ImplementationContract<'a> {
        interface: &'a Option<crate::syntax::Token>,
        ty: &'a crate::syntax::TypeExpr,
        methods: Vec<DeclaredFunctionContract<'a>>,
        types: &'a [crate::syntax::AssociatedType],
        constants: &'a [crate::syntax::AssociatedConstant],
    }
    fn declared(function: &crate::syntax::Function) -> DeclaredFunctionContract<'_> {
        DeclaredFunctionContract {
            asynchronous: function.asynchronous,
            portable: function.portable,
            inline: function.inline,
            boundary: function.boundary,
            link_name: &function.link_name,
            unsafe_call: function.unsafe_call,
            name: &function.name,
            visibility: function.visibility,
            parameters: &function.parameters,
            result: &function.result,
            lifetimes: &function.lifetimes,
            outlives: &function.outlives,
            generics: &function.generics,
            signature_only: function.signature_only,
        }
    }
    #[derive(Serialize)]
    struct MethodContract<'a> {
        interface: Option<usize>,
        receiver: Type,
        name: &'a str,
        target: &'a (usize, String),
        qualification: &'a str,
        binding: &'a Option<String>,
        operator: &'a Option<String>,
        has_receiver: bool,
    }
    #[derive(Serialize)]
    struct FunctionContract<'a> {
        identity: String,
        file: usize,
        visibility: crate::syntax::Visibility,
        portable: bool,
        inline: bool,
        task: Option<Type>,
        boundary: Option<crate::syntax::Boundary>,
        unsafe_call: bool,
        parameters: &'a [Type],
        result: Type,
        lifetimes: &'a super::lifetimes::Contract,
        methods: Vec<MethodContract<'a>>,
    }
    #[derive(Serialize)]
    struct Contract<'a> {
        schema: &'static str,
        entry: &'a str,
        kind: crate::config::ArtifactKind,
        settings: &'a crate::comptime::config::Settings,
        sources: Vec<SourceContract<'a>>,
        types: &'a crate::aggregate::Types,
        statics: &'a [crate::statics::Static],
        functions: Vec<FunctionContract<'a>>,
    }
    let sources = project
        .sources
        .iter()
        .map(|source| SourceContract {
            logical: &source.logical,
            module: &source.module,
            imports: &source.imports,
            statics: &source.unit.statics,
            constants: &source.unit.constants,
            runtime_implementations: &source.unit.runtime_implementations,
            records: &source.unit.records,
            enumerations: &source.unit.enumerations,
            interfaces: source
                .unit
                .interfaces
                .iter()
                .map(|interface| InterfaceContract {
                    name: &interface.name,
                    visibility: interface.visibility,
                    methods: interface.methods.iter().map(declared).collect(),
                    types: &interface.types,
                    constants: &interface.constants,
                })
                .collect(),
            implementations: source
                .unit
                .implementations
                .iter()
                .map(|implementation| ImplementationContract {
                    interface: &implementation.interface,
                    ty: &implementation.ty,
                    methods: implementation.methods.iter().map(declared).collect(),
                    types: &implementation.types,
                    constants: &implementation.constants,
                })
                .collect(),
            methods: &source.unit.methods,
            schemas: &source.unit.schemas,
            generated_records: &source.unit.generated_records,
        })
        .collect();
    let functions = declarations
        .iter()
        .zip(signatures)
        .map(|(&(file, function), signature)| FunctionContract {
            identity: symbol(project, file, function),
            file,
            visibility: function.visibility,
            portable: function.portable,
            inline: function.inline,
            task: signature.task,
            boundary: signature.boundary,
            unsafe_call: signature.unsafe_call,
            parameters: &signature.parameters,
            result: signature.result,
            lifetimes: &signature.lifetimes,
            methods: function
                .methods
                .iter()
                .map(|method| MethodContract {
                    interface: method.interface,
                    receiver: method.receiver,
                    name: &method.name,
                    target: &method.target,
                    qualification: &method.qualification,
                    binding: &method.binding,
                    operator: &method.operator,
                    has_receiver: method.has_receiver,
                })
                .collect(),
        })
        .collect();
    contract_digest(&Contract {
        schema: "zeo-semantic-contract-v3",
        entry: &project.entry,
        kind: project.kind,
        settings: &project.settings,
        sources,
        types,
        statics,
        functions,
    })
}

fn contract_digest(value: &impl Serialize) -> String {
    let mut value =
        serde_json::to_value(value).expect("semantic contract inputs have infallible encodings");
    strip_locations(&mut value);
    digest(&value)
}

fn strip_locations(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(values) => {
            for value in values {
                strip_locations(value);
            }
        }
        serde_json::Value::Object(fields) => {
            // Source coordinates affect diagnostic reuse, not the semantic
            // environment. Body inputs retain them so shifted declarations
            // are still rechecked before any cached diagnostics are exposed.
            fields.remove("offset");
            fields.remove("end");
            for value in fields.values_mut() {
                strip_locations(value);
            }
        }
        _ => {}
    }
}

fn symbol(project: &Project, file: usize, function: &crate::syntax::Function) -> String {
    if function.boundary.is_some() {
        return function
            .link_name
            .clone()
            .unwrap_or_else(|| function.name.text.clone());
    }
    let source = &project.sources[file];
    let identity = if function.visibility == crate::syntax::Visibility::Private {
        &source.logical
    } else {
        &source.module
    };
    crate::project::symbol(&format!("{identity}\0{}", function.name.text))
}

fn digest(value: &impl Serialize) -> String {
    crate::fingerprint::bytes(
        &serde_json::to_vec(value).expect("semantic cache inputs have infallible encodings"),
    )
}

fn body_input(function: &crate::syntax::Function) -> String {
    // Token locations are intentionally part of this input. They keep cached
    // diagnostics tied to the current source; a same-length body edit remains
    // declaration-local, while an edit that shifts later declarations
    // conservatively rechecks those declarations too.
    digest(function)
}

fn dependencies(program: &Program, function: &Function) -> Vec<Edge> {
    let mut found = BTreeSet::new();
    statements(&function.body, false, &mut |id, kind| {
        if let Some(target) = program.functions.get(id) {
            found.insert(Edge {
                target: target.symbol.clone(),
                kind,
            });
        }
    });
    found.into_iter().collect()
}

fn statements(body: &[S], comptime: bool, visit: &mut impl FnMut(usize, EdgeKind)) {
    for statement in body {
        match statement {
            S::Local(_, value) | S::Expression(value) => expression(value, comptime, visit),
            S::Uninitialized(_, _) | S::Break(_) | S::Continue(_) => {}
            S::Return { value, cleanup, .. } => {
                if let Some(value) = value {
                    expression(value, comptime, visit);
                }
                statements(&cleanup.normal, comptime, visit);
                statements(&cleanup.error, comptime, visit);
            }
            S::If(value, yes, no) => {
                expression(value, comptime, visit);
                statements(yes, comptime, visit);
                statements(no, comptime, visit);
            }
            S::While {
                condition, body, ..
            } => {
                expression(condition, comptime, visit);
                statements(body, comptime, visit);
            }
            S::For {
                start, end, body, ..
            } => {
                expression(start, comptime, visit);
                expression(end, comptime, visit);
                statements(body, comptime, visit);
            }
            S::Block(body) => statements(body, comptime, visit),
            S::Match { value, arms, .. } => {
                expression(value, comptime, visit);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        expression(guard, comptime, visit);
                    }
                    statements(&arm.body, comptime, visit);
                }
            }
        }
    }
}

fn expression(value: &Expression, comptime: bool, visit: &mut impl FnMut(usize, EdgeKind)) {
    match &value.kind {
        E::Call(id, args)
        | E::ClosureCall {
            function: id,
            arguments: args,
            ..
        } => {
            visit(
                *id,
                if comptime {
                    EdgeKind::Comptime
                } else {
                    EdgeKind::Call
                },
            );
            for argument in args {
                expression(argument, comptime, visit);
            }
            if let E::ClosureCall { environment, .. } = &value.kind {
                expression(environment, comptime, visit);
            }
        }
        E::TaskCreate(id, args) => {
            visit(*id, EdgeKind::AsyncContract);
            for argument in args {
                expression(argument, comptime, visit);
            }
        }
        E::FunctionPointer(id) => visit(*id, EdgeKind::Call),
        E::CallbackCall { callee, arguments } => {
            expression(callee, comptime, visit);
            for argument in arguments {
                expression(argument, comptime, visit);
            }
        }
        E::Comptime(inner, _) => expression(inner, true, visit),
        E::Permission { value, .. }
        | E::Await(value)
        | E::BorrowView(value)
        | E::ReleaseView(value)
        | E::Not(value)
        | E::Unary(_, value)
        | E::Convert(_, _, value)
        | E::ConvertedLiteral(_, value, _)
        | E::Repeat(value, _)
        | E::Field(value, _)
        | E::Borrow(value)
        | E::BorrowTemp(value)
        | E::OrderTest(_, value)
        | E::Deref(value)
        | E::Discard(value)
        | E::Reference(value, _)
        | E::View { data: value, .. }
        | E::OwnView { data: value, .. }
        | E::Variant(_, Some(value))
        | E::TestExpect(value, _) => expression(value, comptime, visit),
        E::DynamicCall {
            view, arguments, ..
        } => {
            expression(view, comptime, visit);
            for argument in arguments {
                expression(argument, comptime, visit);
            }
        }
        E::Cpu(_, values, _)
        | E::Interior(_, values)
        | E::Fmt(_, values)
        | E::HostOs(_, values)
        | E::Net(_, values)
        | E::ScopedTasks(values)
        | E::Cancellation(_, values)
        | E::Task(_, values)
        | E::Closure(values)
        | E::Numeric(_, values)
        | E::Memory(_, values) => {
            for value in values {
                expression(value, comptime, visit);
            }
        }
        E::Sync(op, values) => {
            if let crate::sync::Operation::SpawnClosure { function, .. } = op {
                visit(*function, EdgeKind::Call);
            }
            for value in values {
                expression(value, comptime, visit);
            }
        }
        E::Binary(_, left, right)
        | E::Assign(left, right)
        | E::CompoundAssign(_, left, right)
        | E::Index(left, right, _)
        | E::SliceIndex(left, right)
        | E::RawPtrIndex(left, right) => {
            expression(left, comptime, visit);
            expression(right, comptime, visit);
        }
        E::Aggregate(fields) => {
            for (_, field) in fields {
                expression(field, comptime, visit);
            }
        }
        E::If {
            condition, yes, no, ..
        } => {
            expression(condition, comptime, visit);
            statements(&yes.statements, comptime, visit);
            if let Some(tail) = &yes.tail {
                expression(tail, comptime, visit);
            }
            statements(&yes.cleanup, comptime, visit);
            statements(&no.statements, comptime, visit);
            if let Some(tail) = &no.tail {
                expression(tail, comptime, visit);
            }
            statements(&no.cleanup, comptime, visit);
        }
        E::Match { value, arms, .. } => {
            expression(value, comptime, visit);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    expression(guard, comptime, visit);
                }
                statements(&arm.body, comptime, visit);
                if let Some(tail) = &arm.tail {
                    expression(tail, comptime, visit);
                }
                statements(&arm.cleanup, comptime, visit);
            }
        }
        E::Try(value, _, cleanup, _) => {
            expression(value, comptime, visit);
            statements(cleanup, comptime, visit);
        }
        E::Bool(_)
        | E::Integer(_)
        | E::Float(_)
        | E::String(_)
        | E::Void
        | E::Local(_)
        | E::Yield
        | E::Static(_)
        | E::Variant(_, None) => {}
    }
}

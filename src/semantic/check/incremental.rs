//! Persistent function-body reuse after reflection and generic expansion.
//!
//! The complete checked program remains the authority for an unchanged source
//! graph. This snapshot is only a restart-safe input to checking after a source
//! edit. Its contract fingerprint splits shared declarations from per-file
//! private declarations; function bodies use location-normalized inputs and
//! verified dependency edges. Any uncertainty rejects the snapshot and
//! performs the ordinary full check.

use super::{Expression, ExpressionKind as E, Function, Program, Signature, Statement as S, Type};
use crate::aggregate::{Definition, Key, Shape, Types};
use crate::project::Project;
use crate::syntax::Visibility;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ContractFingerprint {
    pub(crate) shared: String,
    pub(crate) files: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SemanticState {
    pub(crate) contract: ContractFingerprint,
    pub(crate) generic_validation_fingerprint: String,
    pub(crate) generic_validation_digest: String,
    pub(crate) generic_bindings: Vec<((usize, usize), super::DispatchBinding)>,
    pub(crate) raw_program: Program,
    pub(crate) edge_digest: String,
    pub(crate) units: Vec<UnitState>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnitState {
    pub(crate) identity: String,
    pub(crate) logical: String,
    pub(crate) body_input: String,
    pub(crate) safety_fingerprint: String,
    pub(crate) dependencies: Vec<Edge>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edge {
    pub(crate) target: String,
    pub(crate) kind: EdgeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum EdgeKind {
    Call,
    Comptime,
    AsyncContract,
}

impl SemanticState {
    pub(crate) fn new(
        contract: ContractFingerprint,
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
                logical: project
                    .sources
                    .get(function.file)
                    .map_or_else(String::new, |source| source.logical.clone()),
                body_input: declarations
                    .get(id)
                    .map_or_else(String::new, |declaration| body_input(declaration)),
                safety_fingerprint: safety_digest(
                    final_program.functions[id].portable,
                    final_program.functions[id].inline,
                    final_program.functions[id].transfer,
                    &final_program.functions[id],
                ),
                dependencies: dependencies(&raw_program, function),
            })
            .collect::<Vec<_>>();
        let edge_digest = edge_list_digest(&units);
        let mut generic_bindings: Vec<_> = validation_bindings
            .iter()
            .map(|(key, value)| (*key, value.clone()))
            .collect();
        generic_bindings.sort_by_key(|(key, _)| *key);
        let generic_validation_digest =
            digest(&(&generic_validation_fingerprint, &generic_bindings));
        Self {
            contract,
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

    fn valid_for(&self) -> bool {
        if self.contract.shared.is_empty()
            || self.units.len() != self.raw_program.functions.len()
            || self.units.len() > u32::MAX as usize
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
        let static_symbols: HashSet<_> = self
            .raw_program
            .statics
            .iter()
            .map(|value| value.symbol.as_str())
            .collect();
        if static_symbols.len() != self.raw_program.statics.len() {
            return false;
        }
        if self.edge_digest != edge_list_digest(&self.units) {
            return false;
        }
        let permissions = crate::permissions::infer(&self.raw_program);
        self.units.iter().enumerate().all(|(id, unit)| {
            let function = &self.raw_program.functions[id];
            !unit.logical.is_empty()
                && unit.identity == function.symbol
                && unit.safety_fingerprint
                    == safety_digest(
                        function.portable,
                        function.inline,
                        permissions[id],
                        function,
                    )
                && unit.dependencies == dependencies(&self.raw_program, function)
                && unit
                    .dependencies
                    .iter()
                    .all(|edge| identities.contains(edge.target.as_str()))
        })
    }
}

pub(super) struct Plan {
    previous_types: Option<Types>,
    reused_by_old_id: Vec<Option<Function>>,
    new_to_old_id: Vec<Option<usize>>,
    fn_id_map: Vec<Option<usize>>,
    static_id_map: Vec<Option<usize>>,
    affected: BTreeSet<usize>,
}

impl Plan {
    pub(super) fn new(
        previous: Option<SemanticState>,
        project: &Project,
        contract: &ContractFingerprint,
        declarations: &[(usize, &crate::syntax::Function)],
        statics: &[crate::statics::Static],
    ) -> Self {
        let Some(previous) = previous else {
            crate::metrics::count("semantic_snapshot_missing", 1);
            return Self::empty(declarations.len());
        };
        if previous.contract.shared != contract.shared {
            crate::metrics::count("semantic_contract_misses", 1);
            return Self::empty(declarations.len());
        }
        if !previous.valid_for() {
            crate::metrics::count("semantic_snapshot_invalid", 1);
            return Self::empty(declarations.len());
        }

        let mut invalid_files = HashSet::new();
        for (file, source) in project.sources.iter().enumerate() {
            if previous.contract.files.get(&source.logical) != contract.files.get(&source.logical) {
                invalid_files.insert(file);
            }
        }
        if !invalid_files.is_empty() {
            let extra_paired: Vec<_> = (0..project.sources.len())
                .filter(|&caller| {
                    invalid_files
                        .iter()
                        .any(|&owner| crate::project::paired_private_access(project, caller, owner))
                })
                .collect();
            invalid_files.extend(extra_paired);
        }

        let expected: Vec<_> = declarations
            .iter()
            .map(|(file, function)| symbol(project, *file, function))
            .collect();
        let old_by_symbol: HashMap<&str, usize> = previous
            .units
            .iter()
            .enumerate()
            .map(|(old_id, unit)| (unit.identity.as_str(), old_id))
            .collect();
        let new_by_symbol: HashMap<&str, usize> = expected
            .iter()
            .enumerate()
            .map(|(new_id, sym)| (sym.as_str(), new_id))
            .collect();

        let fn_id_map: Vec<Option<usize>> = previous
            .units
            .iter()
            .map(|unit| new_by_symbol.get(unit.identity.as_str()).copied())
            .collect();
        let new_to_old_id: Vec<Option<usize>> = expected
            .iter()
            .map(|sym| old_by_symbol.get(sym.as_str()).copied())
            .collect();

        let new_statics_by_symbol: HashMap<&str, usize> = statics
            .iter()
            .enumerate()
            .map(|(new_id, value)| (value.symbol.as_str(), new_id))
            .collect();
        let static_id_map: Vec<Option<usize>> = previous
            .raw_program
            .statics
            .iter()
            .map(|value| new_statics_by_symbol.get(value.symbol.as_str()).copied())
            .collect();

        let mut affected = BTreeSet::new();
        for (new_id, &(file, function)) in declarations.iter().enumerate() {
            let Some(old_id) = new_to_old_id[new_id] else {
                affected.insert(new_id);
                continue;
            };
            if invalid_files.contains(&file)
                || previous.units[old_id].logical != project.sources[file].logical
                || previous.units[old_id].body_input != body_input(function)
            {
                affected.insert(new_id);
            }
        }

        let mut changed_old_ids = BTreeSet::new();
        for (old_id, mapped) in fn_id_map.iter().enumerate() {
            match mapped {
                None => {
                    changed_old_ids.insert(old_id);
                }
                Some(new_id) if affected.contains(new_id) => {
                    changed_old_ids.insert(old_id);
                }
                _ => {}
            }
        }

        // Propagate async contract changes only to functions with an async
        // dependency edge (transitively across AsyncContract callers).
        let changed_async: Vec<usize> = changed_old_ids
            .iter()
            .copied()
            .filter(|&old_id| {
                previous.raw_program.functions[old_id].task.is_some()
                    || fn_id_map[old_id].is_some_and(|new_id| declarations[new_id].1.asynchronous)
            })
            .collect();
        if !changed_async.is_empty() {
            let mut reverse_async = vec![Vec::new(); previous.units.len()];
            for (caller_old, unit) in previous.units.iter().enumerate() {
                for edge in &unit.dependencies {
                    if edge.kind == EdgeKind::AsyncContract
                        && let Some(&callee_old) = old_by_symbol.get(edge.target.as_str())
                    {
                        reverse_async[callee_old].push(caller_old);
                    }
                }
            }
            let mut pending = changed_async;
            let mut visited = BTreeSet::new();
            while let Some(old_id) = pending.pop() {
                if !visited.insert(old_id) {
                    continue;
                }
                if let Some(new_id) = fn_id_map[old_id] {
                    affected.insert(new_id);
                }
                pending.extend(reverse_async[old_id].iter().copied());
            }
        }

        // Propagate comptime body dependencies.
        for (root_old, mapped) in fn_id_map.iter().enumerate() {
            if let Some(new_id) = *mapped
                && !affected.contains(&new_id)
                && reaches_changed_comptime(&previous, &old_by_symbol, root_old, &changed_old_ids)
            {
                affected.insert(new_id);
            }
        }

        let previous_types = Some(previous.raw_program.types);
        let reused_by_old_id = previous
            .raw_program
            .functions
            .into_iter()
            .map(Some)
            .collect();
        Self {
            previous_types,
            reused_by_old_id,
            new_to_old_id,
            fn_id_map,
            static_id_map,
            affected,
        }
    }

    fn empty(count: usize) -> Self {
        Self {
            previous_types: None,
            reused_by_old_id: Vec::new(),
            new_to_old_id: vec![None; count],
            fn_id_map: Vec::new(),
            static_id_map: Vec::new(),
            affected: BTreeSet::new(),
        }
    }

    pub(super) fn merge_types(&self, current: &mut Types) {
        if let Some(previous) = &self.previous_types {
            merge_types(current, previous);
        }
    }

    pub(super) fn take_reused(
        &mut self,
        id: usize,
        current_file: usize,
        current_offset: usize,
    ) -> Option<Function> {
        if self.affected.contains(&id) {
            return None;
        }
        let old_id = self.new_to_old_id.get(id).copied().flatten()?;
        let mut function = self
            .reused_by_old_id
            .get_mut(old_id)
            .and_then(Option::take)?;
        let delta = i64::try_from(current_offset)
            .ok()?
            .checked_sub(i64::try_from(function.offset).ok()?)?;
        let previous_types = self.previous_types.as_ref()?;
        if !remap_and_rebase_function(
            &mut function,
            previous_types,
            &self.fn_id_map,
            &self.static_id_map,
            delta,
        ) {
            return None;
        }
        function.file = current_file;
        Some(function)
    }
}

fn safety_digest(portable: bool, inline: bool, transfer: bool, function: &Function) -> String {
    digest(&(
        portable,
        inline,
        transfer,
        function.task,
        &function.parameters,
        function.result,
    ))
}

pub(crate) fn edge_list_digest(units: &[UnitState]) -> String {
    let mut hasher = crate::codec::Hasher::new();
    let len = units.len();
    let _ = hasher.feed(&len);
    for unit in units {
        let _ = hasher.feed(&(&unit.identity, &unit.dependencies));
    }
    hasher.finish()
}

fn reaches_changed_comptime(
    state: &SemanticState,
    ids: &HashMap<&str, usize>,
    root: usize,
    changed: &BTreeSet<usize>,
) -> bool {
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

pub(super) fn merge_types(current: &mut Types, previous: &Types) {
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

#[expect(
    clippy::too_many_arguments,
    reason = "collects shared and per-file semantic contract slices from declaration passes"
)]
pub(super) fn contract_fingerprint(
    project: &Project,
    types: &Types,
    nominal_keys: &HashMap<Key, (usize, Visibility)>,
    statics: &[crate::statics::Static],
    declarations: &[(usize, &crate::syntax::Function)],
    signatures: &[Signature],
    main: Option<usize>,
    test_cases: &[usize],
) -> ContractFingerprint {
    #[derive(Serialize)]
    struct SharedContract<'a> {
        schema: &'static str,
        entry: &'a str,
        kind: crate::config::ArtifactKind,
        settings: &'a crate::comptime::config::Settings,
        test_entry: &'a Option<String>,
        test_harness: &'a [String],
        main_symbol: &'a Option<String>,
        test_case_symbols: &'a [String],
        sources: Vec<SharedSourceContract<'a>>,
        statics: Vec<StaticContract<'a>>,
        functions: Vec<FunctionContract<'a>>,
        instantiated: Vec<InstantiatedContract<'a>>,
        type_digests: Vec<(&'a Key, &'a str)>,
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
        visibility: Visibility,
        parameters: &'a [(crate::syntax::Token, crate::syntax::TypeExpr)],
        result: &'a crate::syntax::TypeExpr,
        lifetimes: &'a [crate::syntax::Token],
        outlives: &'a [(crate::syntax::Token, crate::syntax::Token)],
        generics: &'a [crate::syntax::GenericParameter],
        signature_only: bool,
        associated_constant: bool,
    }
    #[derive(Serialize)]
    struct InterfaceContract<'a> {
        name: &'a crate::syntax::Token,
        visibility: Visibility,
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
    #[derive(Serialize)]
    struct MethodContract<'a> {
        interface: Option<usize>,
        receiver: Type,
        name: &'a str,
        target_logical: &'a str,
        target_name: &'a str,
        qualification: &'a str,
        binding: &'a Option<String>,
        operator: &'a Option<String>,
        has_receiver: bool,
    }
    #[derive(Serialize)]
    struct RuntimeImplContract<'a> {
        interface_logical: &'a str,
        interface_name: &'a str,
        concrete: Type,
        associated: &'a [Type],
        methods: BTreeMap<&'a str, (&'a str, &'a str)>,
    }
    #[derive(Serialize)]
    struct InstantiatedContract<'a> {
        c_name: &'a str,
        logical: &'a str,
        name: &'a str,
        params: &'a [String],
        args: &'a [crate::aggregate::InstanceArg],
    }
    #[derive(Serialize)]
    struct FunctionContract<'a> {
        identity: String,
        logical: &'a str,
        visibility: Visibility,
        portable: bool,
        inline: bool,
        task: Option<Type>,
        boundary: Option<crate::syntax::Boundary>,
        unsafe_call: bool,
        parameters: &'a [Type],
        result: Type,
        lifetimes: &'a super::lifetimes::Contract,
        associated_constant_body: Option<&'a [crate::syntax::Statement]>,
        methods: Vec<MethodContract<'a>>,
    }
    #[derive(Serialize)]
    struct StaticContract<'a> {
        name: &'a str,
        symbol: &'a str,
        logical: &'a str,
        mutable: bool,
        visibility: Visibility,
        ty: Type,
        initializer: String,
    }
    #[derive(Serialize)]
    struct SharedSourceContract<'a> {
        logical: &'a str,
        module: &'a str,
        statics: Vec<&'a crate::syntax::Static>,
        constants: Vec<&'a crate::syntax::Constant>,
        runtime_implementations: Vec<RuntimeImplContract<'a>>,
        records: Vec<&'a crate::syntax::Record>,
        enumerations: Vec<&'a crate::syntax::Enumeration>,
        interfaces: Vec<InterfaceContract<'a>>,
        implementations: Vec<ImplementationContract<'a>>,
        methods: Vec<MethodContract<'a>>,
        schemas: Vec<&'a crate::syntax::Generator>,
        generated_records: Vec<&'a crate::syntax::Generator>,
    }
    #[derive(Serialize)]
    struct PrivateSourceContract<'a> {
        imports: &'a BTreeMap<String, String>,
        statics: Vec<&'a crate::syntax::Static>,
        constants: Vec<&'a crate::syntax::Constant>,
        records: Vec<&'a crate::syntax::Record>,
        enumerations: Vec<&'a crate::syntax::Enumeration>,
        interfaces: Vec<InterfaceContract<'a>>,
        methods: Vec<MethodContract<'a>>,
        schemas: Vec<&'a crate::syntax::Generator>,
        generated_records: Vec<&'a crate::syntax::Generator>,
        resolved_statics: Vec<StaticContract<'a>>,
        functions: Vec<FunctionContract<'a>>,
        instantiated: Vec<InstantiatedContract<'a>>,
        type_digests: Vec<(&'a Key, &'a str)>,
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
            associated_constant: function.associated_constant,
        }
    }
    fn method_contract<'a>(
        project: &'a Project,
        method: &'a crate::syntax::Method,
    ) -> MethodContract<'a> {
        MethodContract {
            interface: method.interface,
            receiver: method.receiver,
            name: &method.name,
            target_logical: project
                .sources
                .get(method.target.0)
                .map_or("", |source| source.logical.as_str()),
            target_name: &method.target.1,
            qualification: &method.qualification,
            binding: &method.binding,
            operator: &method.operator,
            has_receiver: method.has_receiver,
        }
    }
    fn collect_resolved_expr_types(expr: &crate::syntax::Expression, out: &mut BTreeSet<Key>) {
        let mut stack = vec![expr];
        let mut stmt_stack: Vec<&crate::syntax::Statement> = Vec::new();
        loop {
            while let Some(e) = stack.pop() {
                match &e.kind {
                    crate::syntax::ExpressionKind::Array(elements)
                    | crate::syntax::ExpressionKind::Tuple(elements) => {
                        stack.extend(elements);
                    }
                    crate::syntax::ExpressionKind::TupleRecord(ty, elements) => {
                        collect_type_expr_keys(ty, out);
                        stack.extend(elements);
                    }
                    crate::syntax::ExpressionKind::Type(ty) => {
                        collect_type_expr_keys(ty, out);
                    }
                    crate::syntax::ExpressionKind::Call(callee, args) => {
                        stack.push(callee);
                        stack.extend(args);
                    }
                    crate::syntax::ExpressionKind::Specialize(callee, args) => {
                        stack.push(callee);
                        for arg in args {
                            match arg {
                                crate::syntax::GenericArgument::Type(ty) => {
                                    collect_type_expr_keys(ty, out);
                                }
                                crate::syntax::GenericArgument::Value(val) => stack.push(val),
                            }
                        }
                    }
                    crate::syntax::ExpressionKind::If {
                        condition, yes, no, ..
                    } => {
                        stack.push(condition);
                        stmt_stack.extend(&yes.statements);
                        if let Some(tail) = &yes.tail {
                            stack.push(tail);
                        }
                        stmt_stack.extend(&no.statements);
                        if let Some(tail) = &no.tail {
                            stack.push(tail);
                        }
                    }
                    crate::syntax::ExpressionKind::Match { value, arms } => {
                        stack.push(value);
                        for arm in arms {
                            if let Some(guard) = &arm.guard {
                                stack.push(guard);
                            }
                            stmt_stack.extend(&arm.body);
                            if let Some(tail) = &arm.tail {
                                stack.push(tail);
                            }
                        }
                    }
                    crate::syntax::ExpressionKind::Try(inner)
                    | crate::syntax::ExpressionKind::Await(inner)
                    | crate::syntax::ExpressionKind::Move(inner)
                    | crate::syntax::ExpressionKind::Not(inner)
                    | crate::syntax::ExpressionKind::Unary(inner)
                    | crate::syntax::ExpressionKind::Deref(inner)
                    | crate::syntax::ExpressionKind::Repeat(inner, _)
                    | crate::syntax::ExpressionKind::Field(inner, _) => {
                        stack.push(inner);
                    }
                    crate::syntax::ExpressionKind::Borrow { inner, .. } => stack.push(inner),
                    crate::syntax::ExpressionKind::Binary(left, right)
                    | crate::syntax::ExpressionKind::Assign(left, right)
                    | crate::syntax::ExpressionKind::CompoundAssign(left, right)
                    | crate::syntax::ExpressionKind::Index(left, right)
                    | crate::syntax::ExpressionKind::BoundCompare { left, right, .. } => {
                        stack.push(left);
                        stack.push(right);
                    }
                    crate::syntax::ExpressionKind::Record(ty, fields) => {
                        collect_type_expr_keys(ty, out);
                        for (_, value) in fields {
                            stack.push(value);
                        }
                    }
                    crate::syntax::ExpressionKind::Literal
                    | crate::syntax::ExpressionKind::Name
                    | crate::syntax::ExpressionKind::Void => {}
                }
            }
            let Some(stmt) = stmt_stack.pop() else {
                break;
            };
            match stmt {
                crate::syntax::Statement::Local { ty, value, .. } => {
                    if let Some(ty) = ty {
                        collect_type_expr_keys(ty, out);
                    }
                    if let Some(value) = value {
                        stack.push(value);
                    }
                }
                crate::syntax::Statement::Return(_, Some(value))
                | crate::syntax::Statement::TailReturn(_, value)
                | crate::syntax::Statement::Expression(value) => stack.push(value),
                crate::syntax::Statement::Return(_, None)
                | crate::syntax::Statement::Break(_, _)
                | crate::syntax::Statement::Continue(_, _) => {}
                crate::syntax::Statement::If {
                    condition, yes, no, ..
                } => {
                    stack.push(condition);
                    stmt_stack.extend(yes);
                    stmt_stack.extend(no);
                }
                crate::syntax::Statement::While(_, cond, body) => {
                    stack.push(cond);
                    stmt_stack.extend(body);
                }
                crate::syntax::Statement::For {
                    start, end, body, ..
                } => {
                    stack.push(start);
                    stack.push(end);
                    stmt_stack.extend(body);
                }
                crate::syntax::Statement::Block(body)
                | crate::syntax::Statement::Unsafe(body)
                | crate::syntax::Statement::Defer { body, .. } => stmt_stack.extend(body),
                crate::syntax::Statement::Match { value, arms, .. } => {
                    stack.push(value);
                    for arm in arms {
                        if let Some(guard) = &arm.guard {
                            stack.push(guard);
                        }
                        stmt_stack.extend(&arm.body);
                        if let Some(tail) = &arm.tail {
                            stack.push(tail);
                        }
                    }
                }
            }
        }
    }
    fn collect_type_expr_keys(expr: &crate::syntax::TypeExpr, out: &mut BTreeSet<Key>) {
        match &expr.kind {
            crate::syntax::TypeKind::Resolved(Type::Aggregate(key)) => {
                out.insert(*key);
            }
            crate::syntax::TypeKind::Applied(args) | crate::syntax::TypeKind::Tuple(args) => {
                for arg in args {
                    collect_type_expr_keys(arg, out);
                }
            }
            crate::syntax::TypeKind::Array(inner, _)
            | crate::syntax::TypeKind::Reference { inner, .. } => {
                collect_type_expr_keys(inner, out);
            }
            crate::syntax::TypeKind::Resolved(_) | crate::syntax::TypeKind::Name => {}
        }
    }

    let type_digests = compute_type_digests(types, project);
    let types_by_key: HashMap<Key, &Definition> =
        types.definitions.iter().map(|def| (def.key, def)).collect();

    let mut decl_visibility = HashMap::new();
    for &(file, function) in declarations {
        decl_visibility.insert((file, function.name.text.as_str()), function.visibility);
    }
    let mut type_visibility = HashMap::new();
    for (file, source) in project.sources.iter().enumerate() {
        for record in &source.unit.records {
            type_visibility.insert((file, record.name.text.as_str()), record.visibility);
        }
        for enumeration in &source.unit.enumerations {
            type_visibility.insert(
                (file, enumeration.name.text.as_str()),
                enumeration.visibility,
            );
        }
    }

    let mut shared_type_roots: BTreeSet<Key> = BTreeSet::new();
    let mut file_type_roots: Vec<BTreeSet<Key>> = vec![BTreeSet::new(); project.sources.len()];
    for (&key, &(file, visibility)) in nominal_keys {
        if visibility == Visibility::Private {
            file_type_roots[file].insert(key);
        } else {
            shared_type_roots.insert(key);
        }
    }
    for def in &types.definitions {
        if !matches!(def.shape, Shape::Record { .. } | Shape::Enumeration { .. }) {
            shared_type_roots.insert(def.key);
        }
    }

    let mut shared_sources = Vec::with_capacity(project.sources.len());
    let mut per_file_private: Vec<_> = (0..project.sources.len())
        .map(|file| {
            (
                file,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
        })
        .collect();

    for (file, source) in project.sources.iter().enumerate() {
        let mut shared_statics = Vec::new();
        let mut private_statics = Vec::new();
        for s in &source.unit.statics {
            if s.visibility == Visibility::Private {
                private_statics.push(s);
            } else {
                shared_statics.push(s);
            }
        }
        let mut shared_constants = Vec::new();
        let mut private_constants = Vec::new();
        for c in &source.unit.constants {
            let bucket = if c.visibility == Visibility::Private {
                &mut file_type_roots[file]
            } else {
                &mut shared_type_roots
            };
            collect_type_expr_keys(&c.ty, bucket);
            collect_resolved_expr_types(&c.value, bucket);
            if c.visibility == Visibility::Private {
                private_constants.push(c);
            } else {
                shared_constants.push(c);
            }
        }
        let mut shared_records = Vec::new();
        let mut private_records = Vec::new();
        for r in &source.unit.records {
            let bucket = if r.visibility == Visibility::Private {
                &mut file_type_roots[file]
            } else {
                &mut shared_type_roots
            };
            for (_, ty, _) in &r.fields {
                collect_type_expr_keys(ty, bucket);
            }
            if r.visibility == Visibility::Private {
                private_records.push(r);
            } else {
                shared_records.push(r);
            }
        }
        let mut shared_enums = Vec::new();
        let mut private_enums = Vec::new();
        for e in &source.unit.enumerations {
            let bucket = if e.visibility == Visibility::Private {
                &mut file_type_roots[file]
            } else {
                &mut shared_type_roots
            };
            for (_, payload) in &e.variants {
                match payload {
                    crate::syntax::Payload::Unit => {}
                    crate::syntax::Payload::Tuple(ts) => {
                        for t in ts {
                            collect_type_expr_keys(t, bucket);
                        }
                    }
                    crate::syntax::Payload::Record(fs) => {
                        for (_, t, _) in fs {
                            collect_type_expr_keys(t, bucket);
                        }
                    }
                }
            }
            if e.visibility == Visibility::Private {
                private_enums.push(e);
            } else {
                shared_enums.push(e);
            }
        }
        let mut shared_interfaces = Vec::new();
        let mut private_interfaces = Vec::new();
        for i in &source.unit.interfaces {
            let ic = InterfaceContract {
                name: &i.name,
                visibility: i.visibility,
                methods: i.methods.iter().map(declared).collect(),
                types: &i.types,
                constants: &i.constants,
            };
            if i.visibility == Visibility::Private {
                private_interfaces.push(ic);
            } else {
                shared_interfaces.push(ic);
            }
        }
        let implementations: Vec<_> = source
            .unit
            .implementations
            .iter()
            .map(|implementation| {
                collect_type_expr_keys(&implementation.ty, &mut shared_type_roots);
                ImplementationContract {
                    interface: &implementation.interface,
                    ty: &implementation.ty,
                    methods: implementation.methods.iter().map(declared).collect(),
                    types: &implementation.types,
                    constants: &implementation.constants,
                }
            })
            .collect();
        let runtime_implementations: Vec<_> = source
            .unit
            .runtime_implementations
            .iter()
            .map(|ri| {
                if let Type::Aggregate(k) = ri.concrete {
                    shared_type_roots.insert(k);
                }
                for &assoc in &ri.associated {
                    if let Type::Aggregate(k) = assoc {
                        shared_type_roots.insert(k);
                    }
                }
                RuntimeImplContract {
                    interface_logical: project
                        .sources
                        .get(ri.interface_file)
                        .map_or("", |s| s.logical.as_str()),
                    interface_name: &ri.interface_name,
                    concrete: ri.concrete,
                    associated: &ri.associated,
                    methods: ri
                        .methods
                        .iter()
                        .map(|(k, (target_file, target_name))| {
                            (
                                k.as_str(),
                                (
                                    project
                                        .sources
                                        .get(*target_file)
                                        .map_or("", |s| s.logical.as_str()),
                                    target_name.as_str(),
                                ),
                            )
                        })
                        .collect(),
                }
            })
            .collect();

        let mut shared_methods = Vec::new();
        let mut private_methods = Vec::new();
        for method in &source.unit.methods {
            let is_private = decl_visibility
                .get(&(method.target.0, method.target.1.as_str()))
                .copied()
                == Some(Visibility::Private);
            if is_private {
                if let Type::Aggregate(k) = method.receiver {
                    file_type_roots[file].insert(k);
                }
                private_methods.push(method_contract(project, method));
            } else {
                if let Type::Aggregate(k) = method.receiver {
                    shared_type_roots.insert(k);
                }
                shared_methods.push(method_contract(project, method));
            }
        }

        let mut shared_schemas = Vec::new();
        let mut private_schemas = Vec::new();
        for g in &source.unit.schemas {
            if g.visibility == Visibility::Private {
                collect_resolved_expr_types(&g.expression, &mut file_type_roots[file]);
                private_schemas.push(g);
            } else {
                collect_resolved_expr_types(&g.expression, &mut shared_type_roots);
                shared_schemas.push(g);
            }
        }
        let mut shared_gen_records = Vec::new();
        let mut private_gen_records = Vec::new();
        for g in &source.unit.generated_records {
            if g.visibility == Visibility::Private {
                collect_resolved_expr_types(&g.expression, &mut file_type_roots[file]);
                private_gen_records.push(g);
            } else {
                collect_resolved_expr_types(&g.expression, &mut shared_type_roots);
                shared_gen_records.push(g);
            }
        }

        shared_sources.push(SharedSourceContract {
            logical: &source.logical,
            module: &source.module,
            statics: shared_statics,
            constants: shared_constants,
            runtime_implementations,
            records: shared_records,
            enumerations: shared_enums,
            interfaces: shared_interfaces,
            implementations,
            methods: shared_methods,
            schemas: shared_schemas,
            generated_records: shared_gen_records,
        });

        let p = &mut per_file_private[file];
        p.1 = private_statics;
        p.2 = private_constants;
        p.3 = private_records;
        p.4 = private_enums;
        p.5 = private_interfaces;
        p.6 = private_methods;
        p.7 = private_schemas;
        p.8 = private_gen_records;
    }

    let mut shared_functions = Vec::new();
    let mut private_functions: Vec<Vec<FunctionContract<'_>>> =
        (0..project.sources.len()).map(|_| Vec::new()).collect();
    for (&(file, function), signature) in declarations.iter().zip(signatures) {
        let roots = if function.visibility == Visibility::Private {
            &mut file_type_roots[file]
        } else {
            &mut shared_type_roots
        };
        if let Some(Type::Aggregate(k)) = signature.task {
            roots.insert(k);
        }
        if let Type::Aggregate(k) = signature.result {
            roots.insert(k);
        }
        for &param in &signature.parameters {
            if let Type::Aggregate(k) = param {
                roots.insert(k);
            }
        }
        let fc = FunctionContract {
            identity: symbol(project, file, function),
            logical: &project.sources[file].logical,
            visibility: function.visibility,
            portable: function.portable,
            inline: function.inline,
            task: signature.task,
            boundary: signature.boundary,
            unsafe_call: signature.unsafe_call,
            parameters: &signature.parameters,
            result: signature.result,
            lifetimes: &signature.lifetimes,
            associated_constant_body: function.associated_constant.then_some(&function.body),
            methods: function
                .methods
                .iter()
                .map(|method| method_contract(project, method))
                .collect(),
        };
        if function.visibility == Visibility::Private {
            for method in &function.methods {
                if let Type::Aggregate(k) = method.receiver {
                    file_type_roots[file].insert(k);
                }
            }
            private_functions[file].push(fc);
        } else {
            for method in &function.methods {
                if let Type::Aggregate(k) = method.receiver {
                    shared_type_roots.insert(k);
                }
            }
            shared_functions.push(fc);
        }
    }

    let mut shared_resolved_statics = Vec::new();
    let mut private_resolved_statics: Vec<Vec<StaticContract<'_>>> =
        (0..project.sources.len()).map(|_| Vec::new()).collect();
    for value in statics {
        let (init_file, init_func) = declarations[value.initializer];
        let sc = StaticContract {
            name: &value.name,
            symbol: &value.symbol,
            logical: &project.sources[value.file].logical,
            mutable: value.mutable,
            visibility: value.visibility,
            ty: value.ty,
            initializer: symbol(project, init_file, init_func),
        };
        if value.visibility == Visibility::Private {
            if let Type::Aggregate(k) = value.ty {
                file_type_roots[value.file].insert(k);
            }
            private_resolved_statics[value.file].push(sc);
        } else {
            if let Type::Aggregate(k) = value.ty {
                shared_type_roots.insert(k);
            }
            shared_resolved_statics.push(sc);
        }
    }

    let mut shared_instantiated = Vec::new();
    let mut private_instantiated: Vec<Vec<InstantiatedContract<'_>>> =
        (0..project.sources.len()).map(|_| Vec::new()).collect();
    for (c_name, (owner_file, name, params, args)) in &types.instantiated_from {
        let is_private = type_visibility.get(&(*owner_file, name.as_str())).copied()
            == Some(Visibility::Private);
        let entry = InstantiatedContract {
            c_name,
            logical: project
                .sources
                .get(*owner_file)
                .map_or("", |s| s.logical.as_str()),
            name,
            params,
            args,
        };
        if is_private {
            for arg in args {
                if let crate::aggregate::InstanceArg::Type(Type::Aggregate(k)) = arg {
                    file_type_roots[*owner_file].insert(*k);
                }
            }
            private_instantiated[*owner_file].push(entry);
        } else {
            for arg in args {
                if let crate::aggregate::InstanceArg::Type(Type::Aggregate(k)) = arg {
                    shared_type_roots.insert(*k);
                }
            }
            shared_instantiated.push(entry);
        }
    }

    let expand_type_closure = |roots: BTreeSet<Key>| -> Vec<(&Key, &str)> {
        let mut seen = BTreeSet::new();
        let mut pending: Vec<Key> = roots.into_iter().collect();
        while let Some(key) = pending.pop() {
            if !seen.insert(key) {
                continue;
            }
            if let Some(def) = types_by_key.get(&key) {
                let mut children = Vec::new();
                shape_children(&def.shape, &mut children);
                for ty in children {
                    if let Type::Aggregate(child) = ty {
                        pending.push(child);
                    }
                }
            }
        }
        seen.into_iter()
            .filter_map(|key| {
                type_digests
                    .get_key_value(&key)
                    .map(|(k, digest)| (k, digest.as_str()))
            })
            .collect()
    };

    let shared_type_digests = expand_type_closure(shared_type_roots);
    let main_symbol = main.map(|id| symbol(project, declarations[id].0, declarations[id].1));
    let test_case_symbols: Vec<_> = test_cases
        .iter()
        .map(|&id| symbol(project, declarations[id].0, declarations[id].1))
        .collect();

    let shared = contract_digest(&SharedContract {
        schema: "zeo-semantic-contract-v4",
        entry: &project.entry,
        kind: project.kind,
        settings: &project.settings,
        test_entry: &project.test_entry,
        test_harness: &project.test_harness,
        main_symbol: &main_symbol,
        test_case_symbols: &test_case_symbols,
        sources: shared_sources,
        statics: shared_resolved_statics,
        functions: shared_functions,
        instantiated: shared_instantiated,
        type_digests: shared_type_digests,
    });

    let mut files = BTreeMap::new();
    for (
        (
            file,
            p_statics,
            p_constants,
            p_records,
            p_enums,
            p_interfaces,
            p_methods,
            p_schemas,
            p_gen_records,
        ),
        (p_resolved_statics, (p_functions, (p_instantiated, roots))),
    ) in per_file_private.into_iter().zip(
        private_resolved_statics.into_iter().zip(
            private_functions
                .into_iter()
                .zip(private_instantiated.into_iter().zip(file_type_roots)),
        ),
    ) {
        let source = &project.sources[file];
        let p_type_digests = expand_type_closure(roots);
        let file_digest = contract_digest(&PrivateSourceContract {
            imports: &source.imports,
            statics: p_statics,
            constants: p_constants,
            records: p_records,
            enumerations: p_enums,
            interfaces: p_interfaces,
            methods: p_methods,
            schemas: p_schemas,
            generated_records: p_gen_records,
            resolved_statics: p_resolved_statics,
            functions: p_functions,
            instantiated: p_instantiated,
            type_digests: p_type_digests,
        });
        files.insert(source.logical.clone(), file_digest);
    }

    ContractFingerprint { shared, files }
}

fn compute_type_digests(types: &Types, project: &Project) -> HashMap<Key, String> {
    let by_key: HashMap<Key, &Definition> = types.definitions.iter().map(|d| (d.key, d)).collect();
    let mut memo = HashMap::with_capacity(types.definitions.len());
    let mut visiting = HashSet::new();
    for def in &types.definitions {
        let _ = compute_one_type_digest(def.key, &by_key, project, &mut memo, &mut visiting);
    }
    memo
}

fn compute_one_type_digest(
    key: Key,
    by_key: &HashMap<Key, &Definition>,
    project: &Project,
    memo: &mut HashMap<Key, String>,
    visiting: &mut HashSet<Key>,
) -> String {
    if let Some(existing) = memo.get(&key) {
        return existing.clone();
    }
    if !visiting.insert(key) {
        return crate::codec::digest(&("cycle", key)).expect("cycle key serializes");
    }
    let result = if let Some(def) = by_key.get(&key) {
        let mut hasher = crate::codec::Hasher::new();
        let _ = hasher.feed_strip_locations(&(def.key, def.representation, &def.name));
        match &def.shape {
            &Shape::Record {
                local,
                file,
                ref fields,
                tuple,
                resource,
            } => {
                let logical = project.sources.get(file).map_or("", |s| s.logical.as_str());
                let _ = hasher
                    .feed_strip_locations(&("record", local, logical, fields, tuple, resource));
            }
            other => {
                let _ = hasher.feed_strip_locations(other);
            }
        }
        let mut children = Vec::new();
        shape_children(&def.shape, &mut children);
        for ty in children {
            if let Type::Aggregate(child) = ty {
                let child_digest = compute_one_type_digest(child, by_key, project, memo, visiting);
                let _ = hasher.feed(&child_digest);
            }
        }
        hasher.finish()
    } else {
        crate::codec::digest(&("missing", key)).expect("missing key serializes")
    };
    visiting.remove(&key);
    memo.insert(key, result.clone());
    result
}

pub(crate) fn shape_children(shape: &Shape, out: &mut Vec<Type>) {
    match shape {
        Shape::Interior(_)
        | Shape::HostOs(_)
        | Shape::Net(_)
        | Shape::Cancellation(_)
        | Shape::Memory(_)
        | Shape::SmallCString(_) => {}
        Shape::Sync(kind) => match kind {
            crate::sync::Kind::Mutex
            | crate::sync::Kind::RwLock
            | crate::sync::Kind::Condvar
            | crate::sync::Kind::Thread => {}
            crate::sync::Kind::MutexValue(inner)
            | crate::sync::Kind::MutexGuard(inner)
            | crate::sync::Kind::RwLockValue(inner)
            | crate::sync::Kind::RwReadGuard(inner)
            | crate::sync::Kind::RwWriteGuard(inner)
            | crate::sync::Kind::SpinLock(inner)
            | crate::sync::Kind::SpinGuard(inner)
            | crate::sync::Kind::Arc(inner)
            | crate::sync::Kind::JoinHandle(inner)
            | crate::sync::Kind::ScopedThread(inner) => out.push(*inner),
        },
        Shape::Task { task, .. } => {
            out.extend_from_slice(&task.parameters);
            out.push(task.result);
        }
        Shape::Closure(closure) => {
            out.extend_from_slice(&closure.captures);
            out.extend_from_slice(&closure.parameters);
            out.push(closure.result);
        }
        Shape::View(view) => {
            out.extend_from_slice(&view.associated);
            for method in &view.methods {
                out.extend_from_slice(&method.parameters);
                out.push(method.result);
            }
        }
        Shape::OwnedView(inner)
        | Shape::RawPtr(inner)
        | Shape::Slice { element: inner, .. }
        | Shape::Array { element: inner, .. }
        | Shape::Reference { inner, .. } => {
            out.push(*inner);
        }
        Shape::Object { element, .. } => out.push(*element),
        Shape::Map { key, value } => {
            out.push(*key);
            out.push(*value);
        }
        Shape::Callback { parameters, result } => {
            out.extend_from_slice(parameters);
            out.push(*result);
        }
        Shape::Record { fields, .. } => {
            for field in fields {
                out.push(field.ty);
            }
        }
        Shape::Tuple(elements) => out.extend_from_slice(elements),
        Shape::Enumeration { variants, .. } => {
            for variant in variants {
                if let Some(payload) = variant.payload {
                    out.push(payload);
                }
            }
        }
    }
}

fn contract_digest(value: &impl Serialize) -> String {
    crate::codec::digest_strip_locations(value)
        .expect("semantic contract inputs have infallible binary encodings")
}

pub(super) fn symbol(project: &Project, file: usize, function: &crate::syntax::Function) -> String {
    if function.boundary.is_some() {
        return function
            .link_name
            .clone()
            .unwrap_or_else(|| function.name.text.clone());
    }
    let source = &project.sources[file];
    let identity = if function.visibility == Visibility::Private {
        &source.logical
    } else {
        &source.module
    };
    crate::project::symbol(&format!("{identity}\0{}", function.name.text))
}

fn digest(value: &impl Serialize) -> String {
    crate::codec::digest(value).expect("semantic cache inputs have infallible binary encodings")
}

fn body_input(function: &crate::syntax::Function) -> String {
    // Express token locations relative to the function header so adding lines
    // or declarations above an unchanged function preserves its body digest.
    crate::codec::digest_relative_tokens(function, function.name.offset)
        .expect("function AST has infallible binary encoding")
}

fn is_abstract_task(types: &Types, ty: Type) -> bool {
    let Type::Aggregate(key) = ty else {
        return false;
    };
    if let Some(def) = types.definitions.iter().find(|d| d.key == key)
        && let Shape::Task { task, .. } = &def.shape
    {
        return task.function.starts_with("$abstract_task_");
    }
    types
        .abstract_tasks
        .get(&key)
        .is_some_and(|task| task.function.starts_with("$abstract_task_"))
}

pub(crate) fn dependencies(program: &Program, function: &Function) -> Vec<Edge> {
    let types_by_key: HashMap<Key, &Definition> = program
        .types
        .definitions
        .iter()
        .map(|def| (def.key, def))
        .collect();
    let mut task_fn_to_symbol: HashMap<&str, &str> = HashMap::new();
    for other in &program.functions {
        if let Some(Type::Aggregate(key)) = other.task
            && let Some(def) = types_by_key.get(&key)
            && let Shape::Task { task, .. } = &def.shape
        {
            task_fn_to_symbol.insert(task.function.as_str(), other.symbol.as_str());
        }
    }

    let mut found = BTreeSet::new();
    let mut visited_types = HashSet::new();
    let mut observe_type = |ty: Type, out: &mut BTreeSet<Edge>| {
        let mut stack = match ty {
            Type::Aggregate(key) => vec![key],
            _ => Vec::new(),
        };
        while let Some(key) = stack.pop() {
            if !visited_types.insert(key) {
                continue;
            }
            if let Some(def) = types_by_key.get(&key) {
                if let Shape::Task { task, .. } = &def.shape
                    && let Some(&sym) = task_fn_to_symbol.get(task.function.as_str())
                    && sym != function.symbol
                {
                    out.insert(Edge {
                        target: sym.to_owned(),
                        kind: EdgeKind::AsyncContract,
                    });
                }
                let mut children = Vec::new();
                shape_children(&def.shape, &mut children);
                for child in children {
                    if let Type::Aggregate(child_key) = child {
                        stack.push(child_key);
                    }
                }
            }
        }
    };

    for (_, ty) in &function.parameters {
        observe_type(*ty, &mut found);
    }
    observe_type(function.result, &mut found);
    if let Some(task) = function.task {
        observe_type(task, &mut found);
    }

    statements(
        &function.body,
        false,
        program,
        &mut observe_type,
        &mut found,
        &mut |id, kind, out| {
            if let Some(target) = program.functions.get(id) {
                out.insert(Edge {
                    target: target.symbol.clone(),
                    kind,
                });
            }
        },
    );
    found.into_iter().collect()
}

#[cfg(feature = "host")]
pub(crate) fn references_function(
    program: &Program,
    caller: &Function,
    targets: &BTreeSet<usize>,
) -> bool {
    let mut references = false;
    statements(
        &caller.body,
        false,
        program,
        &mut |_, _| {},
        &mut BTreeSet::new(),
        &mut |id, _, _| references |= targets.contains(&id),
    );
    references
}

fn statements(
    body: &[S],
    comptime: bool,
    program: &Program,
    observe_type: &mut impl FnMut(Type, &mut BTreeSet<Edge>),
    out: &mut BTreeSet<Edge>,
    visit: &mut impl FnMut(usize, EdgeKind, &mut BTreeSet<Edge>),
) {
    for statement in body {
        match statement {
            S::Local(_, value) | S::Expression(value) => {
                expression(value, comptime, program, observe_type, out, visit);
            }
            S::Uninitialized(_, ty) => observe_type(*ty, out),
            S::Break(_) | S::Continue(_) | S::VerificationBarrier(..) => {}
            S::Return { value, cleanup, .. } => {
                if let Some(value) = value {
                    expression(value, comptime, program, observe_type, out, visit);
                }
                statements(&cleanup.normal, comptime, program, observe_type, out, visit);
                statements(&cleanup.error, comptime, program, observe_type, out, visit);
            }
            S::If(value, yes, no) => {
                expression(value, comptime, program, observe_type, out, visit);
                statements(yes, comptime, program, observe_type, out, visit);
                statements(no, comptime, program, observe_type, out, visit);
            }
            S::While {
                condition, body, ..
            } => {
                expression(condition, comptime, program, observe_type, out, visit);
                statements(body, comptime, program, observe_type, out, visit);
            }
            S::For {
                start, end, body, ..
            } => {
                expression(start, comptime, program, observe_type, out, visit);
                expression(end, comptime, program, observe_type, out, visit);
                statements(body, comptime, program, observe_type, out, visit);
            }
            S::Block(body) | S::Unsafe(body) => {
                statements(body, comptime, program, observe_type, out, visit);
            }
            S::Match { value, arms, .. } => {
                expression(value, comptime, program, observe_type, out, visit);
                for arm in arms {
                    for (_, _, ty) in &arm.bindings {
                        observe_type(*ty, out);
                    }
                    if let Some(guard) = &arm.guard {
                        expression(guard, comptime, program, observe_type, out, visit);
                    }
                    statements(&arm.body, comptime, program, observe_type, out, visit);
                    if let Some(tail) = &arm.tail {
                        expression(tail, comptime, program, observe_type, out, visit);
                    }
                    statements(&arm.cleanup, comptime, program, observe_type, out, visit);
                }
            }
        }
    }
}

fn expression(
    value: &Expression,
    comptime: bool,
    program: &Program,
    observe_type: &mut impl FnMut(Type, &mut BTreeSet<Edge>),
    out: &mut BTreeSet<Edge>,
    visit: &mut impl FnMut(usize, EdgeKind, &mut BTreeSet<Edge>),
) {
    observe_type(value.ty, out);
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
                out,
            );
            for argument in args {
                expression(argument, comptime, program, observe_type, out, visit);
            }
            if let E::ClosureCall { environment, .. } = &value.kind {
                expression(environment, comptime, program, observe_type, out, visit);
            }
        }
        E::TaskCreate(id, args) => {
            if !is_abstract_task(&program.types, value.ty) {
                visit(*id, EdgeKind::AsyncContract, out);
            }
            for argument in args {
                expression(argument, comptime, program, observe_type, out, visit);
            }
        }
        E::FunctionPointer(id) => visit(*id, EdgeKind::Call, out),
        E::View { data, methods } => {
            for &id in methods {
                visit(id, EdgeKind::Call, out);
            }
            expression(data, comptime, program, observe_type, out, visit);
        }
        E::OwnView {
            data,
            view,
            methods,
            release,
        } => {
            observe_type(*view, out);
            for &id in methods {
                visit(id, EdgeKind::Call, out);
            }
            visit(*release, EdgeKind::Call, out);
            expression(data, comptime, program, observe_type, out, visit);
        }
        E::CallbackCall { callee, arguments } => {
            expression(callee, comptime, program, observe_type, out, visit);
            for argument in arguments {
                expression(argument, comptime, program, observe_type, out, visit);
            }
        }
        E::Comptime(inner, _) => expression(inner, true, program, observe_type, out, visit),
        E::Permission { ty, value, .. } => {
            observe_type(*ty, out);
            expression(value, comptime, program, observe_type, out, visit);
        }
        E::Await(value)
        | E::BorrowView(value)
        | E::ReleaseView(value)
        | E::Not(value)
        | E::Unary(_, value)
        | E::Convert(_, _, value)
        | E::ConvertedLiteral(_, value, _, _)
        | E::Repeat(value, _)
        | E::Field(value, _)
        | E::Borrow(value)
        | E::BorrowTemp(value)
        | E::OrderTest(_, value)
        | E::Deref(value)
        | E::Discard(value)
        | E::Reference(value, _)
        | E::Variant(_, Some(value))
        | E::TestExpect(value, _) => {
            expression(value, comptime, program, observe_type, out, visit);
        }
        E::DynamicCall {
            view, arguments, ..
        } => {
            expression(view, comptime, program, observe_type, out, visit);
            for argument in arguments {
                expression(argument, comptime, program, observe_type, out, visit);
            }
        }
        E::Cpu(_, values, _)
        | E::Interior(_, values)
        | E::HostOs(_, values)
        | E::Net(_, values)
        | E::ScopedTasks(values)
        | E::Cancellation(_, values)
        | E::Task(_, values)
        | E::Closure(values)
        | E::Numeric(_, values)
        | E::Memory(_, values) => {
            for value in values {
                expression(value, comptime, program, observe_type, out, visit);
            }
        }
        E::Sync(op, values) => {
            if let crate::sync::Operation::SpawnClosure { function, .. } = op {
                visit(*function, EdgeKind::Call, out);
            }
            for value in values {
                expression(value, comptime, program, observe_type, out, visit);
            }
        }
        E::Binary(_, left, right)
        | E::Assign(left, right)
        | E::CompoundAssign(_, left, right)
        | E::Index(left, right, _)
        | E::SliceIndex(left, right)
        | E::RawPtrIndex(left, right) => {
            expression(left, comptime, program, observe_type, out, visit);
            expression(right, comptime, program, observe_type, out, visit);
        }
        E::Aggregate(fields) => {
            for (_, field) in fields {
                expression(field, comptime, program, observe_type, out, visit);
            }
        }
        E::If {
            condition, yes, no, ..
        } => {
            expression(condition, comptime, program, observe_type, out, visit);
            statements(&yes.statements, comptime, program, observe_type, out, visit);
            if let Some(tail) = &yes.tail {
                expression(tail, comptime, program, observe_type, out, visit);
            }
            statements(&yes.cleanup, comptime, program, observe_type, out, visit);
            statements(&no.statements, comptime, program, observe_type, out, visit);
            if let Some(tail) = &no.tail {
                expression(tail, comptime, program, observe_type, out, visit);
            }
            statements(&no.cleanup, comptime, program, observe_type, out, visit);
        }
        E::Match { value, arms, .. } => {
            expression(value, comptime, program, observe_type, out, visit);
            for arm in arms {
                for (_, _, ty) in &arm.bindings {
                    observe_type(*ty, out);
                }
                if let Some(guard) = &arm.guard {
                    expression(guard, comptime, program, observe_type, out, visit);
                }
                statements(&arm.body, comptime, program, observe_type, out, visit);
                if let Some(tail) = &arm.tail {
                    expression(tail, comptime, program, observe_type, out, visit);
                }
                statements(&arm.cleanup, comptime, program, observe_type, out, visit);
            }
        }
        E::Try(value, ty, cleanup, _) => {
            observe_type(*ty, out);
            expression(value, comptime, program, observe_type, out, visit);
            statements(cleanup, comptime, program, observe_type, out, visit);
        }
        E::PointerSentinel(_)
        | E::Bool(_)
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

fn shift_offset(offset: &mut usize, delta: i64) -> bool {
    if delta == 0 {
        return true;
    }
    let Ok(current) = i64::try_from(*offset) else {
        return false;
    };
    let Some(shifted) = current.checked_add(delta) else {
        return false;
    };
    let Ok(next) = usize::try_from(shifted) else {
        return false;
    };
    *offset = next;
    true
}

fn remap_id(slot: &mut usize, map: &[Option<usize>]) -> bool {
    let Some(next) = map.get(*slot).copied().flatten() else {
        return false;
    };
    *slot = next;
    true
}

fn remap_and_rebase_function(
    function: &mut Function,
    previous_types: &Types,
    fn_id_map: &[Option<usize>],
    static_id_map: &[Option<usize>],
    delta: i64,
) -> bool {
    shift_offset(&mut function.offset, delta)
        && remap_and_rebase_statements(
            &mut function.body,
            previous_types,
            fn_id_map,
            static_id_map,
            delta,
        )
}

fn remap_and_rebase_statements(
    body: &mut [S],
    previous_types: &Types,
    fn_id_map: &[Option<usize>],
    static_id_map: &[Option<usize>],
    delta: i64,
) -> bool {
    for statement in body {
        match statement {
            S::VerificationBarrier(_, offset) => {
                if !shift_offset(offset, delta) {
                    return false;
                }
            }
            S::Local(_, value) | S::Expression(value) => {
                if !remap_and_rebase_expression(
                    value,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) {
                    return false;
                }
            }
            S::Uninitialized(_, _) | S::Break(_) | S::Continue(_) => {}
            S::Return { value, cleanup, .. } => {
                if let Some(value) = value
                    && !remap_and_rebase_expression(
                        value,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                {
                    return false;
                }
                if !remap_and_rebase_statements(
                    &mut cleanup.normal,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) || !remap_and_rebase_statements(
                    &mut cleanup.error,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) {
                    return false;
                }
            }
            S::If(value, yes, no) => {
                if !remap_and_rebase_expression(
                    value,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) || !remap_and_rebase_statements(
                    yes,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) || !remap_and_rebase_statements(
                    no,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) {
                    return false;
                }
            }
            S::While {
                condition, body, ..
            } => {
                if !remap_and_rebase_expression(
                    condition,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) || !remap_and_rebase_statements(
                    body,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) {
                    return false;
                }
            }
            S::For {
                start, end, body, ..
            } => {
                if !remap_and_rebase_expression(
                    start,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) || !remap_and_rebase_expression(
                    end,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) || !remap_and_rebase_statements(
                    body,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) {
                    return false;
                }
            }
            S::Block(body) | S::Unsafe(body) => {
                if !remap_and_rebase_statements(
                    body,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) {
                    return false;
                }
            }
            S::Match { value, arms, .. } => {
                if !remap_and_rebase_expression(
                    value,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                ) {
                    return false;
                }
                for arm in arms {
                    if let Some(guard) = &mut arm.guard
                        && !remap_and_rebase_expression(
                            guard,
                            previous_types,
                            fn_id_map,
                            static_id_map,
                            delta,
                        )
                    {
                        return false;
                    }
                    if !remap_and_rebase_statements(
                        &mut arm.body,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    ) {
                        return false;
                    }
                    if let Some(tail) = &mut arm.tail
                        && !remap_and_rebase_expression(
                            tail,
                            previous_types,
                            fn_id_map,
                            static_id_map,
                            delta,
                        )
                    {
                        return false;
                    }
                    if !remap_and_rebase_statements(
                        &mut arm.cleanup,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    ) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn remap_and_rebase_expression(
    value: &mut Expression,
    previous_types: &Types,
    fn_id_map: &[Option<usize>],
    static_id_map: &[Option<usize>],
    delta: i64,
) -> bool {
    if let Some(offset) = &mut value.source_offset
        && !shift_offset(offset, delta)
    {
        return false;
    }
    let ty = value.ty;
    match &mut value.kind {
        E::Static(id) => remap_id(id, static_id_map),
        E::Call(id, args) => {
            remap_id(id, fn_id_map)
                && args.iter_mut().all(|arg| {
                    remap_and_rebase_expression(
                        arg,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                })
        }
        E::ClosureCall {
            function,
            environment,
            arguments,
        } => {
            remap_id(function, fn_id_map)
                && remap_and_rebase_expression(
                    environment,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
                && arguments.iter_mut().all(|arg| {
                    remap_and_rebase_expression(
                        arg,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                })
        }
        E::TaskCreate(id, args) => {
            if let Some(next) = fn_id_map.get(*id).copied().flatten() {
                *id = next;
            } else if is_abstract_task(previous_types, ty) {
                *id = 0;
            } else {
                return false;
            }
            args.iter_mut().all(|arg| {
                remap_and_rebase_expression(arg, previous_types, fn_id_map, static_id_map, delta)
            })
        }
        E::FunctionPointer(id) => remap_id(id, fn_id_map),
        E::View { data, methods } => {
            methods.iter_mut().all(|id| remap_id(id, fn_id_map))
                && remap_and_rebase_expression(
                    data,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::OwnView {
            data,
            methods,
            release,
            ..
        } => {
            methods.iter_mut().all(|id| remap_id(id, fn_id_map))
                && remap_id(release, fn_id_map)
                && remap_and_rebase_expression(
                    data,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::CallbackCall { callee, arguments } => {
            remap_and_rebase_expression(callee, previous_types, fn_id_map, static_id_map, delta)
                && arguments.iter_mut().all(|arg| {
                    remap_and_rebase_expression(
                        arg,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                })
        }
        E::Comptime(inner, offset) => {
            shift_offset(offset, delta)
                && remap_and_rebase_expression(
                    inner,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::Permission { offset, value, .. } => {
            shift_offset(offset, delta)
                && remap_and_rebase_expression(
                    value,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::Cpu(_, values, offset) => {
            shift_offset(offset, delta)
                && values.iter_mut().all(|v| {
                    remap_and_rebase_expression(v, previous_types, fn_id_map, static_id_map, delta)
                })
        }
        E::Sync(op, values) => {
            let op_ok = match op {
                crate::sync::Operation::SpawnClosure {
                    function, offset, ..
                } => remap_id(function, fn_id_map) && shift_offset(offset, delta),
                _ => true,
            };
            op_ok
                && values.iter_mut().all(|v| {
                    remap_and_rebase_expression(v, previous_types, fn_id_map, static_id_map, delta)
                })
        }
        E::Await(inner)
        | E::BorrowView(inner)
        | E::ReleaseView(inner)
        | E::Not(inner)
        | E::Unary(_, inner)
        | E::Convert(_, _, inner)
        | E::ConvertedLiteral(_, inner, _, _)
        | E::Repeat(inner, _)
        | E::Field(inner, _)
        | E::Borrow(inner)
        | E::BorrowTemp(inner)
        | E::OrderTest(_, inner)
        | E::Deref(inner)
        | E::Discard(inner)
        | E::Reference(inner, _)
        | E::Variant(_, Some(inner))
        | E::TestExpect(inner, _) => {
            remap_and_rebase_expression(inner, previous_types, fn_id_map, static_id_map, delta)
        }
        E::DynamicCall {
            view, arguments, ..
        } => {
            remap_and_rebase_expression(view, previous_types, fn_id_map, static_id_map, delta)
                && arguments.iter_mut().all(|arg| {
                    remap_and_rebase_expression(
                        arg,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                })
        }
        E::Interior(_, values)
        | E::HostOs(_, values)
        | E::Net(_, values)
        | E::ScopedTasks(values)
        | E::Cancellation(_, values)
        | E::Task(_, values)
        | E::Closure(values)
        | E::Numeric(_, values)
        | E::Memory(_, values) => values.iter_mut().all(|v| {
            remap_and_rebase_expression(v, previous_types, fn_id_map, static_id_map, delta)
        }),
        E::Index(left, right, site) => {
            shift_offset(&mut site.offset, delta)
                && remap_and_rebase_expression(
                    left,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
                && remap_and_rebase_expression(
                    right,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::Binary(_, left, right)
        | E::Assign(left, right)
        | E::CompoundAssign(_, left, right)
        | E::SliceIndex(left, right)
        | E::RawPtrIndex(left, right) => {
            remap_and_rebase_expression(left, previous_types, fn_id_map, static_id_map, delta)
                && remap_and_rebase_expression(
                    right,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::Aggregate(fields) => fields.iter_mut().all(|(_, field)| {
            remap_and_rebase_expression(field, previous_types, fn_id_map, static_id_map, delta)
        }),
        E::If {
            condition, yes, no, ..
        } => {
            remap_and_rebase_expression(condition, previous_types, fn_id_map, static_id_map, delta)
                && remap_and_rebase_statements(
                    &mut yes.statements,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
                && yes.tail.as_mut().is_none_or(|tail| {
                    remap_and_rebase_expression(
                        tail,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                })
                && remap_and_rebase_statements(
                    &mut yes.cleanup,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
                && remap_and_rebase_statements(
                    &mut no.statements,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
                && no.tail.as_mut().is_none_or(|tail| {
                    remap_and_rebase_expression(
                        tail,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                })
                && remap_and_rebase_statements(
                    &mut no.cleanup,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::Match { value, arms, .. } => {
            remap_and_rebase_expression(value, previous_types, fn_id_map, static_id_map, delta)
                && arms.iter_mut().all(|arm| {
                    arm.guard.as_mut().is_none_or(|guard| {
                        remap_and_rebase_expression(
                            guard,
                            previous_types,
                            fn_id_map,
                            static_id_map,
                            delta,
                        )
                    }) && remap_and_rebase_statements(
                        &mut arm.body,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    ) && arm.tail.as_mut().is_none_or(|tail| {
                        remap_and_rebase_expression(
                            tail,
                            previous_types,
                            fn_id_map,
                            static_id_map,
                            delta,
                        )
                    }) && remap_and_rebase_statements(
                        &mut arm.cleanup,
                        previous_types,
                        fn_id_map,
                        static_id_map,
                        delta,
                    )
                })
        }
        E::Try(inner, _, cleanup, _) => {
            remap_and_rebase_expression(inner, previous_types, fn_id_map, static_id_map, delta)
                && remap_and_rebase_statements(
                    cleanup,
                    previous_types,
                    fn_id_map,
                    static_id_map,
                    delta,
                )
        }
        E::PointerSentinel(_)
        | E::Bool(_)
        | E::Integer(_)
        | E::Float(_)
        | E::String(_)
        | E::Void
        | E::Local(_)
        | E::Yield
        | E::Variant(_, None) => true,
    }
}

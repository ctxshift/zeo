use super::{
    Checker, Diagnostic, Function, HashMap, HashSet, Program, Project, Result, SemanticState, Type,
    Visibility, borrow, flow, incremental, lifetimes, symbol, syntax,
};
use std::collections::BTreeSet;

#[derive(Clone)]
pub(super) struct Signature {
    pub(super) task: Option<Type>,
    pub(super) boundary: Option<syntax::Boundary>,
    pub(super) unsafe_call: bool,
    pub(super) id: usize,
    pub(super) parameters: Vec<Type>,
    pub(super) result: Type,
    pub(super) file: usize,
    pub(super) offset: usize,
    pub(super) parameter_offsets: Vec<usize>,
    pub(super) lifetimes: lifetimes::Contract,
    pub(super) associated_constant: super::comptime_values::AssociatedConstantValue,
}

pub(crate) struct ResolvedSignature {
    pub file: usize,
    pub offset: usize,
    pub parameters: Vec<String>,
    pub result: String,
}

pub(super) fn check_expanded_collect(
    project: &Project,
    mut types: crate::aggregate::Types,
    mut resolved: Option<&mut Vec<ResolvedSignature>>,
    previous: Option<SemanticState>,
    validate_artifact: bool,
    abstract_comptime_params: Option<&super::AbstractComptimeParams>,
) -> std::result::Result<(Program, incremental::ContractFingerprint), crate::diagnostics::Failure> {
    let mut nominal_keys = HashMap::new();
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
            let ty = types
                .named(project, file, &record.name)
                .map_err(|e| source.diagnostic(e))?;
            if let Type::Aggregate(key) = ty {
                nominal_keys.insert(key, (file, record.visibility));
            }
        }
        for enumeration in &source.unit.enumerations {
            if !enumeration.generics.is_empty() || !enumeration.lifetimes.is_empty() {
                continue;
            }
            let ty = types
                .named(project, file, &enumeration.name)
                .map_err(|e| source.diagnostic(e))?;
            if let Type::Aggregate(key) = ty {
                nominal_keys.insert(key, (file, enumeration.visibility));
            }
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
            let previous = previous.or_else(|| if function.visibility == Visibility::Private { None } else {
                shared.insert((source.module.clone(), function.name.text.clone()), (file, function.name.offset))
            });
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
            let result = types.resolve(project, file, &function.result)?;
            let associated_constant = if function.associated_constant {
                if function.signature_only {
                    Some(None)
                } else {
                    Some(Some(super::comptime_values::associated_literal(function, result)?))
                }
            } else {
                None
            };
            Ok(Signature {
                task: if function.asynchronous {Some(types.task_type(project,file,&function.name,crate::tasks::Kind::Value)?)} else {None},
                boundary: function.boundary,
                unsafe_call: function.unsafe_call,
                lifetimes: lifetimes::Contract::check(project, file, &mut types, function)?,
                id,
                parameters,
                result,
                associated_constant,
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
    let executable = project.kind == crate::config::ArtifactKind::Executable
        || (project.kind == crate::config::ArtifactKind::Component
            && project
                .settings
                .world
                .as_deref()
                .and_then(crate::config::command_world_version)
                .is_some());
    let (main, test_cases) = if project.test_harness.is_empty() {
        let entries: Vec<_> = declarations
            .iter()
            .enumerate()
            .filter(|(_, (file, function))| {
                project.sources[*file].module == project.entry && function.name.text == "main"
            })
            .map(|(id, _)| id)
            .collect();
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
        (main, Vec::new())
    } else {
        let mut test_cases = Vec::with_capacity(project.test_harness.len());
        for index in 0..project.test_harness.len() {
            let expected = format!("__zeo_test_case_{index}");
            let matches: Vec<_> = declarations
                .iter()
                .enumerate()
                .filter(|(_, (file, function))| {
                    project.sources[*file].module == project.entry && function.name.text == expected
                })
                .map(|(id, _)| id)
                .collect();
            if matches.len() != 1 {
                return Err(project.sources[0].diagnostic(Diagnostic::new(
                    0,
                    format!("missing test harness case '{expected}'"),
                )));
            }
            let id = matches[0];
            if validate_artifact
                && executable
                && (!signatures[id].parameters.is_empty()
                    || (signatures[id].result != Type::I32
                        && types.result_parts(signatures[id].result)
                            != Some((Type::Void, Type::I32)))
                    || signatures[id].task.is_some())
            {
                return Err(
                    project.sources[declarations[id].0].diagnostic(Diagnostic::new(
                        declarations[id].1.name.offset,
                        "test harness case must be fn () -> Result<void, i32>",
                    )),
                );
            }
            test_cases.push(id);
        }
        (None, test_cases)
    };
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
        incremental::contract_fingerprint(
            project,
            &types,
            &nominal_keys,
            &statics,
            &declarations,
            &signatures,
            main,
            &test_cases,
        )
    };
    let mut plan = {
        let _phase = crate::metrics::phase("semantic_plan");
        incremental::Plan::new(previous, project, &contract, &declarations, &statics)
    };
    plan.merge_types(&mut types);
    let function_constants: Vec<_> = signatures
        .iter()
        .map(|signature| signature.associated_constant.clone())
        .collect();
    let mut checked = Vec::new();
    let mut dispatch_bindings = HashMap::new();
    for (function_id, &(file, function)) in declarations.iter().enumerate() {
        let source = &project.sources[file];
        if let Some(reused) = plan.take_reused(function_id, file, function.name.offset) {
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
                    inline: function.inline,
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
                    contracts: Vec::new(),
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
                        || crate::project::paired_private_access(project, file, other_file)
                    {
                        visible.insert(other.name.text.clone(), signatures[id].clone());
                    } else {
                        let hint = if crate::project::is_law_sidecar(&source.path) {
                            "move the law to the defining file or its paired _law.zeo file"
                        } else {
                            "file-private functions can only be called from their defining file or its paired _test.zeo unit test; move this test next to the declaration or expose a public API for integration tests"
                        };
                        forbidden.insert(
                            other.name.text.clone(),
                            (
                                format!("function '{}' is not visible: {hint}", other.name.text),
                                other_file,
                                other.name.offset,
                                "private function declared here".into(),
                            ),
                        );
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
        let is_harness_case = !project.test_harness.is_empty()
            && source.module == project.entry
            && function.name.text.starts_with("__zeo_test_case_");
        let signature = &visible[&function.name.text];
        let body = (|| -> Result<Function> {
            let mut checker = Checker {
                statics: &statics,
                asynchronous: function.asynchronous,
                methods: methods.clone(),
                dispatch_bindings: &mut dispatch_bindings,
                types: &mut types,
                file,
                flow: flow::State::default(),
                borrowed: HashMap::new(),
                loans: HashMap::new(),
                variant_loans: HashMap::new(),
                field_loans: HashMap::new(),
                joined_loans: HashMap::new(),
                derived_loans: HashMap::new(),
                next_loan: 0,
                active_bindings: BTreeSet::default(),
                live_names: BTreeSet::default(),
                pinned_bindings: BTreeSet::default(),
                temporary_loans: Vec::new(),
                protected_loans: Vec::new(),
                cleanups: Vec::new(),
                deferred_referent_loans: HashMap::new(),
                in_deferred: false,
                validating_deferred: false,
                deferred_binding_start: None,
                deferred_loan_start: None,
                pending_values: Vec::new(),
                checking_unreachable: false,
                folded_verification_barriers: Vec::new(),
                unsafe_depth: 0,
                deferred_moves: Vec::new(),
                lifetimes: signature.lifetimes.clone(),
                binding_lifetimes: HashMap::new(),
                project,
                signatures: &visible,
                forbidden: &forbidden,
                scopes: vec![HashMap::new()],
                constant_values: HashMap::new(),
                abstract_validation: abstract_comptime_params.is_some(),
                abstract_comptime_locals: HashSet::new(),
                function_constants: &function_constants,
                next_local: 0,
                result: signature.result,
                result_offset: function.result.token.offset,
                loops: Vec::new(),
                loop_boundary: 0,
                next_loop_id: 0,
                dispatch_depth: 0,
                numeric_builtins: source
                    .imports
                    .get("num")
                    .is_none_or(|module| module.starts_with("builtin:")),
                test_entry: (project.test_entry.is_some()
                    && source.module == project.entry
                    && function.name.text == "main")
                    || is_harness_case
                    || function.name.text.starts_with("$test_case_"),
            };
            let abstract_parameters = abstract_comptime_params
                .and_then(|params| params.get(&(file, function.name.text.clone())));
            let mut parameters = Vec::new();
            for ((name, token), &ty) in function.parameters.iter().zip(&signature.parameters) {
                let id = checker.bind(name, ty, false, token.token.offset)?;
                if abstract_parameters.is_some_and(|names| names.contains(&name.text)) {
                    checker.abstract_comptime_locals.insert(id);
                }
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
                            split_path: Vec::new(),
                            shared: false,
                        }],
                        mutable,
                        BTreeSet::default(),
                    );
                    checker.borrowed.insert(id, loan);
                    checker.active_bindings.insert(id);
                }
                parameters.push((id, ty));
            }
            let contracts =
                super::contracts::check(function, &signature.parameters, signature.result)?;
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
                inline: function.inline,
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
                private: !is_harness_case && function.visibility == Visibility::Private,
                public: function.visibility == Visibility::Public,
                specialization: function.name.text.starts_with("$specialize_")
                    || function.generator.is_some(),
                generated: function.generator.is_some(),
                parameters,
                result: signature.result,
                contracts,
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
            test_cases,
            dispatch_bindings,
        },
        contract,
    ))
}

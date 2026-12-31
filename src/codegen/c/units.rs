use super::{E, Emitter, Expression, Program, S, Type, c_type, dynamic, signature, tasks, types};
use crate::check::ReturnMode;

pub struct Unit {
    pub threads: bool,
    pub identity: String,
    pub specialization: bool,
    pub code: String,
    pub cached_digest: Option<String>,
    pub floating: bool,
    pub net: bool,
    pub dl: bool,
}

mod test_selection;
pub(crate) use test_selection::equivalent_test_selection;

impl Unit {
    pub fn digest(&self) -> String {
        self.cached_digest
            .clone()
            .unwrap_or_else(|| crate::fingerprint::bytes(self.code.as_bytes()))
    }
}

pub(super) struct SourceMapping {
    path: String,
    newlines: Vec<usize>,
    report_panic_location: bool,
}

impl SourceMapping {
    fn new(source: &crate::project::Source, report_panic_location: bool) -> Self {
        Self {
            path: mapping_path(source),
            newlines: source
                .text
                .match_indices('\n')
                .map(|(offset, _)| offset)
                .collect(),
            report_panic_location: report_panic_location
                && !source.cpp_generated
                && !source.wit_generated,
        }
    }

    pub(super) fn line(&self, offset: usize) -> usize {
        self.newlines.partition_point(|&newline| newline < offset) + 1
    }

    pub(super) fn directive(&self, offset: usize) -> String {
        format!("#line {} \"{}\"\n", self.line(offset), self.path)
    }

    pub(super) fn panic_path(&self) -> Option<&str> {
        self.report_panic_location
            .then(|| self.path.strip_prefix("workspace/").unwrap_or(&self.path))
    }
}

fn mapping_path(source: &crate::project::Source) -> String {
    let path = if let Some(relative) = &source.line_mapping_path {
        let path = relative.to_string_lossy();
        if cfg!(windows) {
            path.replace('\\', "/")
        } else {
            path.into_owned()
        }
    } else {
        std::path::absolute(&source.path)
            .unwrap_or_else(|_| source.path.clone())
            .to_string_lossy()
            .into_owned()
    };
    path.replace('\\', "\\\\")
        .replace('"', "\\\"")
        // Separate question marks before the C preprocessor can form a trigraph.
        .replace("??", "\\077\\077")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

#[derive(Default)]
pub(super) struct Features {
    pub(super) located_panic: bool,
    pub(super) statics: std::collections::BTreeSet<usize>,
    pub(super) threads: bool,
    pub(super) atomic: bool,
    pub(super) sync: bool,
    pub(super) thread_entries: Vec<(usize, Type, Type)>,
    pub(super) host_os: bool,
    pub(super) dl: bool,
    pub(super) net: bool,
    pub(super) frames: std::collections::BTreeSet<usize>,
    pub(super) tables: Vec<dynamic::Table>,
    pub(super) releases: std::collections::BTreeSet<usize>,
    pub(super) memory: bool,
    pub(super) exec: bool,
    pub(super) heap: bool,
    pub(super) buffer_ops: bool,
    pub(super) map: bool,
    pub(super) text: bool,
    pub(super) text_heap: bool,
    pub(super) text_release: bool,
    pub(super) small_text_release: bool,
    pub(super) utf8: bool,
    pub(super) ascii: bool,
    pub(super) search: bool,
    pub(super) bitops: bool,
    pub(super) decimal: bool,
    pub(super) indices: bool,
    pub(super) floating: bool,
    pub(super) conversions: bool,
    pub(super) callback_call: bool,
    pub(super) pointer_sentinel: bool,
    pub(super) callback_targets: std::collections::BTreeSet<usize>,
    pub(super) aggregates: std::collections::BTreeSet<crate::aggregate::Key>,
    pub(super) bounds: bool,
    pub(super) assertions: bool,
    pub(super) musttail: bool,
}

impl Features {
    pub(super) fn observe(&mut self, ty: Type) {
        if let Type::Aggregate(key) = ty {
            self.aggregates.insert(key);
        }
        self.indices |= ty.is_index();
        self.floating |= matches!(ty, Type::Float(_));
    }

    pub(super) fn expand(&mut self, types: &crate::aggregate::Types) {
        let mut pending: Vec<_> = self.aggregates.iter().copied().collect();
        while let Some(key) = pending.pop() {
            let children: Vec<_> = match types.get(key) {
                crate::aggregate::Shape::Interior(kind) => {
                    self.atomic |= kind.is_atomic();
                    vec![]
                }
                crate::aggregate::Shape::Sync(
                    crate::sync::Kind::SpinLock(inner) | crate::sync::Kind::SpinGuard(inner),
                ) => {
                    self.atomic = true;
                    vec![*inner]
                }
                crate::aggregate::Shape::Sync(kind) => {
                    self.sync = true;
                    match kind {
                        crate::sync::Kind::Mutex
                        | crate::sync::Kind::RwLock
                        | crate::sync::Kind::Condvar
                        | crate::sync::Kind::Thread => vec![],
                        crate::sync::Kind::MutexValue(inner)
                        | crate::sync::Kind::MutexGuard(inner)
                        | crate::sync::Kind::RwLockValue(inner)
                        | crate::sync::Kind::RwReadGuard(inner)
                        | crate::sync::Kind::RwWriteGuard(inner)
                        | crate::sync::Kind::SpinLock(inner)
                        | crate::sync::Kind::SpinGuard(inner) => vec![*inner],
                        crate::sync::Kind::Arc(inner) => {
                            self.atomic = true;
                            self.indices = true;
                            self.heap = true;
                            self.memory = true;
                            vec![*inner]
                        }
                        crate::sync::Kind::JoinHandle(result)
                        | crate::sync::Kind::ScopedThread(result) => {
                            self.heap = true;
                            self.memory = true;
                            vec![*result]
                        }
                    }
                }
                crate::aggregate::Shape::HostOs(kind) => {
                    self.host_os = true;
                    self.dl |= *kind == crate::host_os::Kind::DynLib;
                    self.memory = true;
                    self.indices = true;
                    vec![]
                }
                crate::aggregate::Shape::Net(_) => {
                    self.net = true;
                    self.memory = true;
                    vec![]
                }
                crate::aggregate::Shape::Cancellation(_) => vec![],
                crate::aggregate::Shape::Task { kind, task } => {
                    self.threads |= matches!(
                        kind,
                        crate::tasks::Kind::Worker | crate::tasks::Kind::WorkerStorage
                    );
                    self.atomic |= self.threads;
                    task.parameters
                        .iter()
                        .copied()
                        .chain([task.result])
                        .collect()
                }
                crate::aggregate::Shape::Closure(c) => c.captures.clone(),
                crate::aggregate::Shape::OwnedView(view) => vec![*view],
                crate::aggregate::Shape::View(view) => view
                    .methods
                    .iter()
                    .flat_map(|method| method.parameters.iter().copied().chain([method.result]))
                    .collect(),
                crate::aggregate::Shape::Callback { parameters, result } => {
                    parameters.iter().copied().chain([*result]).collect()
                }
                crate::aggregate::Shape::SmallCString(_) => {
                    self.memory = true;
                    self.indices = true;
                    vec![]
                }
                crate::aggregate::Shape::Object { kind, element } => {
                    self.memory = true;
                    self.indices = true;
                    if *kind == crate::memory::objects::Kind::Storage {
                        vec![*element]
                    } else {
                        vec![types.object_storage(*element)]
                    }
                }
                crate::aggregate::Shape::Map { key, value } => {
                    self.memory = true;
                    self.indices = true;
                    self.heap = true;
                    self.map = true;
                    vec![*key, *value]
                }
                crate::aggregate::Shape::Memory(kind) => {
                    self.memory = true;
                    self.indices = true;
                    if *kind == crate::memory::Kind::ExecBuffer {
                        self.exec = true;
                    }
                    Vec::new()
                }
                crate::aggregate::Shape::Slice { element, .. } => {
                    self.memory = true;
                    self.indices = true;
                    vec![*element]
                }
                crate::aggregate::Shape::Record { fields, .. } => {
                    fields.iter().map(|f| f.ty).collect()
                }
                crate::aggregate::Shape::Tuple(elements) => elements.clone(),
                crate::aggregate::Shape::Array { element, .. }
                | crate::aggregate::Shape::Reference { inner: element, .. }
                | crate::aggregate::Shape::RawPtr(element) => vec![*element],
                crate::aggregate::Shape::Enumeration { variants, .. } => {
                    variants.iter().filter_map(|v| v.payload).collect()
                }
            };
            for ty in children {
                if let Type::Aggregate(key) = ty
                    && !self.aggregates.contains(&key)
                {
                    pending.push(key);
                }
                self.observe(ty);
            }
        }
    }
}

/// Find the source files that own C imports referenced by a freestanding artifact.
pub(crate) fn freestanding_import_files(program: &Program) -> Vec<usize> {
    use crate::syntax::Boundary;

    // Clang gives ordinary Wasm definitions hidden visibility. The freestanding
    // link keeps the C exports, and the generated executable or harness enters
    // through its checked entry functions.
    let mut pending: Vec<_> = program
        .functions
        .iter()
        .enumerate()
        .filter_map(|(id, function)| (function.boundary == Some(Boundary::Export)).then_some(id))
        .chain(program.main)
        .chain(program.test_cases.iter().copied())
        .collect();
    let mut seen = vec![false; program.functions.len()];
    let mut files = Vec::new();
    while let Some(id) = pending.pop() {
        if std::mem::replace(&mut seen[id], true) {
            continue;
        }
        let function = &program.functions[id];
        if function.boundary == Some(Boundary::Import) {
            files.push(function.file);
            continue;
        }
        let mut calls = std::collections::BTreeSet::new();
        let mut features = Features::default();
        collect_statements(&function.body, &mut calls, &mut features);
        pending.extend(calls);
        pending.extend(
            features
                .statics
                .into_iter()
                .map(|id| program.statics[id].initializer),
        );
    }
    files
}

fn native_target_guard(arch: &str, os: &str) -> String {
    use std::fmt::Write as _;

    let arm64ec = "defined(_M_ARM64EC) || defined(__arm64ec__)";
    let x86_64 = "defined(__x86_64__) || defined(_M_X64)";
    let aarch64 = "defined(__aarch64__) || defined(_M_ARM64)";
    let arch_mismatch = match arch {
        "arm64ec" => format!("!({arm64ec})"),
        "x86_64" => format!("({arm64ec}) || !({x86_64})"),
        "aarch64" => format!("({arm64ec}) || !({aarch64})"),
        _ => format!("({arm64ec}) || ({x86_64}) || ({aarch64})"),
    };
    let mut guard = format!(
        "#if {arch_mismatch}\n#error C target architecture disagrees with the selected Zeo target\n#endif\n"
    );
    let os_mismatch = match os {
        "linux" => Some("!defined(__linux__) || defined(__ANDROID__)"),
        "windows" => Some("!defined(_WIN32)"),
        "macos" => Some("!defined(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__)"),
        _ => None,
    };
    if let Some(os_mismatch) = os_mismatch {
        writeln!(
            guard,
            "#if {os_mismatch}\n#error C target OS disagrees with the selected Zeo target\n#endif"
        )
        .expect("writing to String is infallible");
    }
    guard
}

pub fn emit(
    program: &Program,
    project: &crate::project::Project,
    profile: &crate::config::Profile,
    build_artifacts: bool,
    cache: Option<&crate::cache::Cache>,
) -> Result<Vec<Unit>, crate::diagnostics::Failure> {
    let runtime_checks = profile.runtime_checks;
    let float_mode = profile.float_mode;
    let report_panic_location =
        profile.name == "debug" && project.settings.platform == crate::config::Platform::Host;
    let source_mappings: Vec<_> = project
        .sources
        .iter()
        .map(|source| SourceMapping::new(source, report_panic_location))
        .collect();
    let mut program_features = Features::default();
    for function in &program.functions {
        let mut ignored_calls = std::collections::BTreeSet::new();
        collect_statements(&function.body, &mut ignored_calls, &mut program_features);
        program_features.observe(function.result);
        if let Some(task) = function.task {
            program_features.observe(task);
        }
        for (_, ty) in &function.parameters {
            program_features.observe(*ty);
        }
    }
    for value in &program.statics {
        program_features.observe(value.ty);
    }
    program_features.expand(&program.types);
    let program_uses_heap_text = program_features.text_heap;
    let strict_float_boundaries = program_features.floating && !float_mode.is_fast();
    let callback_targets = program_features.callback_targets;
    let frame_phase = crate::metrics::phase("emit_frames");
    let frames = tasks::frames(
        program,
        runtime_checks,
        float_mode,
        strict_float_boundaries,
        program_uses_heap_text,
        &source_mappings,
    );
    drop(frame_phase);
    let target_guard = if let Some((arch, os)) = project.settings.effective_native_target()
        && (build_artifacts || project.settings.native_target.is_some())
    {
        native_target_guard(arch, os)
    } else {
        String::new()
    };
    let separate = build_artifacts
        && program
            .functions
            .iter()
            .any(|function| function.specialization);
    let groups: Vec<(usize, Vec<usize>, bool, bool)> = if separate {
        let mut groups = Vec::new();
        for file in 0..project.sources.len() {
            // Reflection-generated functions share their source declaration
            // inputs and invalidate with that source. Group them with ordinary
            // functions instead of exploding one schema into per-function
            // native artifacts. True generic specializations retain their own
            // stable reusable artifacts.
            let source_members = program
                .functions
                .iter()
                .enumerate()
                .filter(|(_, function)| {
                    function.file == file && (!function.specialization || function.generated)
                })
                .map(|(id, _)| id)
                .collect::<Vec<_>>();
            if !source_members.is_empty() {
                let generated = source_members
                    .iter()
                    .any(|id| program.functions[*id].generated);
                groups.push((file, source_members, false, generated));
            }
            groups.extend(
                program
                    .functions
                    .iter()
                    .enumerate()
                    .filter(|(_, function)| {
                        function.file == file && function.specialization && !function.generated
                    })
                    .map(|(id, _)| (file, vec![id], true, true)),
            );
        }
        groups
    } else {
        (0..project.sources.len())
            .map(|file| {
                (
                    file,
                    program
                        .functions
                        .iter()
                        .enumerate()
                        .filter(|(_, function)| function.file == file)
                        .map(|(id, _)| id)
                        .collect(),
                    false,
                    false,
                )
            })
            .collect()
    };
    let group_inlined: Vec<Vec<usize>> = groups
        .iter()
        .map(|(_, members, _, _)| {
            let member_set: std::collections::BTreeSet<usize> = members.iter().copied().collect();
            let mut direct_calls = std::collections::BTreeSet::new();
            for &id in members {
                let function = &program.functions[id];
                if function.task.is_some()
                    || function.boundary == Some(crate::syntax::Boundary::Import)
                    || program.statics.iter().any(|value| value.initializer == id)
                {
                    continue;
                }
                collect_direct_inline_statements(&function.body, &mut direct_calls);
            }
            let mut inlined = std::collections::BTreeSet::new();
            let mut pending: Vec<usize> = direct_calls.into_iter().collect();
            while let Some(callee) = pending.pop() {
                if member_set.contains(&callee)
                    || !is_inline_eligible(program, callee)
                    || !inlined.insert(callee)
                {
                    continue;
                }
                let mut nested = std::collections::BTreeSet::new();
                collect_direct_inline_statements(&program.functions[callee].body, &mut nested);
                pending.extend(nested);
            }
            inlined.into_iter().collect()
        })
        .collect();
    // Private closure bodies can escape as concrete callable values. Their C
    // symbols need cross-unit linkage while Zeo visibility stays private.
    let mut cross_unit = std::collections::BTreeSet::new();
    let mut text_release_functions = Vec::with_capacity(program.functions.len());
    let mut location_functions = Vec::with_capacity(program.functions.len());
    for function in &program.functions {
        let mut calls = std::collections::BTreeSet::new();
        let mut features = Features::default();
        collect_statements(&function.body, &mut calls, &mut features);
        text_release_functions.push(features.text_release);
        location_functions.push(
            (runtime_checks && features.bounds)
                || (report_panic_location && features.located_panic),
        );
        cross_unit.extend(
            calls
                .into_iter()
                .filter(|id| program.functions[*id].file != function.file),
        );
    }
    for ((_, members, _, _), inlined) in groups.iter().zip(&group_inlined) {
        let member_set: std::collections::BTreeSet<usize> = members.iter().copied().collect();
        for &id in inlined {
            if !member_set.contains(&id) {
                cross_unit.insert(id);
            }
            let mut refs = std::collections::BTreeSet::new();
            collect_statements(
                &program.functions[id].body,
                &mut refs,
                &mut Features::default(),
            );
            cross_unit.extend(
                refs.into_iter()
                    .filter(|target| !member_set.contains(target)),
            );
        }
    }
    let type_digests = compute_c_type_digests(&program.types);
    let function_keys: Vec<_> = program
        .functions
        .iter()
        .map(|function| {
            let source = &project.sources[function.file];
            if source.cpp_generated && function.boundary == Some(crate::syntax::Boundary::Import) {
                std::borrow::Cow::Owned(format!("{}#{}", source.logical, function.symbol))
            } else {
                std::borrow::Cow::Borrowed(function.symbol.as_str())
            }
        })
        .collect();
    let fn_by_key: std::collections::HashMap<&str, usize> = function_keys
        .iter()
        .enumerate()
        .map(|(id, key)| (key.as_ref(), id))
        .collect();
    let static_by_symbol: std::collections::HashMap<&str, usize> = program
        .statics
        .iter()
        .enumerate()
        .map(|(id, value)| (value.symbol.as_str(), id))
        .collect();
    let main_symbol = program.main.map(|id| program.functions[id].symbol.as_str());
    let test_case_symbols: Vec<_> = program
        .test_cases
        .iter()
        .map(|&id| program.functions[id].symbol.as_str())
        .collect();
    let base_input = crate::codec::digest(&(
        "zeo-c-input-v8",
        crate::fingerprint::bytes(super::bundled::UTF8.source.as_bytes()),
        crate::fingerprint::bytes(super::bundled::DECIMAL.source.as_bytes()),
        crate::fingerprint::bytes(super::bundled::CAPACITY.source.as_bytes()),
        &project.settings,
        project.kind,
        &project.entry,
        (
            runtime_checks,
            float_mode,
            strict_float_boundaries,
            report_panic_location,
        ),
        separate,
        &target_guard,
        cache.map(crate::cache::Cache::compiler_id),
        main_symbol,
        &test_case_symbols,
    ))
    .expect("checked base codegen inputs serialize");
    let body_inputs: Vec<_> = program
        .functions
        .iter()
        .map(|function| hash_checked_body(program, &type_digests, &function.body))
        .collect();
    let fn_sig_digests: Vec<_> = program
        .functions
        .iter()
        .enumerate()
        .map(|(id, function)| {
            hash_fn_signature(
                &type_digests,
                function,
                separate || cross_unit.contains(&id),
                callback_targets.contains(&id),
                program.statics.iter().any(|value| value.initializer == id),
            )
        })
        .collect();
    let static_digests: Vec<_> = program
        .statics
        .iter()
        .map(|value| {
            let mut hasher = crate::codec::Hasher::new();
            let _ = hasher.feed(&(
                &value.name,
                &value.symbol,
                value.mutable,
                value.visibility,
                value.ty,
                program.functions[value.initializer].symbol.as_str(),
                &body_inputs[value.initializer],
            ));
            hash_type_digest(&mut hasher, &type_digests, value.ty);
            hasher.finish()
        })
        .collect();
    let function_lines: Vec<usize> = program
        .functions
        .iter()
        .map(|function| source_mappings[function.file].line(function.offset))
        .collect();
    let source_inputs: Vec<_> = project
        .sources
        .iter()
        .zip(&source_mappings)
        .map(|(source, mapping)| {
            crate::codec::digest(&(&mapping.path, &source.text))
                .expect("source location serializes")
        })
        .collect();
    let mut utf8 = None;
    let mut decimal = None;
    let mut capacity = None;
    let mut units = groups.into_iter().zip(group_inlined).map(|((file, members, standalone, specialization), unit_inlined)| {
        let _unit_phase = crate::metrics::phase("emit_unit");
        let identity = if standalone { format!("{}#{}", project.sources[file].logical, program.functions[members[0]].symbol) } else { project.sources[file].logical.clone() };
        let unit_inlined_syms: Vec<String> = unit_inlined
            .iter()
            .map(|&id| program.functions[id].symbol.clone())
            .collect();
        let owned_static_ids: Vec<usize> = program
            .statics
            .iter()
            .enumerate()
            .filter(|(_, value)| members.contains(&value.initializer))
            .map(|(id, _)| id)
            .collect();
        let emits_text_release = members.iter().chain(&unit_inlined)
            .any(|&id| text_release_functions[id]);
        let unit_input = |frame_syms: &[String], inlined_syms: &[String], ref_fn_syms: &[String], ref_static_syms: &[String]| {
            let mut hasher = crate::codec::Hasher::new();
            let _ = hasher.feed(&(&base_input, &source_inputs[file]));
            if emits_text_release {
                let _ = hasher.feed(&program_uses_heap_text);
            }
            let _ = hasher.feed(&members.len());
            for &id in &members {
                let _ = hasher.feed(&(
                    &fn_sig_digests[id],
                    &body_inputs[id],
                    function_lines[id],
                    program.main == Some(id),
                ));
            }
            let _ = hasher.feed(&owned_static_ids.len());
            for &s_id in &owned_static_ids {
                let _ = hasher.feed(&static_digests[s_id]);
            }
            let _ = hasher.feed(&frame_syms.len());
            for sym in frame_syms {
                let &id = fn_by_key.get(sym.as_str())?;
                let _ = hasher.feed(&(&fn_sig_digests[id], &body_inputs[id]));
                if location_functions[id] {
                    let _ = hasher.feed(&source_inputs[program.functions[id].file]);
                }
            }
            let _ = hasher.feed(&inlined_syms.len());
            for sym in inlined_syms {
                let &id = fn_by_key.get(sym.as_str())?;
                let _ = hasher.feed(&(
                    &fn_sig_digests[id],
                    &body_inputs[id],
                    &source_mappings[program.functions[id].file].path,
                    function_lines[id],
                ));
                if location_functions[id] {
                    let _ = hasher.feed(&source_inputs[program.functions[id].file]);
                }
            }
            let _ = hasher.feed(&ref_fn_syms.len());
            for sym in ref_fn_syms {
                let &id = fn_by_key.get(sym.as_str())?;
                let _ = hasher.feed(&fn_sig_digests[id]);
            }
            let _ = hasher.feed(&ref_static_syms.len());
            for sym in ref_static_syms {
                let &s_id = static_by_symbol.get(sym.as_str())?;
                let _ = hasher.feed(&static_digests[s_id]);
            }
            Some(hasher.finish())
        };
        if let Some(saved) = cache.and_then(|cache| cache.cached_codegen(&identity))
            && saved.inlined == unit_inlined_syms
            && unit_input(
                &saved.frames,
                &saved.inlined,
                &saved.referenced_fns,
                &saved.referenced_statics,
            )
            .as_deref()
                == Some(saved.input.as_str())
        {
            crate::metrics::count("c_units_reused", 1);
            return Ok(Unit { threads: saved.threads, identity, specialization, code: String::new(), cached_digest: Some(saved.digest), floating: saved.floating, net: saved.net, dl: saved.dl });
        }
        let mut needed = std::collections::BTreeSet::new();
        let mut features = Features::default();
        for &id in &members {
            let function = &program.functions[id];
            needed.insert(id);
            if function.task.is_some() { features.frames.insert(id); }
            collect_statements(&function.body, &mut needed, &mut features);
        }
        for &id in &unit_inlined {
            let function = &program.functions[id];
            needed.insert(id);
            collect_statements(&function.body, &mut needed, &mut features);
            features.observe(function.result);
            for (_, ty) in &function.parameters { features.observe(*ty); }
        }
        let mut needed: Vec<_> = needed.into_iter().collect();
        needed.sort_by_key(|&id| &program.functions[id].symbol);
        for &id in &needed {
            let function = &program.functions[id];
            features.observe(function.result);
            if let Some(task) = function.task {features.observe(task);}
            for (_, ty) in &function.parameters { features.observe(*ty); }
        }
        for (id, value) in program.statics.iter().enumerate() { if members.contains(&value.initializer) { features.statics.insert(id); features.observe(value.ty); } }
        features.expand(&program.types);
        tasks::expand_frames(&mut features, program, &frames);
        let unit_has_float_boundary = program.main.is_some_and(|main| members.contains(&main))
            || members.iter().any(|id| {
                program.functions[*id].boundary == Some(crate::syntax::Boundary::Export)
                    || callback_targets.contains(id)
            })
            || needed.iter().any(|id| {
                program.functions[*id].boundary == Some(crate::syntax::Boundary::Import)
            })
            || features.callback_call
            || features.threads
            || features.sync;
        let frame_syms: Vec<String> = features
            .frames
            .iter()
            .map(|&id| program.functions[id].symbol.clone())
            .collect();
        let referenced_fn_syms: Vec<String> = needed
            .iter()
            .map(|&id| function_keys[id].to_string())
            .collect();
        let referenced_static_syms: Vec<String> = features
            .statics
            .iter()
            .map(|&id| program.statics[id].symbol.clone())
            .collect();
        let input = unit_input(
            &frame_syms,
            &unit_inlined_syms,
            &referenced_fn_syms,
            &referenced_static_syms,
        )
        .expect("checked frame, inlined, and referenced symbols");
        crate::metrics::count("c_units_emitted", 1);
        let mut emitter = Emitter { output: String::from("#if !defined(_WIN32) && !defined(__wasm__)\n#ifndef _POSIX_C_SOURCE\n#define _POSIX_C_SOURCE 200809L\n#endif\n#ifndef _DEFAULT_SOURCE\n#define _DEFAULT_SOURCE\n#endif\n#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)\n#define _DARWIN_C_SOURCE\n#endif\n#endif\n#include <stdbool.h>\n#include <stddef.h>\n#include <stdint.h>\n#include <limits.h>\n#if defined(__wasm__) && !defined(__wasi__)\n#define memmove __builtin_memmove\n#define memcpy __builtin_memcpy\n#define memset __builtin_memset\n#define memcmp __builtin_memcmp\n#define strlen __builtin_strlen\n#else\n#include <string.h>\n#endif\n_Static_assert(INT_MAX >= INT32_MAX, \"host requires at least 32-bit int\");\n"), next: 0, program, current_function: None, mapping: String::new(), source_mapping: None, report_panic_source: false, runtime_checks, float_mode, strict_float_boundaries, program_uses_heap_text, inlined_callees: std::collections::BTreeSet::new(), task_state: None, threaded_dispatch: Vec::new(), inner_loop_depth: 0 };
        emitter.output.push_str(&target_guard);
        if report_panic_location { emitter.line("#define ZEO_REPORT_PANIC_LOCATION 1"); }
        emitter.output.push_str(&crate::arithmetic::integer::helpers(runtime_checks));
        if report_panic_location { emitter.line("#undef ZEO_REPORT_PANIC_LOCATION"); }
        if features.pointer_sentinel {
            emitter.line("ZEO_MAYBE_UNUSED static inline void zeo_callback_from_address(void *out, uintptr_t address) { void *raw = (void *)address; memcpy(out, &raw, sizeof(raw)); }");
        }
        if features.bitops { emitter.output.push_str(include_str!("../../../runtime/bitops.c")); }
        if features.indices {
            emitter.line(&format!("_Static_assert(sizeof(uintptr_t) * CHAR_BIT == {}, \"unsupported C target index width: selected Zeo and C target must agree\");", project.settings.pointer_bits));
        }
        if strict_float_boundaries && unit_has_float_boundary { emitter.output.push_str(crate::arithmetic::float::env_helper()); }
        if features.floating { emitter.output.push_str(&crate::arithmetic::float::helpers(float_mode)); }
        if features.conversions || features.decimal { emitter.output.push_str(crate::arithmetic::convert::helpers()); if features.floating { emitter.output.push_str(crate::arithmetic::convert::float_helpers()); } }
        if features.assertions { emitter.line("#if !(defined(__wasm__) && !defined(__wasi__))\n#include <stdio.h>\n#include <stdlib.h>\n#endif"); }
        if features.bounds && runtime_checks {
            // Keep the shared helper call on the mapped line even when Clang inlines the access.
            emitter.line("#define zeo_bounds_failure(file, line) zeo_runtime_panic(\"Zeo panic: array index out of bounds\\n\", file, line)");
        }
        let single_threaded = project.settings.single_threaded || !project.settings.atomic32;
        if (features.atomic || features.sync) && single_threaded {
            emitter.line("#define ZEO_SINGLE_THREADED 1");
        }
        if features.atomic {
            if single_threaded {
                emitter.output.push_str(include_str!("../../../runtime/atomic_single_threaded.c"));
            } else {
                emitter.output.push_str(include_str!("../../../runtime/atomic.c"));
            }
            emitter.line("");
        }
        if features.memory {
            emitter.output.push_str(include_str!("../../../runtime/memory.c"));
            let helper = match &capacity {
                Some(code) => code,
                None => capacity.insert(super::bundled::CAPACITY.emit(&project.settings, runtime_checks)?),
            };
            emitter.output.push_str(helper);
        }
        if features.utf8 || features.ascii || features.search { emitter.output.push_str(include_str!("../../../runtime/byte_vectors.h")); }
        if features.search { emitter.output.push_str(include_str!("../../../runtime/search.c")); }
        if features.utf8 || features.ascii { emitter.output.push_str(include_str!("../../../runtime/ascii.c")); }
        if features.exec { emitter.output.push_str(include_str!("../../../runtime/exec.c")); }
        if features.net { emitter.output.push_str(include_str!("../../../runtime/net.c")); }
        if features.sync { emitter.output.push_str(include_str!("../../../runtime/sync.c")); }
        if features.threads { emitter.output.push_str(include_str!("../../../runtime/cpu.c")); }
        if features.host_os { emitter.output.push_str(include_str!("../../../runtime/host_os.c")); }
        if features.dl { emitter.output.push_str(include_str!("../../../runtime/dl.c")); }
        if features.heap { emitter.output.push_str(include_str!("../../../runtime/heap.c")); }
        if features.map { emitter.output.push_str(include_str!("../../../runtime/map.c")); }
        if features.buffer_ops { emitter.output.push_str(include_str!("../../../runtime/buffer.c")); }
        if features.buffer_ops || features.small_text_release || (features.text_release && program_uses_heap_text) { emitter.output.push_str(include_str!("../../../runtime/release.c")); }
        if features.decimal {
            let helper = match &decimal {
                Some(code) => code,
                None => decimal.insert(super::bundled::DECIMAL.emit(&project.settings, runtime_checks)?),
            };
            emitter.output.push_str(helper);
            emitter.output.push_str(include_str!("../../../runtime/decimal.c"));
        }
        if features.utf8 {
            let validator = match &utf8 {
                Some(code) => code,
                None => utf8.insert(super::bundled::UTF8.emit(&project.settings, runtime_checks)?),
            };
            emitter.output.push_str(validator);
        }
        if features.text { emitter.output.push_str(include_str!("../../../runtime/text.c")); }
        if features.text_heap { emitter.output.push_str(include_str!("../../../runtime/text_heap.c")); }
        if features.musttail {
            emitter.line("#if defined(__has_attribute)\n#if __has_attribute(musttail)\n#define ZEO_HAS_MUSTTAIL 1\n#endif\n#endif\n#ifdef ZEO_HAS_MUSTTAIL\n#define ZEO_MUSTTAIL __attribute__((musttail))\n#else\n#define ZEO_MUSTTAIL\n#endif");
        }
        emitter.task_definitions(&features, &frames).map_err(|id| project.sources[program.functions[id].file].diagnostic(crate::syntax::Diagnostic::new(program.functions[id].offset,"recursive caller-owned async frames require an explicit indirection and are not supported")))?;
        let shared = project.kind == crate::config::ArtifactKind::SharedLibrary
            || project.settings.platform.is_freestanding_wasm();
        emitter.line(if shared { "#if defined(_WIN32)\n#define ZEO_EXPORT __declspec(dllexport)\n#else\n#define ZEO_EXPORT __attribute__((visibility(\"default\")))\n#endif" } else { "#define ZEO_EXPORT" });
        for id in needed { if program.statics.iter().any(|value| value.initializer == id) { continue; } emitter.line(&format!("{};", signature(&program.functions[id], types::Linkage::from_separate(separate || cross_unit.contains(&id))))); }
        for &id in &unit_inlined {
            emitter.line(&format!("{};", types::inline_signature(&program.functions[id])));
        }
        emitter.statics(&features, &members);
        for &id in &features.frames { emitter.line(&format!("bool {}_poll({}_frame *zeo_frame);", program.functions[id].symbol, program.functions[id].symbol)); }
        if features.threads { for &id in &features.frames { emitter.worker_adapter(id); } }
        for table in &features.tables { emitter.view_table(table); }
        for release in &features.releases { emitter.view_release_adapter(*release); }
        for &(function_id, closure_ty, handle_ty) in &features.thread_entries {
            emitter.thread_entry_adapter(function_id, closure_ty, handle_ty);
        }
        emitter.inlined_callees = unit_inlined.iter().copied().collect();
        for &id in &unit_inlined {
            let function = &program.functions[id];
            emitter.next = 0;
            let mapping = &source_mappings[function.file];
            emitter.source_mapping = Some(mapping);
            emitter.report_panic_source = !function.generated;
            emitter.mapping = mapping.directive(function.offset);
            emitter.line(&format!("{} {{", types::inline_signature(function)));
            emitter.function_body(function);
            emitter.line("}");
        }
        for &id in &members {
            let function = &program.functions[id];
            emitter.next = 0;
            if function.boundary == Some(crate::syntax::Boundary::Import) || program.statics.iter().any(|value| value.initializer == id) { continue; }
            let mapping = &source_mappings[function.file];
            emitter.source_mapping = Some(mapping);
            emitter.report_panic_source = !function.generated;
            emitter.mapping = mapping.directive(function.offset);
            emitter.line(&format!("{} {{", signature(function, types::Linkage::from_separate(separate || cross_unit.contains(&id)))));
            let mut function_features = Features::default();
            collect_statements(&function.body, &mut std::collections::BTreeSet::new(), &mut function_features);
            function_features.observe(function.result);
            for (_, ty) in &function.parameters { function_features.observe(*ty); }
            function_features.expand(&program.types);
            if strict_float_boundaries
                && (function.boundary == Some(crate::syntax::Boundary::Export)
                    || callback_targets.contains(&id))
            {
                emitter.line("zeo_float_environment();");
            }
            if function.task.is_some() { emitter.task_constructor(function); } else { emitter.function_body(function); }
            emitter.line("}");
            if let Some(frame) = frames.get(&id) { emitter.output.push_str(&frame.code); }
        }
        if let Some(main) = program.main && members.contains(&main) {
            emitter.mapping = super::GENERATED_LINE.into();
            emitter.line("int zeo_process_argc = 0; char **zeo_process_argv = 0;");
            let (sig, capture) = if features.host_os {
                ("int argc, char **argv", "zeo_process_argc = argc; zeo_process_argv = argv; ")
            } else {
                ("void", "")
            };
            let float_init = if strict_float_boundaries {
                "zeo_float_environment(); "
            } else {
                ""
            };
            if project.test_entry.is_some() {
                emitter.line(&format!(
                    "int main({sig}) {{ {capture}{float_init}{} result = {}(); if (result.tag != 0) {{ fprintf(stderr, \"Zeo test error code: %d\\n\", (int)result.payload.v1.f0); return 101; }} return 0; }}",
                    c_type(program.functions[main].result), program.functions[main].symbol
                ));
            } else {
                emitter.line(&format!(
                    "int main({sig}) {{ {capture}{float_init}return (int){}(); }}",
                    program.functions[main].symbol
                ));
            }
        }
        let unit_threads = features.threads || (features.sync && !single_threaded);
        if let Some(cache) = cache {
            cache.record_codegen(
                &identity,
                &crate::cache::CachedCodegen {
                    input,
                    digest: crate::fingerprint::bytes(emitter.output.as_bytes()),
                    frames: frame_syms,
                    inlined: unit_inlined_syms,
                    referenced_fns: referenced_fn_syms,
                    referenced_statics: referenced_static_syms,
                    threads: unit_threads,
                    floating: features.floating,
                    net: features.net,
                    dl: features.dl,
                },
            )?;
        }
        Ok(Unit { threads: unit_threads, identity, specialization, code: emitter.output, cached_digest: None, floating: features.floating, net: features.net, dl: features.dl })
    }).collect::<Result<Vec<_>, crate::diagnostics::Failure>>()?;
    if !program.test_cases.is_empty() {
        units.push(emit_test_harness_unit(
            project,
            program,
            &base_input,
            &fn_sig_digests,
            strict_float_boundaries,
            &target_guard,
            cache,
        )?);
    }
    if let Some(cache) = cache {
        cache.prune_codegen();
    }
    Ok(units)
}

fn emit_test_harness_unit(
    project: &crate::project::Project,
    program: &Program,
    base_input: &str,
    fn_sig_digests: &[String],
    strict_float_boundaries: bool,
    target_guard: &str,
    cache: Option<&crate::cache::Cache>,
) -> Result<Unit, String> {
    use std::fmt::Write as _;

    let _unit_phase = crate::metrics::phase("emit_unit");
    let selection = crate::codec::digest(&(&project.entry, &project.test_harness))
        .expect("test harness selection serializes");
    let identity = format!("$test_harness:{selection}");
    let case_refs: Vec<_> = program
        .test_cases
        .iter()
        .map(|&id| {
            (
                program.functions[id].symbol.as_str(),
                program.functions[id].result,
                fn_sig_digests[id].as_str(),
            )
        })
        .collect();
    let input = crate::codec::digest(&(base_input, &case_refs, strict_float_boundaries))
        .expect("test harness codegen input serializes");
    if let Some(saved) = cache.and_then(|cache| cache.cached_codegen(&identity))
        && saved.input == input
    {
        crate::metrics::count("c_units_reused", 1);
        return Ok(Unit {
            threads: saved.threads,
            identity,
            specialization: false,
            code: String::new(),
            cached_digest: Some(saved.digest),
            floating: saved.floating,
            net: saved.net,
            dl: saved.dl,
        });
    }
    let return_types: Vec<_> = program
        .test_cases
        .iter()
        .map(|&id| program.functions[id].result)
        .collect();
    let type_defs = emit_type_definitions(program, &return_types, &[])?;
    let mut code = String::from(
        "#include <stdbool.h>\n#include <stddef.h>\n#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#define ZEO_EXPORT\n",
    );
    code.push_str(target_guard);
    code.push_str(&type_defs);
    if strict_float_boundaries {
        code.push_str(crate::arithmetic::float::env_helper());
    }
    code.push_str("int zeo_process_argc = 0;\nchar **zeo_process_argv = 0;\n");
    for &id in &program.test_cases {
        let decl = signature(&program.functions[id], types::Linkage::Separate);
        if !decl.starts_with("ZEO_EXPORT") {
            code.push_str("extern ");
        }
        code.push_str(&decl);
        code.push_str(";\n");
    }
    code.push_str(
        "int main(int argc, char **argv) {\n    zeo_process_argc = argc;\n    zeo_process_argv = argv;\n",
    );
    if strict_float_boundaries {
        code.push_str("    zeo_float_environment();\n");
    }
    code.push_str(
        "    const char *raw = getenv(\"ZEO_TEST_INDEX\");\n    if (!raw || !*raw) {\n        fprintf(stderr, \"missing ZEO_TEST_INDEX\\n\");\n        return 101;\n    }\n    char *end = NULL;\n    unsigned long index = strtoul(raw, &end, 10);\n    if (!end || *end != '\\0') {\n        fprintf(stderr, \"invalid ZEO_TEST_INDEX: %s\\n\", raw);\n        return 101;\n    }\n    switch (index) {\n",
    );
    for (index, &id) in program.test_cases.iter().enumerate() {
        let function = &program.functions[id];
        let symbol = &function.symbol;
        if program.types.result_parts(function.result).is_some() {
            let result_type = c_type(function.result);
            let _ = writeln!(
                code,
                "        case {index}UL: {{ {result_type} result = {symbol}(); if (result.tag != 0) {{ fprintf(stderr, \"Zeo test error code: %d\\n\", (int)result.payload.v1.f0); return 101; }} return 0; }}"
            );
        } else {
            let _ = writeln!(code, "        case {index}UL: return (int){symbol}();");
        }
    }
    code.push_str(
        "        default:\n            fprintf(stderr, \"unknown ZEO_TEST_INDEX: %lu\\n\", index);\n            return 101;\n    }\n}\n",
    );
    crate::metrics::count("c_units_emitted", 1);
    if let Some(cache) = cache {
        cache.record_codegen(
            &identity,
            &crate::cache::CachedCodegen {
                input,
                digest: crate::fingerprint::bytes(code.as_bytes()),
                frames: Vec::new(),
                inlined: Vec::new(),
                referenced_fns: Vec::new(),
                referenced_statics: Vec::new(),
                threads: false,
                floating: false,
                net: false,
                dl: false,
            },
        )?;
    }
    Ok(Unit {
        threads: false,
        identity,
        specialization: false,
        code,
        cached_digest: None,
        floating: false,
        net: false,
        dl: false,
    })
}

/// Reuse the exact C layout selected for Zeo aggregates in generated component
/// adapters. The adapter still checks the peer WIT layout before converting.
pub(crate) fn emit_type_definitions(
    program: &Program,
    values: &[Type],
    frames: &[usize],
) -> Result<String, String> {
    let mut features = Features::default();
    for value in values {
        features.observe(*value);
    }
    features.expand(&program.types);
    features.frames.extend(frames.iter().copied());
    let task_frames = tasks::frames(
        program,
        true,
        crate::config::FloatMode::Strict,
        false,
        false,
        &[],
    );
    tasks::expand_frames(&mut features, program, &task_frames);
    let mut emitter = Emitter {
        program,
        current_function: None,
        output: String::new(),
        next: 0,
        mapping: String::new(),
        source_mapping: None,
        report_panic_source: false,
        runtime_checks: true,
        float_mode: crate::config::FloatMode::Strict,
        strict_float_boundaries: false,
        program_uses_heap_text: false,
        inlined_callees: std::collections::BTreeSet::new(),
        task_state: None,
        threaded_dispatch: Vec::new(),
        inner_loop_depth: 0,
    };
    emitter
        .task_definitions(&features, &task_frames)
        .map_err(|_| {
            "recursive WIT component task frames need an explicit indirection".to_owned()
        })?;
    Ok(emitter.output)
}

pub(super) fn collect_statements(
    statements: &[S],
    calls: &mut std::collections::BTreeSet<usize>,
    features: &mut Features,
) {
    for statement in S::reachable_prefix(statements) {
        match statement {
            S::Local(_, value) | S::Expression(value) => collect_expression(value, calls, features),
            S::Uninitialized(_, ty) => features.observe(*ty),
            S::Return {
                value,
                cleanup,
                mode,
            } => {
                features.musttail |= *mode == ReturnMode::Tail;
                if let Some(value) = value {
                    collect_expression(value, calls, features);
                }
                collect_statements(&cleanup.normal, calls, features);
                collect_statements(&cleanup.error, calls, features);
            }
            S::If(value, yes, no) => {
                collect_expression(value, calls, features);
                collect_statements(yes, calls, features);
                collect_statements(no, calls, features);
            }
            S::While {
                condition, body, ..
            } => {
                collect_expression(condition, calls, features);
                collect_statements(body, calls, features);
            }
            S::For {
                start, end, body, ..
            } => {
                collect_expression(start, calls, features);
                collect_expression(end, calls, features);
                collect_statements(body, calls, features);
            }
            S::Block(body) | S::Unsafe(body) => collect_statements(body, calls, features),
            S::Match { value, arms, .. } => {
                collect_expression(value, calls, features);
                for arm in arms {
                    for (_, _, ty) in &arm.bindings {
                        features.observe(*ty);
                    }
                    if let Some(guard) = &arm.guard {
                        collect_expression(guard, calls, features);
                    }
                    collect_statements(&arm.body, calls, features);
                }
            }
            _ => {}
        }
    }
}

fn collect_expression(
    expression: &Expression,
    calls: &mut std::collections::BTreeSet<usize>,
    features: &mut Features,
) {
    features.observe(expression.ty);
    features.located_panic |=
        expression.source_offset.is_some() && !matches!(expression.kind, E::Call(..));
    match &expression.kind {
        E::Static(id) => {
            features.statics.insert(*id);
        }
        E::Closure(captures) => {
            for capture in captures {
                collect_expression(capture, calls, features);
            }
        }
        E::ClosureCall {
            function,
            environment,
            arguments,
        } => {
            calls.insert(*function);
            collect_expression(environment, calls, features);
            for argument in arguments {
                collect_expression(argument, calls, features);
            }
        }
        E::OwnView {
            data,
            view,
            methods,
            release,
        } => {
            let table = dynamic::Table {
                view: *view,
                methods: methods.clone(),
            };
            if !features.tables.contains(&table) {
                features.tables.push(table);
            }
            features.releases.insert(*release);
            calls.insert(*release);
            calls.extend(methods);
            collect_expression(data, calls, features);
        }
        E::BorrowView(data) | E::ReleaseView(data) => collect_expression(data, calls, features),
        E::View { data, methods } => {
            let table = dynamic::Table {
                view: expression.ty,
                methods: methods.clone(),
            };
            if !features.tables.contains(&table) {
                features.tables.push(table);
            }
            calls.extend(methods);
            collect_expression(data, calls, features);
        }
        E::DynamicCall {
            view, arguments, ..
        } => {
            collect_expression(view, calls, features);
            for argument in arguments {
                collect_expression(argument, calls, features);
            }
        }
        E::PointerSentinel(address) => features.pointer_sentinel |= *address != 0,
        E::FunctionPointer(id) => {
            features.callback_targets.insert(*id);
            calls.insert(*id);
        }
        E::CallbackCall { callee, arguments } => {
            features.callback_call = true;
            collect_expression(callee, calls, features);
            for argument in arguments {
                collect_expression(argument, calls, features);
            }
        }
        E::Memory(op, args) => {
            if let crate::memory::Operation::SizeOf(target)
            | crate::memory::Operation::AlignOf(target) = op
            {
                features.observe(*target);
            }
            features.decimal |= matches!(
                op,
                crate::memory::Operation::Text(
                    crate::text::Operation::ParseI64 | crate::text::Operation::ParseU64
                )
            );
            features.search |= matches!(
                op,
                crate::memory::Operation::FindBytes
                    | crate::memory::Operation::IndexOf
                    | crate::memory::Operation::Text(
                        crate::text::Operation::Find | crate::text::Operation::FindByte
                    )
            );
            features.ascii |= matches!(
                op,
                crate::memory::Operation::AsciiPrefixLen
                    | crate::memory::Operation::Text(crate::text::Operation::IsAscii)
            );
            features.utf8 |= matches!(
                op,
                crate::memory::Operation::Text(crate::text::Operation::Validate(_))
            );
            if let crate::memory::Operation::Text(op) = op {
                use crate::text::Operation as Text;
                features.search |= matches!(op, Text::CStringInto(_) | Text::SmallCopy(_));
                features.text |= matches!(op, Text::Copy { .. } | Text::CStringInto(_));
                features.text_heap |= matches!(op, Text::CopyHeap { .. } | Text::SmallCopy(_));
                features.text_release |= matches!(op, Text::Release);
                features.small_text_release |= matches!(op, Text::SmallRelease);
            }
            features.map |= matches!(op, crate::memory::Operation::Map(_));
            features.heap |= matches!(
                op,
                crate::memory::Operation::HeapAllocate { .. }
                    | crate::memory::Operation::Resize
                    | crate::memory::Operation::Release
                    | crate::memory::Operation::Vector(
                        crate::memory::objects::VectorOperation::Heap(_)
                            | crate::memory::objects::VectorOperation::Grow
                            | crate::memory::objects::VectorOperation::End
                    )
                    | crate::memory::Operation::Map(_)
            ) || features.text_heap;
            features.buffer_ops |= matches!(
                op,
                crate::memory::Operation::Resize | crate::memory::Operation::Release
            );
            features.exec |= matches!(
                op,
                crate::memory::Operation::AllocExec
                    | crate::memory::Operation::ExecPtr
                    | crate::memory::Operation::ExecSliceMut
                    | crate::memory::Operation::ProtectExec
                    | crate::memory::Operation::FreeExec
            );
            features.memory = true;
            for argument in args {
                collect_expression(argument, calls, features);
            }
        }
        E::String(_) => {
            features.memory = true;
        }
        E::TestExpect(value, _) => {
            features.assertions = true;
            collect_expression(value, calls, features);
        }
        E::SliceIndex(base, index) => {
            features.memory = true;
            collect_expression(base, calls, features);
            collect_expression(index, calls, features);
        }
        E::TaskCreate(id, args) | E::Call(id, args) => {
            calls.insert(*id);
            for arg in args {
                collect_expression(arg, calls, features);
            }
        }
        E::HostOs(op, args) => {
            features.host_os = true;
            features.dl |= matches!(
                op,
                crate::host_os::Operation::OsDlopen
                    | crate::host_os::Operation::OsDlsym
                    | crate::host_os::Operation::OsDlclose
            );
            features.memory = true;
            features.indices = true;
            for arg in args {
                collect_expression(arg, calls, features);
            }
        }
        E::Net(_, args) => {
            features.net = true;
            features.memory = true;
            for arg in args {
                collect_expression(arg, calls, features);
            }
        }
        E::Numeric(name, args) => {
            features.bitops |= crate::arithmetic::bitops::Operation::parse(name).is_some();
            for arg in args {
                collect_expression(arg, calls, features);
            }
        }
        E::Cpu(_, args, _)
        | E::Interior(_, args)
        | E::ScopedTasks(args)
        | E::Cancellation(_, args)
        | E::Task(_, args) => {
            for arg in args {
                collect_expression(arg, calls, features);
            }
        }
        E::Sync(op, args) => {
            match op {
                crate::sync::Operation::SpinLock
                | crate::sync::Operation::LockSpin
                | crate::sync::Operation::TryLockSpin
                | crate::sync::Operation::UnlockSpinGuard
                | crate::sync::Operation::IntoInnerSpinLock => {
                    features.atomic = true;
                }
                crate::sync::Operation::GuardGet | crate::sync::Operation::GuardGetMut => {}
                crate::sync::Operation::SpawnClosure { function, .. } => {
                    features.sync = true;
                    calls.insert(*function);
                    features.heap = true;
                    features.memory = true;
                    let entry = (*function, args[0].ty, expression.ty);
                    if !features.thread_entries.contains(&entry) {
                        features.thread_entries.push(entry);
                    }
                }
                _ => {
                    features.sync = true;
                }
            }
            for arg in args {
                collect_expression(arg, calls, features);
            }
        }
        E::Convert(_, _, value) | E::ConvertedLiteral(_, value, _, _) => {
            features.conversions = true;
            collect_expression(value, calls, features);
        }
        E::Permission { value, .. }
        | E::Await(value)
        | E::Not(value)
        | E::Reference(value, _)
        | E::Discard(value)
        | E::Unary(_, value)
        | E::Repeat(value, _)
        | E::Field(value, _)
        | E::Borrow(value)
        | E::BorrowTemp(value)
        | E::OrderTest(_, value)
        | E::Deref(value) => collect_expression(value, calls, features),
        E::Binary(_, left, right) | E::Assign(left, right) | E::CompoundAssign(_, left, right) => {
            collect_expression(left, calls, features);
            collect_expression(right, calls, features);
        }
        E::Index(base, index, _) | E::RawPtrIndex(base, index) => {
            features.bounds = true;
            features.indices = true;
            collect_expression(base, calls, features);
            collect_expression(index, calls, features);
        }
        E::Aggregate(fields) => {
            for (_, field) in fields {
                collect_expression(field, calls, features);
            }
        }
        E::Variant(_, Some(payload)) => collect_expression(payload, calls, features),
        E::If {
            condition, yes, no, ..
        } => {
            collect_expression(condition, calls, features);
            collect_statements(&yes.statements, calls, features);
            if let Some(tail) = &yes.tail {
                collect_expression(tail, calls, features);
            }
            collect_statements(&yes.cleanup, calls, features);
            collect_statements(&no.statements, calls, features);
            if let Some(tail) = &no.tail {
                collect_expression(tail, calls, features);
            }
            collect_statements(&no.cleanup, calls, features);
        }
        E::Match { value, arms, .. } => {
            collect_expression(value, calls, features);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    collect_expression(guard, calls, features);
                }
                collect_statements(&arm.body, calls, features);
                if let Some(tail) = &arm.tail {
                    collect_expression(tail, calls, features);
                }
                collect_statements(&arm.cleanup, calls, features);
            }
        }
        E::Try(value, result, cleanup, location) => {
            features.assertions |= location.is_some();
            features.observe(*result);
            collect_expression(value, calls, features);
            collect_statements(cleanup, calls, features);
        }
        _ => {}
    }
}

fn is_inline_eligible(program: &Program, id: usize) -> bool {
    let function = &program.functions[id];
    function.inline
        && function.boundary.is_none()
        && function.task.is_none()
        && !S::runtime_is_empty(&function.body)
        && !program.statics.iter().any(|value| value.initializer == id)
}

fn collect_direct_inline_statements(
    statements: &[S],
    calls: &mut std::collections::BTreeSet<usize>,
) {
    for statement in S::reachable_prefix(statements) {
        match statement {
            S::Local(_, value) | S::Expression(value) => {
                collect_direct_inline_expression(value, calls);
            }
            S::Uninitialized(..) | S::Break(_) | S::Continue(_) | S::VerificationBarrier(..) => {}
            S::Return {
                value,
                cleanup,
                mode,
            } => {
                if let Some(value) = value {
                    if *mode == ReturnMode::Tail {
                        match &value.kind {
                            E::Call(_, arguments) => {
                                for argument in arguments {
                                    collect_direct_inline_expression(argument, calls);
                                }
                            }
                            E::CallbackCall { callee, arguments } => {
                                collect_direct_inline_expression(callee, calls);
                                for argument in arguments {
                                    collect_direct_inline_expression(argument, calls);
                                }
                            }
                            _ => collect_direct_inline_expression(value, calls),
                        }
                    } else {
                        collect_direct_inline_expression(value, calls);
                    }
                }
                collect_direct_inline_statements(&cleanup.normal, calls);
                collect_direct_inline_statements(&cleanup.error, calls);
            }
            S::If(value, yes, no) => {
                collect_direct_inline_expression(value, calls);
                collect_direct_inline_statements(yes, calls);
                collect_direct_inline_statements(no, calls);
            }
            S::While {
                condition, body, ..
            } => {
                collect_direct_inline_expression(condition, calls);
                collect_direct_inline_statements(body, calls);
            }
            S::For {
                start, end, body, ..
            } => {
                collect_direct_inline_expression(start, calls);
                collect_direct_inline_expression(end, calls);
                collect_direct_inline_statements(body, calls);
            }
            S::Block(body) | S::Unsafe(body) => collect_direct_inline_statements(body, calls),
            S::Match { value, arms, .. } => {
                collect_direct_inline_expression(value, calls);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        collect_direct_inline_expression(guard, calls);
                    }
                    collect_direct_inline_statements(&arm.body, calls);
                    if let Some(tail) = &arm.tail {
                        collect_direct_inline_expression(tail, calls);
                    }
                    collect_direct_inline_statements(&arm.cleanup, calls);
                }
            }
        }
    }
}

fn collect_direct_inline_expression(
    expression: &Expression,
    calls: &mut std::collections::BTreeSet<usize>,
) {
    match &expression.kind {
        E::Call(id, arguments) => {
            calls.insert(*id);
            for argument in arguments {
                collect_direct_inline_expression(argument, calls);
            }
        }
        E::ClosureCall {
            function,
            environment,
            arguments,
        } => {
            calls.insert(*function);
            collect_direct_inline_expression(environment, calls);
            for argument in arguments {
                collect_direct_inline_expression(argument, calls);
            }
        }
        E::TaskCreate(_, arguments)
        | E::Closure(arguments)
        | E::Cpu(_, arguments, _)
        | E::Interior(_, arguments)
        | E::Sync(_, arguments)
        | E::Net(_, arguments)
        | E::Task(_, arguments)
        | E::Cancellation(_, arguments)
        | E::ScopedTasks(arguments)
        | E::Numeric(_, arguments)
        | E::Memory(_, arguments)
        | E::HostOs(_, arguments) => {
            for argument in arguments {
                collect_direct_inline_expression(argument, calls);
            }
        }
        E::DynamicCall {
            view: callee,
            arguments,
            ..
        }
        | E::CallbackCall { callee, arguments } => {
            collect_direct_inline_expression(callee, calls);
            for argument in arguments {
                collect_direct_inline_expression(argument, calls);
            }
        }
        E::Permission { value, .. }
        | E::Await(value)
        | E::View { data: value, .. }
        | E::OwnView { data: value, .. }
        | E::BorrowView(value)
        | E::ReleaseView(value)
        | E::Comptime(value, _)
        | E::Not(value)
        | E::Unary(_, value)
        | E::TestExpect(value, _)
        | E::Convert(_, _, value)
        | E::ConvertedLiteral(_, value, _, _)
        | E::Repeat(value, _)
        | E::Field(value, _)
        | E::Borrow(value)
        | E::BorrowTemp(value)
        | E::OrderTest(_, value)
        | E::Deref(value)
        | E::Variant(_, Some(value))
        | E::Discard(value)
        | E::Reference(value, _) => collect_direct_inline_expression(value, calls),
        E::Try(value, _, cleanup, _) => {
            collect_direct_inline_expression(value, calls);
            collect_direct_inline_statements(cleanup, calls);
        }
        E::Binary(_, left, right)
        | E::Assign(left, right)
        | E::CompoundAssign(_, left, right)
        | E::Index(left, right, _)
        | E::SliceIndex(left, right)
        | E::RawPtrIndex(left, right) => {
            collect_direct_inline_expression(left, calls);
            collect_direct_inline_expression(right, calls);
        }
        E::Aggregate(fields) => {
            for (_, field) in fields {
                collect_direct_inline_expression(field, calls);
            }
        }
        E::If {
            condition, yes, no, ..
        } => {
            collect_direct_inline_expression(condition, calls);
            collect_direct_inline_statements(&yes.statements, calls);
            if let Some(tail) = &yes.tail {
                collect_direct_inline_expression(tail, calls);
            }
            collect_direct_inline_statements(&yes.cleanup, calls);
            collect_direct_inline_statements(&no.statements, calls);
            if let Some(tail) = &no.tail {
                collect_direct_inline_expression(tail, calls);
            }
            collect_direct_inline_statements(&no.cleanup, calls);
        }
        E::Match { value, arms, .. } => {
            collect_direct_inline_expression(value, calls);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    collect_direct_inline_expression(guard, calls);
                }
                collect_direct_inline_statements(&arm.body, calls);
                if let Some(tail) = &arm.tail {
                    collect_direct_inline_expression(tail, calls);
                }
                collect_direct_inline_statements(&arm.cleanup, calls);
            }
        }
        E::Static(_)
        | E::Yield
        | E::FunctionPointer(_)
        | E::PointerSentinel(_)
        | E::Bool(_)
        | E::Integer(_)
        | E::Float(_)
        | E::String(_)
        | E::Void
        | E::Local(_)
        | E::Variant(_, None) => {}
    }
}

fn compute_c_type_digests(
    types: &crate::aggregate::Types,
) -> std::collections::HashMap<crate::aggregate::Key, String> {
    let by_key: std::collections::HashMap<crate::aggregate::Key, &crate::aggregate::Definition> =
        types.definitions.iter().map(|def| (def.key, def)).collect();
    let mut memo = std::collections::HashMap::with_capacity(types.definitions.len());
    let mut visiting = std::collections::HashSet::new();
    for def in &types.definitions {
        let _ = compute_one_c_type_digest(def.key, &by_key, &mut memo, &mut visiting);
    }
    memo
}

fn compute_one_c_type_digest(
    key: crate::aggregate::Key,
    by_key: &std::collections::HashMap<crate::aggregate::Key, &crate::aggregate::Definition>,
    memo: &mut std::collections::HashMap<crate::aggregate::Key, String>,
    visiting: &mut std::collections::HashSet<crate::aggregate::Key>,
) -> String {
    if let Some(existing) = memo.get(&key) {
        return existing.clone();
    }
    if !visiting.insert(key) {
        return crate::codec::digest(&("cycle", key)).expect("cycle key serializes");
    }
    let result = if let Some(def) = by_key.get(&key) {
        let mut hasher = crate::codec::Hasher::new();
        let _ = hasher.feed(&(def.key, def.representation, &def.name));
        match &def.shape {
            &crate::aggregate::Shape::Record {
                local,
                ref fields,
                tuple,
                resource,
                ..
            } => {
                let _ = hasher.feed(&("record", local, fields, tuple, resource));
            }
            other => {
                let _ = hasher.feed(other);
            }
        }
        let mut children = Vec::new();
        crate::check::shape_children(&def.shape, &mut children);
        for ty in children {
            if let Type::Aggregate(child) = ty {
                let child_digest = compute_one_c_type_digest(child, by_key, memo, visiting);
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

fn hash_type_digest(
    hasher: &mut crate::codec::Hasher,
    type_digests: &std::collections::HashMap<crate::aggregate::Key, String>,
    ty: Type,
) {
    if let Type::Aggregate(key) = ty
        && let Some(digest) = type_digests.get(&key)
    {
        let _ = hasher.feed(digest);
    }
}

fn hash_fn_signature(
    type_digests: &std::collections::HashMap<crate::aggregate::Key, String>,
    function: &crate::check::Function,
    external_linkage: bool,
    callback_target: bool,
    is_static_initializer: bool,
) -> String {
    let mut hasher = crate::codec::Hasher::new();
    let _ = hasher.feed(&(
        function.portable,
        function.inline,
        function.transfer,
        function.task,
        function.boundary,
        &function.symbol,
        function.private,
        function.public,
        function.specialization,
        function.generated,
        &function.parameters,
        function.result,
        external_linkage,
        callback_target,
        is_static_initializer,
    ));
    if let Some(task) = function.task {
        hash_type_digest(&mut hasher, type_digests, task);
    }
    for (_, ty) in &function.parameters {
        hash_type_digest(&mut hasher, type_digests, *ty);
    }
    hash_type_digest(&mut hasher, type_digests, function.result);
    hasher.finish()
}

fn hash_checked_body(
    program: &Program,
    type_digests: &std::collections::HashMap<crate::aggregate::Key, String>,
    body: &[S],
) -> String {
    let mut hasher = crate::codec::Hasher::new();
    hash_statements(&mut hasher, program, type_digests, body);
    hasher.finish()
}

fn hash_statements(
    hasher: &mut crate::codec::Hasher,
    program: &Program,
    type_digests: &std::collections::HashMap<crate::aggregate::Key, String>,
    statements: &[S],
) {
    let runtime = statements
        .iter()
        .filter(|s| !matches!(s, S::VerificationBarrier(..)));
    let _ = hasher.feed(&runtime.clone().count());
    for statement in runtime {
        match statement {
            S::VerificationBarrier(..) => {}
            S::Local(id, value) => {
                hasher.update(&[0]);
                let _ = hasher.feed(id);
                hash_expression(hasher, program, type_digests, value);
            }
            S::Uninitialized(id, ty) => {
                hasher.update(&[1]);
                let _ = hasher.feed(&(id, ty));
                hash_type_digest(hasher, type_digests, *ty);
            }
            S::Return {
                value,
                cleanup,
                mode,
            } => {
                hasher.update(&[2]);
                let _ = hasher.feed(&(mode, value.is_some()));
                if let Some(value) = value {
                    hash_expression(hasher, program, type_digests, value);
                }
                hash_statements(hasher, program, type_digests, &cleanup.normal);
                hash_statements(hasher, program, type_digests, &cleanup.error);
            }
            S::If(cond, yes, no) => {
                hasher.update(&[3]);
                hash_expression(hasher, program, type_digests, cond);
                hash_statements(hasher, program, type_digests, yes);
                hash_statements(hasher, program, type_digests, no);
            }
            S::While {
                id,
                targeted,
                condition,
                body,
            } => {
                hasher.update(&[4]);
                let _ = hasher.feed(&(id, targeted));
                hash_expression(hasher, program, type_digests, condition);
                hash_statements(hasher, program, type_digests, body);
            }
            S::For {
                id,
                targeted,
                var,
                start,
                end,
                inclusive,
                body,
            } => {
                hasher.update(&[5]);
                let _ = hasher.feed(&(id, targeted, var, inclusive));
                hash_expression(hasher, program, type_digests, start);
                hash_expression(hasher, program, type_digests, end);
                hash_statements(hasher, program, type_digests, body);
            }
            S::Break(label) => {
                hasher.update(&[6]);
                let _ = hasher.feed(label);
            }
            S::Continue(label) => {
                hasher.update(&[7]);
                let _ = hasher.feed(label);
            }
            S::Block(body) | S::Unsafe(body) => {
                hasher.update(&[8]);
                hash_statements(hasher, program, type_digests, body);
            }
            S::Expression(value) => {
                hasher.update(&[9]);
                hash_expression(hasher, program, type_digests, value);
            }
            S::Match {
                dispatch,
                diverges,
                value,
                arms,
            } => {
                hasher.update(&[10]);
                let _ = hasher.feed(&(dispatch, diverges));
                hash_expression(hasher, program, type_digests, value);
                let _ = hasher.feed(&arms.len());
                for arm in arms {
                    hash_arm(hasher, program, type_digests, arm);
                }
            }
        }
    }
}

fn hash_arm(
    hasher: &mut crate::codec::Hasher,
    program: &Program,
    type_digests: &std::collections::HashMap<crate::aggregate::Key, String>,
    arm: &crate::check::Arm,
) {
    let _ = hasher.feed(&(
        arm.tag,
        &arm.literal,
        &arm.bindings,
        arm.guard.is_some(),
        arm.tail.is_some(),
    ));
    for (_, _, ty) in &arm.bindings {
        hash_type_digest(hasher, type_digests, *ty);
    }
    if let Some(guard) = &arm.guard {
        hash_expression(hasher, program, type_digests, guard);
    }
    hash_statements(hasher, program, type_digests, &arm.body);
    if let Some(tail) = &arm.tail {
        hash_expression(hasher, program, type_digests, tail);
    }
    hash_statements(hasher, program, type_digests, &arm.cleanup);
}

fn fn_symbol(program: &Program, id: usize) -> &str {
    program
        .functions
        .get(id)
        .map_or("", |function| function.symbol.as_str())
}

fn hash_expression(
    hasher: &mut crate::codec::Hasher,
    program: &Program,
    type_digests: &std::collections::HashMap<crate::aggregate::Key, String>,
    expr: &Expression,
) {
    let _ = hasher.feed(&expr.ty);
    hash_type_digest(hasher, type_digests, expr.ty);
    match &expr.kind {
        E::Static(id) => {
            hasher.update(&[0]);
            let sym = program
                .statics
                .get(*id)
                .map_or("", |value| value.symbol.as_str());
            let _ = hasher.feed(sym);
        }
        E::Cpu(op, values, _offset) => {
            hasher.update(&[1]);
            let _ = hasher.feed(&(op, values.len()));
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::Interior(op, values) => {
            hasher.update(&[2]);
            let _ = hasher.feed(&(op, values.len()));
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::Sync(op, values) => {
            hasher.update(&[3]);
            match op {
                crate::sync::Operation::SpawnClosure {
                    function, scoped, ..
                } => {
                    let _ = hasher.feed(&("spawn-closure", fn_symbol(program, *function), *scoped));
                }
                other => {
                    let _ = hasher.feed(other);
                }
            }
            let _ = hasher.feed(&values.len());
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::Net(op, values) => {
            hasher.update(&[4]);
            let _ = hasher.feed(&(op, values.len()));
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::Permission {
            shared,
            ty,
            offset: _,
            value,
        } => {
            hasher.update(&[5]);
            let _ = hasher.feed(&(*shared, *ty));
            hash_type_digest(hasher, type_digests, *ty);
            hash_expression(hasher, program, type_digests, value);
        }
        E::TaskCreate(id, args) => {
            hasher.update(&[6]);
            let is_abstract = program
                .types
                .task(expr.ty)
                .is_some_and(|(_, task)| task.function.starts_with("$abstract_task_"));
            let _ = hasher.feed(if is_abstract {
                "$abstract"
            } else {
                fn_symbol(program, *id)
            });
            let _ = hasher.feed(&args.len());
            for arg in args {
                hash_expression(hasher, program, type_digests, arg);
            }
        }
        E::Task(op, values) => {
            hasher.update(&[7]);
            let _ = hasher.feed(&(op, values.len()));
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::Cancellation(op, values) => {
            hasher.update(&[8]);
            let _ = hasher.feed(&(op, values.len()));
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::Await(value) => {
            hasher.update(&[9]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::ScopedTasks(values) => {
            hasher.update(&[10]);
            let _ = hasher.feed(&values.len());
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::Yield => hasher.update(&[11]),
        E::Closure(values) => {
            hasher.update(&[12]);
            let _ = hasher.feed(&values.len());
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::ClosureCall {
            function,
            environment,
            arguments,
        } => {
            hasher.update(&[13]);
            let _ = hasher.feed(&(fn_symbol(program, *function), arguments.len()));
            hash_expression(hasher, program, type_digests, environment);
            for arg in arguments {
                hash_expression(hasher, program, type_digests, arg);
            }
        }
        E::View { data, methods } => {
            hasher.update(&[14]);
            let _ = hasher.feed(&methods.len());
            for &id in methods {
                let _ = hasher.feed(fn_symbol(program, id));
            }
            hash_expression(hasher, program, type_digests, data);
        }
        E::OwnView {
            data,
            view,
            methods,
            release,
        } => {
            hasher.update(&[15]);
            let _ = hasher.feed(&(*view, methods.len(), fn_symbol(program, *release)));
            hash_type_digest(hasher, type_digests, *view);
            for &id in methods {
                let _ = hasher.feed(fn_symbol(program, id));
            }
            hash_expression(hasher, program, type_digests, data);
        }
        E::BorrowView(value) => {
            hasher.update(&[16]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::ReleaseView(value) => {
            hasher.update(&[17]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::DynamicCall {
            view,
            slot,
            arguments,
        } => {
            hasher.update(&[18]);
            let _ = hasher.feed(&(*slot, arguments.len()));
            hash_expression(hasher, program, type_digests, view);
            for arg in arguments {
                hash_expression(hasher, program, type_digests, arg);
            }
        }
        E::FunctionPointer(id) => {
            hasher.update(&[19]);
            let _ = hasher.feed(fn_symbol(program, *id));
        }
        E::CallbackCall { callee, arguments } => {
            hasher.update(&[20]);
            let _ = hasher.feed(&arguments.len());
            hash_expression(hasher, program, type_digests, callee);
            for arg in arguments {
                hash_expression(hasher, program, type_digests, arg);
            }
        }
        E::Bool(v) => {
            hasher.update(&[21]);
            let _ = hasher.feed(v);
        }
        E::Integer(v) => {
            hasher.update(&[22]);
            let _ = hasher.feed(v);
        }
        E::Float(v) => {
            hasher.update(&[23]);
            let _ = hasher.feed(v);
        }
        E::String(v) => {
            hasher.update(&[24]);
            let _ = hasher.feed(v);
        }
        E::Comptime(inner, _offset) => {
            hasher.update(&[25]);
            hash_expression(hasher, program, type_digests, inner);
        }
        E::Void => hasher.update(&[26]),
        E::Local(id) => {
            hasher.update(&[27]);
            let _ = hasher.feed(id);
        }
        E::Not(value) => {
            hasher.update(&[28]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Unary(op, value) => {
            hasher.update(&[29]);
            let _ = hasher.feed(op);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Binary(op, left, right) => {
            hasher.update(&[30]);
            let _ = hasher.feed(op);
            hash_expression(hasher, program, type_digests, left);
            hash_expression(hasher, program, type_digests, right);
        }
        E::Call(id, args) => {
            hasher.update(&[31]);
            let _ = hasher.feed(&(fn_symbol(program, *id), args.len()));
            for arg in args {
                hash_expression(hasher, program, type_digests, arg);
            }
        }
        E::Numeric(op, values) => {
            hasher.update(&[32]);
            let _ = hasher.feed(&(op, values.len()));
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::TestExpect(value, label) => {
            hasher.update(&[33]);
            let _ = hasher.feed(label);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Convert(mode, num, value) => {
            hasher.update(&[34]);
            let _ = hasher.feed(&(mode, num));
            hash_expression(hasher, program, type_digests, value);
        }
        E::ConvertedLiteral(mode, value, flag, _) => {
            hasher.update(&[35]);
            let _ = hasher.feed(&(mode, flag));
            hash_expression(hasher, program, type_digests, value);
        }
        E::Assign(left, right) => {
            hasher.update(&[36]);
            hash_expression(hasher, program, type_digests, left);
            hash_expression(hasher, program, type_digests, right);
        }
        E::CompoundAssign(op, left, right) => {
            hasher.update(&[37]);
            let _ = hasher.feed(op);
            hash_expression(hasher, program, type_digests, left);
            hash_expression(hasher, program, type_digests, right);
        }
        E::Aggregate(fields) => {
            hasher.update(&[38]);
            let _ = hasher.feed(&fields.len());
            for (index, field) in fields {
                let _ = hasher.feed(index);
                hash_expression(hasher, program, type_digests, field);
            }
        }
        E::Repeat(value, count) => {
            hasher.update(&[39]);
            let _ = hasher.feed(count);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Field(value, index) => {
            hasher.update(&[40]);
            let _ = hasher.feed(index);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Index(left, right, site) => {
            hasher.update(&[41]);
            let _ = hasher.feed(&site.length);
            hash_expression(hasher, program, type_digests, left);
            hash_expression(hasher, program, type_digests, right);
        }
        E::Borrow(value) => {
            hasher.update(&[42]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::BorrowTemp(value) => {
            hasher.update(&[43]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::OrderTest(op, value) => {
            hasher.update(&[44]);
            let _ = hasher.feed(op);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Deref(value) => {
            hasher.update(&[45]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Variant(tag, payload) => {
            hasher.update(&[46]);
            let _ = hasher.feed(&(*tag, payload.is_some()));
            if let Some(payload) = payload {
                hash_expression(hasher, program, type_digests, payload);
            }
        }
        E::Try(value, ty, cleanup, location) => {
            hasher.update(&[47]);
            let _ = hasher.feed(&(*ty, location));
            hash_type_digest(hasher, type_digests, *ty);
            hash_expression(hasher, program, type_digests, value);
            hash_statements(hasher, program, type_digests, cleanup);
        }
        E::Discard(value) => {
            hasher.update(&[48]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Reference(value, _slot) => {
            hasher.update(&[49]);
            hash_expression(hasher, program, type_digests, value);
        }
        E::Memory(op, values) => {
            hasher.update(&[50]);
            let _ = hasher.feed(&(op, values.len()));
            if let crate::memory::Operation::SizeOf(target)
            | crate::memory::Operation::AlignOf(target) = op
            {
                hash_type_digest(hasher, type_digests, *target);
            }
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::HostOs(op, values) => {
            hasher.update(&[52]);
            let _ = hasher.feed(&(op, values.len()));
            for value in values {
                hash_expression(hasher, program, type_digests, value);
            }
        }
        E::SliceIndex(left, right) => {
            hasher.update(&[53]);
            hash_expression(hasher, program, type_digests, left);
            hash_expression(hasher, program, type_digests, right);
        }
        E::RawPtrIndex(left, right) => {
            hasher.update(&[54]);
            hash_expression(hasher, program, type_digests, left);
            hash_expression(hasher, program, type_digests, right);
        }
        E::If {
            condition,
            yes,
            no,
            diverges,
            ..
        } => {
            hasher.update(&[55]);
            let _ = hasher.feed(diverges);
            hash_expression(hasher, program, type_digests, condition);
            for block in [yes, no] {
                hash_statements(hasher, program, type_digests, &block.statements);
                let _ = hasher.feed(&block.tail.is_some());
                if let Some(tail) = &block.tail {
                    hash_expression(hasher, program, type_digests, tail);
                }
                hash_statements(hasher, program, type_digests, &block.cleanup);
            }
        }
        E::Match {
            value,
            arms,
            diverges,
        } => {
            hasher.update(&[56]);
            let _ = hasher.feed(diverges);
            hash_expression(hasher, program, type_digests, value);
            let _ = hasher.feed(&arms.len());
            for arm in arms {
                hash_arm(hasher, program, type_digests, arm);
            }
        }
        E::PointerSentinel(address) => {
            hasher.update(&[57]);
            let _ = hasher.feed(address);
        }
    }
}

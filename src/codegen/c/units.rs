use super::{E, Emitter, Expression, Program, S, Type, c_type, dynamic, signature, tasks, types};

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

impl Unit {
    pub fn digest(&self) -> String {
        self.cached_digest
            .clone()
            .unwrap_or_else(|| crate::fingerprint::bytes(self.code.as_bytes()))
    }
}

#[derive(Default)]
pub(super) struct Features {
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
    pub(super) utf8: bool,
    pub(super) ascii: bool,
    pub(super) search: bool,
    pub(super) bitops: bool,
    pub(super) decimal: bool,
    pub(super) fmt: bool,
    pub(super) indices: bool,
    pub(super) floating: bool,
    pub(super) conversions: bool,
    pub(super) callback_call: bool,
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
                        | crate::sync::Kind::RwWriteGuard(inner) => vec![*inner],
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

pub fn emit(
    program: &Program,
    project: &crate::project::Project,
    runtime_checks: bool,
    float_mode: crate::config::FloatMode,
    artifacts: bool,
    cache: Option<&crate::cache::Cache>,
) -> Result<Vec<Unit>, crate::diagnostics::Failure> {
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
    let strict_float_boundaries = program_features.floating && !float_mode.is_fast();
    let callback_targets = program_features.callback_targets;
    let frame_phase = crate::metrics::phase("emit_frames");
    let frames = tasks::frames(program, runtime_checks, float_mode, strict_float_boundaries);
    drop(frame_phase);
    let separate = artifacts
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
    for function in &program.functions {
        let mut calls = std::collections::BTreeSet::new();
        collect_statements(&function.body, &mut calls, &mut Features::default());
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
    let declarations: Vec<_> = program
        .functions
        .iter()
        .map(|function| {
            (
                function.portable,
                function.inline,
                function.transfer,
                function.task,
                function.boundary,
                &function.symbol,
                function.file,
                function.private,
                function.specialization,
                function.generated,
                &function.parameters,
                function.result,
            )
        })
        .collect();
    let statics: Vec<_> = program
        .statics
        .iter()
        .map(|value| {
            (
                &value.name,
                &value.symbol,
                value.file,
                value.mutable,
                value.visibility,
                value.ty,
                value.initializer,
            )
        })
        .collect();
    let global_input = crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            "zeo-c-input-v6",
            crate::fingerprint::bytes(super::bundled::UTF8.source.as_bytes()),
            crate::fingerprint::bytes(super::bundled::DECIMAL.source.as_bytes()),
            crate::fingerprint::bytes(super::bundled::CAPACITY.source.as_bytes()),
            &program.types,
            &declarations,
            &statics,
            program.main,
            &program.test_cases,
            &project.settings,
            project.kind,
            &project.entry,
            (
                runtime_checks,
                float_mode,
                strict_float_boundaries,
                &callback_targets,
            ),
            separate,
            &cross_unit,
            cache.map(crate::cache::Cache::compiler_id),
        ))
        .expect("checked codegen inputs serialize"),
    );
    let body_inputs: Vec<_> = program
        .functions
        .iter()
        .map(|function| {
            crate::fingerprint::bytes(
                &serde_json::to_vec(&function.body).expect("checked body serializes"),
            )
        })
        .collect();
    let function_lines: Vec<usize> = program
        .functions
        .iter()
        .map(|function| {
            let source = &project.sources[function.file];
            source.text[..function.offset]
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
                + 1
        })
        .collect();
    let source_inputs: Vec<_> = project
        .sources
        .iter()
        .map(|source| {
            crate::fingerprint::bytes(
                &serde_json::to_vec(&(&source.path, &source.text))
                    .expect("source location serializes"),
            )
        })
        .collect();
    let mut utf8 = None;
    let mut decimal = None;
    let mut capacity = None;
    let mut units = groups.into_iter().zip(group_inlined).map(|((file, members, standalone, specialization), unit_inlined)| {
        let _unit_phase = crate::metrics::phase("emit_unit");
        let identity = if standalone { format!("{}#{}", project.sources[file].logical, program.functions[members[0]].symbol) } else { project.sources[file].logical.clone() };
        let unit_input = |frame_ids: &[usize], inlined_ids: &[usize]| {
            (frame_ids.iter().all(|id| *id < body_inputs.len())
                && inlined_ids.iter().all(|id| *id < body_inputs.len()))
            .then(|| {
                crate::fingerprint::bytes(
                    &serde_json::to_vec(&(
                        &global_input,
                        &source_inputs[file],
                        members.iter().map(|id| &body_inputs[*id]).collect::<Vec<_>>(),
                        frame_ids.iter().map(|id| &body_inputs[*id]).collect::<Vec<_>>(),
                        inlined_ids
                            .iter()
                            .map(|id| {
                                (
                                    &body_inputs[*id],
                                    &project.sources[program.functions[*id].file].path,
                                    function_lines[*id],
                                )
                            })
                            .collect::<Vec<_>>(),
                    ))
                    .expect("codegen unit input serializes"),
                )
            })
        };
        if let Some(saved) = cache.and_then(|cache| cache.cached_codegen(&identity))
            && saved.inlined == unit_inlined
            && unit_input(&saved.frames, &saved.inlined).as_deref() == Some(saved.input.as_str())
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
        let frame_ids: Vec<_> = features.frames.iter().copied().collect();
        let input = unit_input(&frame_ids, &unit_inlined).expect("checked frame and inlined ids");
        crate::metrics::count("c_units_emitted", 1);
        let mut emitter = Emitter { output: String::from("#if !defined(_WIN32) && !defined(__wasm__)\n#ifndef _POSIX_C_SOURCE\n#define _POSIX_C_SOURCE 200809L\n#endif\n#ifndef _DEFAULT_SOURCE\n#define _DEFAULT_SOURCE\n#endif\n#endif\n#include <stdbool.h>\n#include <stddef.h>\n#include <stdint.h>\n#include <limits.h>\n#if defined(__wasm__) && !defined(__wasi__)\n#define memmove __builtin_memmove\n#define memcpy __builtin_memcpy\n#define memset __builtin_memset\n#define memcmp __builtin_memcmp\n#define strlen __builtin_strlen\n#else\n#include <string.h>\n#endif\n_Static_assert(INT_MAX >= INT32_MAX, \"host requires at least 32-bit int\");\n"), next: 0, program, mapping: String::new(), runtime_checks, float_mode, strict_float_boundaries, inlined_callees: std::collections::BTreeSet::new(), task_state: None, threaded_dispatch: Vec::new(), inner_loop_depth: 0 };
        emitter.output.push_str(&crate::arithmetic::integer::helpers(runtime_checks));
        if features.bitops { emitter.output.push_str(include_str!("../runtime/bitops.c")); }
        if features.indices {
            emitter.line(&format!("_Static_assert(sizeof(uintptr_t) * CHAR_BIT == {}, \"unsupported C target index width: selected Zeo and C target must agree\");", project.settings.pointer_bits));
        }
        if strict_float_boundaries && unit_has_float_boundary { emitter.output.push_str(crate::arithmetic::float::env_helper()); }
        if features.floating { emitter.output.push_str(&crate::arithmetic::float::helpers(float_mode)); }
        if features.conversions || features.decimal { emitter.output.push_str(crate::arithmetic::convert::helpers()); if features.floating { emitter.output.push_str(crate::arithmetic::convert::float_helpers()); } }
        if features.assertions { emitter.line("#if !(defined(__wasm__) && !defined(__wasi__))\n#include <stdio.h>\n#include <stdlib.h>\n#endif"); }
        if features.bounds && runtime_checks { emitter.line("#if defined(__wasm__) && !defined(__wasi__)\nstatic inline void zeo_bounds_failure(void) { __builtin_trap(); }\n#else\nstatic inline void zeo_bounds_failure(void) { fputs(\"Zeo panic: array index out of bounds\\n\", stderr); fflush(stderr); _Exit(101); }\n#endif"); }
        let single_threaded = project.settings.single_threaded || !project.settings.atomic32;
        if (features.atomic || features.sync) && single_threaded {
            emitter.line("#define ZEO_SINGLE_THREADED 1");
        }
        if features.atomic {
            if single_threaded {
                emitter.output.push_str(include_str!("../runtime/atomic_single_threaded.c"));
            } else {
                emitter.output.push_str(include_str!("../runtime/atomic.c"));
            }
            emitter.line("");
        }
        if features.memory {
            emitter.output.push_str(include_str!("../runtime/memory.c"));
            let helper = match &capacity {
                Some(code) => code,
                None => capacity.insert(super::bundled::CAPACITY.emit(&project.settings, runtime_checks)?),
            };
            emitter.output.push_str(helper);
        }
        if features.utf8 || features.ascii || features.search { emitter.output.push_str(include_str!("../runtime/byte_vectors.h")); }
        if features.search { emitter.output.push_str(include_str!("../runtime/search.c")); }
        if features.utf8 || features.ascii { emitter.output.push_str(include_str!("../runtime/ascii.c")); }
        if features.exec { emitter.output.push_str(include_str!("../runtime/exec.c")); }
        if features.net { emitter.output.push_str(include_str!("../runtime/net.c")); }
        if features.sync { emitter.output.push_str(include_str!("../runtime/sync.c")); }
        if features.threads { emitter.output.push_str(include_str!("../runtime/cpu.c")); }
        if features.host_os { emitter.output.push_str(include_str!("../runtime/host_os.c")); }
        if features.dl { emitter.output.push_str(include_str!("../runtime/dl.c")); }
        if features.heap { emitter.output.push_str(include_str!("../runtime/heap.c")); }
        if features.map { emitter.output.push_str(include_str!("../runtime/map.c")); }
        if features.buffer_ops { emitter.output.push_str(include_str!("../runtime/buffer.c")); emitter.output.push_str(include_str!("../runtime/release.c")); }
        if features.decimal {
            let helper = match &decimal {
                Some(code) => code,
                None => decimal.insert(super::bundled::DECIMAL.emit(&project.settings, runtime_checks)?),
            };
            emitter.output.push_str(helper);
            emitter.output.push_str(include_str!("../runtime/decimal.c"));
        }
        if features.utf8 {
            let validator = match &utf8 {
                Some(code) => code,
                None => utf8.insert(super::bundled::UTF8.emit(&project.settings, runtime_checks)?),
            };
            emitter.output.push_str(validator);
        }
        if features.text { emitter.output.push_str(include_str!("../runtime/text.c")); }
        if features.fmt { emitter.output.push_str(include_str!("../runtime/fmt.c")); }
        if features.musttail {
            emitter.line("#if defined(__has_attribute)\n#if __has_attribute(musttail)\n#define ZEO_MUSTTAIL __attribute__((musttail))\n#else\n#define ZEO_MUSTTAIL\n#endif\n#else\n#define ZEO_MUSTTAIL\n#endif");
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
            let callee_source = &project.sources[function.file];
            let line = function_lines[id];
            let path = std::path::absolute(&callee_source.path).unwrap_or_else(|_| callee_source.path.clone());
            let path = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
            emitter.mapping = format!("#line {line} \"{path}\"\n");
            emitter.line(&format!("{} {{", types::inline_signature(function)));
            emitter.statements(&function.body);
            emitter.line("}");
        }
        for &id in &members {
            let function = &program.functions[id];
            emitter.next = 0;
            if function.boundary == Some(crate::syntax::Boundary::Import) || program.statics.iter().any(|value| value.initializer == id) { continue; }
            let source = &project.sources[file];
            let line = source.text[..function.offset].bytes().filter(|&b| b == b'\n').count() + 1;
            let path = std::path::absolute(&source.path).unwrap_or_else(|_| source.path.clone());
            let path = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
            emitter.mapping = format!("#line {line} \"{path}\"\n");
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
            if function.task.is_some() { emitter.task_constructor(function); } else { emitter.statements(&function.body); }
            emitter.line("}");
            if let Some(frame) = frames.get(&id) { emitter.output.push_str(&frame.code); }
        }
        if let Some(main) = program.main && members.contains(&main) {
            emitter.mapping = "#line 1 \"<zeo-generated>\"\n".into();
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
                    frames: frame_ids,
                    inlined: unit_inlined,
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
            program,
            &global_input,
            strict_float_boundaries,
            cache,
        )?);
    }
    Ok(units)
}

fn emit_test_harness_unit(
    program: &Program,
    global_input: &str,
    strict_float_boundaries: bool,
    cache: Option<&crate::cache::Cache>,
) -> Result<Unit, String> {
    use std::fmt::Write as _;

    let _unit_phase = crate::metrics::phase("emit_unit");
    let identity = String::from("$test_harness");
    let case_refs: Vec<_> = program
        .test_cases
        .iter()
        .map(|&id| (&program.functions[id].symbol, program.functions[id].result))
        .collect();
    let input = crate::fingerprint::bytes(
        &serde_json::to_vec(&(global_input, &case_refs, strict_float_boundaries))
            .expect("test harness codegen input serializes"),
    );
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
    let task_frames = tasks::frames(program, true, crate::config::FloatMode::Strict, false);
    tasks::expand_frames(&mut features, program, &task_frames);
    let mut emitter = Emitter {
        program,
        output: String::new(),
        next: 0,
        mapping: String::new(),
        runtime_checks: true,
        float_mode: crate::config::FloatMode::Strict,
        strict_float_boundaries: false,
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
    for statement in statements {
        match statement {
            S::Local(_, value) | S::Expression(value) => collect_expression(value, calls, features),
            S::Uninitialized(_, ty) => features.observe(*ty),
            S::Return {
                value,
                cleanup,
                tail,
            } => {
                features.musttail |= *tail;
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
            S::Block(body) => collect_statements(body, calls, features),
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
            features.text |= matches!(op, crate::memory::Operation::Text(_));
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
            );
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
        E::Fmt(op, args) => {
            features.decimal |= matches!(op, crate::fmt::Operation::ParseI64Slice);
            features.fmt = true;
            features.memory = true;
            features.indices = true;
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
            features.sync = true;
            if let crate::sync::Operation::SpawnClosure { function, .. } = op {
                calls.insert(*function);
                features.heap = true;
                features.memory = true;
                let entry = (*function, args[0].ty, expression.ty);
                if !features.thread_entries.contains(&entry) {
                    features.thread_entries.push(entry);
                }
            }
            for arg in args {
                collect_expression(arg, calls, features);
            }
        }
        E::Convert(_, _, value) | E::ConvertedLiteral(_, value, _) => {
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
        && !function.body.is_empty()
        && !program.statics.iter().any(|value| value.initializer == id)
}

fn collect_direct_inline_statements(
    statements: &[S],
    calls: &mut std::collections::BTreeSet<usize>,
) {
    for statement in statements {
        match statement {
            S::Local(_, value) | S::Expression(value) => {
                collect_direct_inline_expression(value, calls);
            }
            S::Uninitialized(_, _) | S::Break(_) | S::Continue(_) => {}
            S::Return {
                value,
                cleanup,
                tail,
            } => {
                if let Some(value) = value {
                    if *tail {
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
            S::Block(body) => collect_direct_inline_statements(body, calls),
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
        | E::Fmt(_, arguments)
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
        | E::ConvertedLiteral(_, value, _)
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
        | E::Bool(_)
        | E::Integer(_)
        | E::Float(_)
        | E::String(_)
        | E::Void
        | E::Local(_)
        | E::Variant(_, None) => {}
    }
}

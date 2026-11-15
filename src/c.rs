use crate::check::{Expression, ExpressionKind as E, Function, Program, Statement as S, Type};
mod cancellation;
mod cpu;
mod dynamic;
mod interior;
mod memory;
mod region_owners;
mod statics;
mod tasks;
mod text;
mod vector;

pub struct Unit {
    pub threads: bool,
    pub identity: String,
    pub specialization: bool,
    pub code: String,
    pub cached_digest: Option<String>,
    pub floating: bool,
}

impl Unit {
    pub fn digest(&self) -> String {
        self.cached_digest
            .clone()
            .unwrap_or_else(|| crate::fingerprint::bytes(self.code.as_bytes()))
    }
}

#[derive(Default)]
struct Features {
    statics: std::collections::BTreeSet<usize>,
    threads: bool,
    atomic: bool,
    frames: std::collections::BTreeSet<usize>,
    tables: Vec<dynamic::Table>,
    releases: std::collections::BTreeSet<usize>,
    memory: bool,
    heap: bool,
    buffer_ops: bool,
    text: bool,
    indices: bool,
    floating: bool,
    conversions: bool,
    aggregates: std::collections::BTreeSet<crate::aggregate::Key>,
    bounds: bool,
    assertions: bool,
}
impl Features {
    fn observe(&mut self, ty: Type) {
        if let Type::Aggregate(key) = ty {
            self.aggregates.insert(key);
        }
        self.indices |= ty.is_index();
        self.floating |= matches!(
            ty,
            Type::Float(_) | Type::Checked(crate::arithmetic::convert::Number::Float(_))
        );
    }
    fn expand(&mut self, types: &crate::aggregate::Types) {
        let mut pending: Vec<_> = self.aggregates.iter().copied().collect();
        while let Some(key) = pending.pop() {
            let children: Vec<_> = match types.get(key) {
                crate::aggregate::Shape::Interior(kind) => {
                    self.atomic |= *kind == crate::interior::Kind::Atomic;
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
                crate::aggregate::Shape::Memory(_) => {
                    self.memory = true;
                    self.indices = true;
                    Vec::new()
                }
                crate::aggregate::Shape::Record { fields, .. } => {
                    fields.iter().map(|f| f.ty).collect()
                }
                crate::aggregate::Shape::Tuple(elements) => elements.clone(),
                crate::aggregate::Shape::Array { element, .. }
                | crate::aggregate::Shape::Reference { inner: element, .. } => vec![*element],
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
    artifacts: bool,
    cache: Option<&crate::cache::Cache>,
) -> Result<Vec<Unit>, crate::diagnostics::Failure> {
    let frame_phase = crate::metrics::phase("emit_frames");
    let frames = tasks::frames(program, runtime_checks);
    drop(frame_phase);
    let separate = artifacts
        && program
            .functions
            .iter()
            .any(|function| function.specialization);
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
    let declarations: Vec<_> = program
        .functions
        .iter()
        .map(|function| {
            (
                function.portable,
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
            "zeo-c-input-v1",
            &program.types,
            &declarations,
            &statics,
            program.main,
            &project.settings,
            project.kind,
            &project.entry,
            runtime_checks,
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
    groups.into_iter().map(|(file, members, standalone, specialization)| {
        let _unit_phase = crate::metrics::phase("emit_unit");
        let identity = if standalone { format!("{}#{}", project.sources[file].logical, program.functions[members[0]].symbol) } else { project.sources[file].logical.clone() };
        let unit_input = |frame_ids: &[usize]| {
            frame_ids.iter().all(|id| *id < body_inputs.len()).then(|| {
                crate::fingerprint::bytes(
                    &serde_json::to_vec(&(
                        &global_input,
                        &source_inputs[file],
                        members.iter().map(|id| &body_inputs[*id]).collect::<Vec<_>>(),
                        frame_ids.iter().map(|id| &body_inputs[*id]).collect::<Vec<_>>(),
                    ))
                    .expect("codegen unit input serializes"),
                )
            })
        };
        if let Some(saved) = cache.and_then(|cache| cache.cached_codegen(&identity))
            && unit_input(&saved.frames).as_deref() == Some(saved.input.as_str())
        {
            crate::metrics::count("c_units_reused", 1);
            return Ok(Unit { threads: saved.threads, identity, specialization, code: String::new(), cached_digest: Some(saved.digest), floating: saved.floating });
        }
        let mut needed = std::collections::BTreeSet::new();
        let mut features = Features::default();
        for &id in &members {
            let function = &program.functions[id];
            needed.insert(id);
            if function.task.is_some() { features.frames.insert(id); }
            collect_statements(&function.body, &mut needed, &mut features);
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
        let frame_ids: Vec<_> = features.frames.iter().copied().collect();
        let input = unit_input(&frame_ids).expect("checked frame ids");
        crate::metrics::count("c_units_emitted", 1);
        let mut emitter = Emitter { output: String::from("#include <stdbool.h>\n#include <stdint.h>\n#include <limits.h>\n#include <string.h>\n_Static_assert(INT_MAX >= INT32_MAX, \"host requires at least 32-bit int\");\n"), next: 0, program, mapping: String::new(), runtime_checks, task_state: None };
        emitter.output.push_str(&crate::arithmetic::integer::helpers(runtime_checks));
        if features.indices {
            emitter.line(&format!("_Static_assert(sizeof(uintptr_t) * CHAR_BIT == {}, \"unsupported C target index width: selected Zeo and C target must agree\");", project.settings.pointer_bits));
        }
        if features.floating { emitter.output.push_str(crate::arithmetic::float::helpers()); }
        if features.conversions { emitter.output.push_str(crate::arithmetic::convert::helpers()); if features.floating { emitter.output.push_str(crate::arithmetic::convert::float_helpers()); } }
        if features.assertions { emitter.line("#include <stdio.h>\n#include <stdlib.h>"); }
        if features.bounds && runtime_checks { emitter.line("static inline void zeo_bounds_failure(void) { fputs(\"Zeo panic: array index out of bounds\\n\", stderr); fflush(stderr); _Exit(101); }"); }
        if features.atomic { emitter.output.push_str(include_str!("runtime/atomic.c")); }
        if features.threads { emitter.output.push_str(include_str!("runtime/cpu.c")); }
        if features.memory { emitter.output.push_str(include_str!("runtime/memory.c")); }
        if features.buffer_ops { emitter.output.push_str(include_str!("runtime/buffer.c")); }
        if features.heap { emitter.output.push_str(include_str!("runtime/heap.c")); }
        if features.text { emitter.output.push_str(include_str!("runtime/utf8.c")); emitter.output.push_str(include_str!("runtime/text.c")); }
        emitter.task_definitions(&features, &frames).map_err(|id| project.sources[program.functions[id].file].diagnostic(crate::syntax::Diagnostic::new(program.functions[id].offset,"recursive caller-owned async frames require an explicit indirection and are not supported")))?;
        emitter.statics(&features, &members);
        let shared = project.kind == crate::config::ArtifactKind::SharedLibrary;
        emitter.line(if shared { "#if defined(_WIN32)\n#define ZEO_EXPORT __declspec(dllexport)\n#else\n#define ZEO_EXPORT __attribute__((visibility(\"default\")))\n#endif" } else { "#define ZEO_EXPORT" });
        for id in needed { if program.statics.iter().any(|value| value.initializer == id) { continue; } emitter.line(&format!("{};", signature(&program.functions[id], separate || cross_unit.contains(&id)))); }
        for &id in &features.frames { emitter.line(&format!("bool {}_poll({}_frame *zeo_frame);", program.functions[id].symbol, program.functions[id].symbol)); }
        if features.threads { for &id in &features.frames { emitter.worker_adapter(id); } }
        for table in &features.tables { emitter.view_table(table); }
        for release in &features.releases { emitter.view_release_adapter(*release); }
        for &id in &members {
            let function = &program.functions[id];
            emitter.next = 0;
            if function.boundary == Some(crate::syntax::Boundary::Import) || program.statics.iter().any(|value| value.initializer == id) { continue; }
            let source = &project.sources[file];
            let line = source.text[..function.offset].bytes().filter(|&b| b == b'\n').count() + 1;
            let path = std::path::absolute(&source.path).unwrap_or_else(|_| source.path.clone());
            let path = path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
            emitter.mapping = format!("#line {line} \"{path}\"\n");
            emitter.line(&format!("{} {{", signature(function, separate || cross_unit.contains(&id))));
            let mut function_features = Features::default();
            collect_statements(&function.body, &mut std::collections::BTreeSet::new(), &mut function_features);
            function_features.observe(function.result);
            for (_, ty) in &function.parameters { function_features.observe(*ty); }
            function_features.expand(&program.types);
            if function_features.floating { emitter.line("zeo_float_environment();"); }
            if function.task.is_some() { emitter.task_constructor(function); } else { emitter.statements(&function.body); }
            emitter.line("}");
            if let Some(frame) = frames.get(&id) { emitter.output.push_str(&frame.code); }
        }
        if let Some(main) = program.main && members.contains(&main) {
            emitter.mapping = "#line 1 \"<zeo-generated>\"\n".into();
            if project.test_entry.is_some() {
                emitter.line(&format!(
                    "int main(void) {{ {} result = {}(); if (result.tag != 0) {{ fprintf(stderr, \"Zeo test error code: %d\\n\", (int)result.payload.v1.f0); return 101; }} return 0; }}",
                    c_type(program.functions[main].result), program.functions[main].symbol
                ));
            } else {
                emitter.line(&format!("int main(void) {{ return (int){}(); }}", program.functions[main].symbol));
            }
        }
        if let Some(cache) = cache {
            cache.record_codegen(&identity, &input, &crate::fingerprint::bytes(emitter.output.as_bytes()), frame_ids, features.threads, features.floating)?;
        }
        Ok(Unit { threads: features.threads, identity, specialization, code: emitter.output, cached_digest: None, floating: features.floating })
    }).collect()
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
    let task_frames = tasks::frames(program, true);
    tasks::expand_frames(&mut features, program, &task_frames);
    let mut emitter = Emitter {
        program,
        output: String::new(),
        next: 0,
        mapping: String::new(),
        runtime_checks: true,
        task_state: None,
    };
    emitter
        .task_definitions(&features, &task_frames)
        .map_err(|_| {
            "recursive WIT component task frames need an explicit indirection".to_owned()
        })?;
    Ok(emitter.output)
}

fn collect_statements(
    statements: &[S],
    calls: &mut std::collections::BTreeSet<usize>,
    features: &mut Features,
) {
    for statement in statements {
        match statement {
            S::Local(_, value) | S::Expression(value) => collect_expression(value, calls, features),
            S::Uninitialized(_, ty) => features.observe(*ty),
            S::Return { value, cleanup } => {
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
            S::While(value, body) => {
                collect_expression(value, calls, features);
                collect_statements(body, calls, features);
            }
            S::Block(body) => collect_statements(body, calls, features),
            S::Match(value, arms) => {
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
            calls.insert(*id);
        }
        E::Memory(op, args) => {
            features.text |= matches!(op, crate::memory::Operation::Text(_));
            features.heap |= matches!(op, crate::memory::Operation::HeapAllocate { .. });
            features.buffer_ops |= matches!(
                op,
                crate::memory::Operation::Resize | crate::memory::Operation::Release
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
        E::Cpu(_, args, _)
        | E::Interior(_, args)
        | E::ScopedTasks(args)
        | E::Cancellation(_, args)
        | E::Task(_, args)
        | E::Numeric(_, args) => {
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
        | E::Deref(value) => collect_expression(value, calls, features),
        E::Binary(_, left, right) | E::Assign(left, right) => {
            collect_expression(left, calls, features);
            collect_expression(right, calls, features);
        }
        E::Index(base, index, _) => {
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
        E::Try(value, result, cleanup, location) => {
            features.assertions |= location.is_some();
            features.observe(*result);
            collect_expression(value, calls, features);
            collect_statements(cleanup, calls, features);
        }
        _ => {}
    }
}

fn c_type(ty: Type) -> String {
    match ty {
        Type::Bool => "bool".into(),
        Type::Integer(integer) => integer.c_type(),
        Type::Checked(integer) => format!("{}_number", integer.runtime()),
        Type::Float(format) => format.c_type().into(),
        Type::Void => "void".into(),
        Type::Aggregate(key) => key.c_name(),
    }
}

fn signature(function: &Function, separate: bool) -> String {
    let parameters = if function.parameters.is_empty() {
        "void".into()
    } else {
        function
            .parameters
            .iter()
            .map(|(id, ty)| format!("{} zeo_v{id}", c_type(*ty)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{}{} {}({parameters})",
        if function.boundary == Some(crate::syntax::Boundary::Export) {
            "ZEO_EXPORT "
        } else if function.private && !separate && function.boundary.is_none() {
            "static "
        } else {
            ""
        },
        c_type(function.task.unwrap_or(function.result)),
        function.symbol
    )
}

struct Emitter<'a> {
    program: &'a Program,
    output: String,
    next: usize,
    mapping: String,
    runtime_checks: bool,
    task_state: Option<tasks::State>,
}

impl Emitter<'_> {
    fn member(&self, ty: Type, index: usize) -> String {
        if self.program.types.representation(ty).is_some()
            && let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Record { fields, .. } = self.program.types.get(key)
        {
            return fields[index].name.clone();
        }
        format!("f{index}")
    }
    fn definition(&mut self, definition: &crate::aggregate::Definition) {
        use crate::aggregate::Shape;
        let name = definition.key.c_name();
        if let Shape::Interior(kind) = &definition.shape {
            if *kind == crate::interior::Kind::Atomic {
                self.line(&format!("typedef zeo_atomic_i32 {name};"));
            } else {
                self.line(&format!("typedef struct {{ int32_t value; }} {name};"));
            }
            return;
        }
        if let Shape::Cancellation(kind) = &definition.shape {
            let fields = match kind {
                crate::cancellation::Kind::Source => "bool requested;",
                crate::cancellation::Kind::Token => "bool *requested; bool shielded;",
            };
            self.line(&format!("typedef struct {{ {fields} }} {name};"));
            return;
        }
        if let Shape::Task { kind, task } = &definition.shape {
            self.task_definition(&name, *kind, task);
            return;
        }
        if let Shape::Closure(closure) = &definition.shape {
            let fields = if closure.captures.is_empty() {
                "unsigned char empty;".into()
            } else {
                closure
                    .captures
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| format!("{} f{i};", c_type(*ty)))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            self.line(&format!("typedef struct {{ {fields} }} {name};"));
            return;
        }
        if let Shape::OwnedView(view) = &definition.shape {
            self.line(&format!("typedef struct {{ void *data; void *slot; const {}_table *table; void (*release)(void *); }} {name};", c_type(*view)));
            return;
        }
        if let Shape::View(view) = &definition.shape {
            self.view_definition(&name, view);
            return;
        }
        if let Shape::Callback { parameters, result } = &definition.shape {
            let arguments = if parameters.is_empty() {
                "void".into()
            } else {
                parameters
                    .iter()
                    .map(|ty| c_type(*ty))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            self.line(&format!(
                "typedef {} (*{name})({arguments});",
                c_type(*result)
            ));
            return;
        }
        if let Shape::Object { kind, element } = definition.shape {
            self.object_definition(&name, kind, element);
            return;
        }
        if let Shape::Memory(kind) = definition.shape {
            use crate::memory::Kind;
            let storage = match kind {
                Kind::FixedAllocator => "zeo_fixed_allocator",
                Kind::HeapAllocator => "zeo_heap_allocator",
                Kind::Arena => "zeo_arena",
                Kind::Region => "zeo_region",
                Kind::Buffer | Kind::UninitBuffer => "zeo_buffer",
                Kind::Text => "zeo_slice",
                Kind::String | Kind::CString => "zeo_buffer",
                Kind::Slice => "zeo_slice",
                Kind::SliceMut => "zeo_slice_mut",
                Kind::RawPointer => "uint8_t *",
            };
            self.line(&format!("typedef {storage} {name};"));
            return;
        }
        if let Shape::Reference { inner, mutable } = definition.shape {
            self.line(&format!(
                "typedef {} {}*{name};",
                c_type(inner),
                if mutable { "" } else { "const " }
            ));
            return;
        }
        let packed = definition.representation.is_some_and(|r| r.packed);
        if packed {
            self.line("#pragma pack(push, 1)");
        }
        self.line("typedef struct {");
        match &definition.shape {
            Shape::Record { fields, .. } => {
                if fields.is_empty() {
                    self.line("unsigned char zeo_empty;");
                }
                for (i, field) in fields.iter().enumerate() {
                    if i == 0
                        && let Some(alignment) = definition.representation.and_then(|r| r.alignment)
                    {
                        self.line(&format!(
                            "_Alignas(_Alignof({}) > {alignment} ? _Alignof({}) : {alignment})",
                            c_type(field.ty),
                            c_type(field.ty)
                        ));
                    }
                    self.line(&format!(
                        "{} {};",
                        c_type(field.ty),
                        self.member(Type::Aggregate(definition.key), i)
                    ));
                }
            }
            Shape::Tuple(elements) => {
                for (i, ty) in elements.iter().enumerate() {
                    self.line(&format!("{} f{i};", c_type(*ty)));
                }
            }
            Shape::Array { element, length } => {
                if *length == 0 {
                    self.line("unsigned char zeo_empty;");
                } else {
                    self.line(&format!("{} items[{length}];", c_type(*element)));
                }
            }
            Shape::Reference { .. }
            | Shape::Memory(_)
            | Shape::Object { .. }
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::Closure(_)
            | Shape::Interior(_)
            | Shape::Cancellation(_)
            | Shape::Task { .. } => unreachable!(),
            Shape::Enumeration { variants, .. } => {
                self.line("uint32_t tag; union { unsigned char zeo_empty;");
                for (tag, variant) in variants.iter().enumerate() {
                    if let Some(ty) = variant.payload {
                        self.line(&format!("{} v{tag};", c_type(ty)));
                    }
                }
                self.line("} payload;");
            }
        }
        self.line(&format!("}} {name};"));
        if packed {
            self.line("#pragma pack(pop)");
        }
    }

    fn storage(&mut self, ty: Type) -> String {
        let name = format!("zeo_t{}", self.next);
        self.next += 1;
        if let Some(state) = &mut self.task_state {
            state.fields.push((c_type(ty), name.clone()));
            format!("zeo_frame->{name}")
        } else {
            self.line(&format!("{} {name};", c_type(ty)));
            name
        }
    }
    fn line(&mut self, text: &str) {
        self.output.push_str(&self.mapping);
        self.output.push_str(text);
        self.output.push('\n');
    }

    fn temporary(&mut self, ty: Type, value: &str) -> String {
        self.temporary_c(&c_type(ty), value)
    }

    fn temporary_c(&mut self, ty: &str, value: &str) -> String {
        let name = format!("zeo_t{}", self.next);
        self.next += 1;
        if let Some(state) = &mut self.task_state {
            state.fields.push((ty.into(), name.clone()));
            let name = format!("zeo_frame->{name}");
            let value = if value.starts_with('{') {
                format!("({ty}){value}")
            } else {
                value.into()
            };
            self.line(&format!("{name} = {value};"));
            name
        } else {
            self.line(&format!("{ty} {name} = {value};"));
            name
        }
    }

    fn statements(&mut self, statements: &[S]) {
        for statement in statements {
            match statement {
                S::Local(id, value) => {
                    let expression = self.expression(value);
                    self.local(*id, value.ty, Some(&expression));
                }
                S::Uninitialized(id, ty) => self.local(*id, *ty, None),
                S::Return { value, cleanup } => {
                    let mut expression = value
                        .as_ref()
                        .map(|value| self.expression(value))
                        .unwrap_or_default();
                    let has_cleanup = !cleanup.normal.is_empty() || !cleanup.error.is_empty();
                    if has_cleanup
                        && let Some(value) = value
                        && value.ty != Type::Void
                    {
                        expression = self.temporary(value.ty, &expression);
                    }
                    if has_cleanup
                        && value.as_ref().is_some_and(|value| {
                            self.program.types.result_parts(value.ty).is_some()
                        })
                    {
                        self.line(&format!("if ({expression}.tag == 1) {{"));
                        self.statements(&cleanup.error);
                        self.line("} else {");
                        self.statements(&cleanup.normal);
                        self.line("}");
                    } else {
                        self.statements(&cleanup.normal);
                    }
                    self.finish_task_or_return(&expression);
                }
                S::If(condition, yes, no) => {
                    let condition = self.expression(condition);
                    self.line(&format!("if ({condition}) {{"));
                    self.statements(yes);
                    self.line("} else {");
                    self.statements(no);
                    self.line("}");
                }
                S::While(condition, body) => {
                    self.line("for (;;) {");
                    let condition = self.expression(condition);
                    self.line(&format!("if (!({condition})) break;"));
                    self.statements(body);
                    self.line("}");
                }
                S::Break => self.line("break;"),
                S::Continue => self.line("continue;"),
                S::Block(body) => {
                    self.line("{");
                    self.statements(body);
                    self.line("}");
                }
                S::Expression(value) => {
                    let result = self.expression(value);
                    if !result.is_empty() {
                        self.line(&format!("(void)({result});"));
                    }
                }
                S::Match(value, arms) => {
                    let subject = self.expression(value);
                    let subject = self.temporary(value.ty, &subject);
                    let matched = self.temporary(Type::Bool, "false");
                    for arm in arms {
                        let condition = arm.tag.map_or_else(
                            || format!("!{matched}"),
                            |tag| format!("!{matched} && {subject}.tag == {tag}"),
                        );
                        self.line(&format!("if ({condition}) {{"));
                        for (id, field, ty) in &arm.bindings {
                            self.local(
                                *id,
                                *ty,
                                Some(&format!("{subject}.payload.v{}.f{field}", arm.tag.unwrap())),
                            );
                        }
                        if let Some(guard) = &arm.guard {
                            let guard = self.expression(guard);
                            self.line(&format!("if ({guard}) {{"));
                        }
                        self.line(&format!("{matched} = true;"));
                        self.statements(&arm.body);
                        if arm.guard.is_some() {
                            self.line("}");
                        }
                        self.line("}");
                    }
                }
            }
        }
    }

    fn expression(&mut self, expression: &Expression) -> String {
        match &expression.kind {
            E::Static(id) => self.program.statics[*id].symbol.clone(),
            E::Permission { value, .. } => {
                self.expression(value);
                String::new()
            }
            E::Interior(op, args) => self.interior_operation(*op, args, expression.ty),
            E::Cpu(op, args, _) => self.cpu_operation(*op, args, expression.ty),
            E::TaskCreate(id, args) => self.create_task(*id, args, expression.ty),
            E::Cancellation(op, args) => self.cancellation_operation(*op, args, expression.ty),
            E::Task(op, args) => self.task_operation(*op, args, expression.ty),
            E::ScopedTasks(args) => self.scoped_tasks(args, expression.ty),
            E::Await(value) => self.await_task(value, expression.ty),
            E::Yield => self.yield_task(),
            E::Closure(captures) => {
                let mut fields = Vec::new();
                for capture in captures {
                    let value = self.expression(capture);
                    fields.push(self.temporary(capture.ty, &value));
                }
                if fields.is_empty() {
                    fields.push("0".into());
                }
                self.temporary(expression.ty, &format!("{{ {} }}", fields.join(", ")))
            }
            E::ClosureCall {
                function,
                environment,
                arguments,
            } => {
                let value = self.expression(environment);
                let value = self.temporary(environment.ty, &value);
                let captures = self
                    .program
                    .types
                    .closure(environment.ty)
                    .unwrap()
                    .captures
                    .len();
                let mut values: Vec<_> = (0..captures).map(|i| format!("{value}.f{i}")).collect();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let call = format!(
                    "{}({})",
                    self.program.functions[*function].symbol,
                    values.join(", ")
                );
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    String::new()
                } else {
                    self.temporary(expression.ty, &call)
                }
            }
            E::OwnView {
                data,
                view,
                methods,
                release,
            } => {
                let value = self.expression(data);
                let value = self.temporary(data.ty, &value);
                let table = self.table_name(*view, methods);
                let release = self.release_name(*release);
                self.temporary(
                    expression.ty,
                    &format!(
                        "{{ &{value}.slot->payload.value, {value}.slot, &{table}, {release} }}"
                    ),
                )
            }
            E::BorrowView(data) => {
                let value = self.expression(data);
                let value = self.temporary(data.ty, &value);
                self.temporary(
                    expression.ty,
                    &format!("{{ {value}->data, {value}->table }}"),
                )
            }
            E::ReleaseView(data) => {
                let value = self.expression(data);
                let value = self.temporary(data.ty, &value);
                self.line(&format!("{value}.release({value}.slot);"));
                String::new()
            }
            E::View { data, methods } => {
                let name = self.table_name(expression.ty, methods);
                let data = self.expression(data);
                self.temporary(
                    expression.ty,
                    &format!("({}){{ {data}, &{name} }}", c_type(expression.ty)),
                )
            }
            E::DynamicCall {
                view,
                slot,
                arguments,
            } => {
                let value = self.expression(view);
                let value = self.temporary(view.ty, &value);
                let mut values = vec![format!("{value}.data")];
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let call = format!("{value}.table->m{slot}({})", values.join(", "));
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    String::new()
                } else {
                    self.temporary(expression.ty, &call)
                }
            }
            E::FunctionPointer(id) => format!("&{}", self.program.functions[*id].symbol),
            E::Reference(value, _) => self.expression(value),
            E::Try(value, result, cleanup, location) => {
                let checked = self.expression(value);
                let checked = self.temporary(value.ty, &checked);
                self.line(&format!("if ({checked}.tag == 1) {{"));
                if let Some(location) = location {
                    let message = format!("Zeo test failure at {location}\n");
                    let encoded: String = message
                        .bytes()
                        .map(|byte| format!("\\{byte:03o}"))
                        .collect();
                    self.line(&format!("fputs(\"{encoded}\", stderr); fflush(stderr);"));
                }
                let failure = self.storage(*result);
                self.line(&format!("{failure}.tag = 1;"));
                if self.program.types.result_parts(*result).unwrap().1 == Type::Void {
                    self.line(&format!("{failure}.payload.zeo_empty = 0;"));
                } else {
                    self.line(&format!("{failure}.payload.v1 = {checked}.payload.v1;"));
                }
                self.statements(cleanup);
                self.finish_task_or_return(&failure);
                self.line("}");
                if expression.ty == Type::Void {
                    String::new()
                } else {
                    format!("{checked}.payload.v0.f0")
                }
            }
            E::Discard(value) => {
                let value = self.expression(value);
                if !value.is_empty() {
                    self.line(&format!("(void)({value});"));
                }
                String::new()
            }
            E::Variant(tag, payload) => {
                let result = self.storage(expression.ty);
                self.line(&format!("{result}.tag = {tag};"));
                if let Some(payload) = payload {
                    let value = self.expression(payload);
                    self.line(&format!("{result}.payload.v{tag} = {value};"));
                } else {
                    self.line(&format!("{result}.payload.zeo_empty = 0;"));
                }
                result
            }
            E::Aggregate(fields) => {
                let result = self.storage(expression.ty);
                let Type::Aggregate(key) = expression.ty else {
                    unreachable!()
                };
                let array = matches!(
                    self.program.types.get(key),
                    crate::aggregate::Shape::Array { .. }
                );
                if fields.is_empty() {
                    self.line(&format!("{result}.zeo_empty = 0;"));
                }
                for (i, field) in fields {
                    let value = self.expression(field);
                    let member = if array {
                        format!("items[{i}]")
                    } else {
                        self.member(expression.ty, *i)
                    };
                    self.line(&format!("{result}.{member} = {value};"));
                }
                result
            }
            E::Repeat(value, length) => {
                let result = self.storage(expression.ty);
                let initial = self.expression(value);
                let initial = self.temporary(value.ty, &initial);
                if *length == 0 {
                    self.line(&format!("{result}.zeo_empty = 0;"));
                } else {
                    self.line(&format!("for (uintptr_t zeo_i = 0; zeo_i < {length}; ++zeo_i) {result}.items[zeo_i] = {initial};"));
                }
                result
            }
            E::Field(_, _) | E::Index(_, _, _) | E::SliceIndex(_, _) => {
                self.place(expression, false)
            }
            E::Memory(op, arguments) => self.memory(*op, arguments, expression.ty),
            E::Borrow(place) => {
                let place = self.place(
                    place,
                    self.program.types.reference_parts(expression.ty).unwrap().1,
                );
                format!("&({place})")
            }
            E::Deref(value) => {
                let value = self.expression(value);
                format!("(*({value}))")
            }
            E::Comptime(..) => unreachable!("comptime must finish before C emission"),
            E::Bool(value) => value.to_string(),
            E::Integer(value) => {
                let Type::Integer(integer) = expression.ty else {
                    unreachable!()
                };
                integer.literal(value)
            }
            E::Float(value) => {
                let Type::Float(bits) = expression.ty else {
                    unreachable!()
                };
                let bits = bits.bits();
                format!("zeo_f{bits}_literal(UINT{bits}_C({value}))")
            }
            E::String(bytes) => {
                let encoded: String = bytes.iter().map(|byte| format!("\\{byte:03o}")).collect();
                self.temporary(
                    expression.ty,
                    &format!("{{(uint8_t const*)\"{encoded}\", {}}}", bytes.len()),
                )
            }
            E::Void => String::new(),
            E::Local(id) => self.local_name(*id),
            E::Not(inner) => {
                let inner = self.expression(inner);
                format!("(!({inner}))")
            }
            E::Unary(op, inner) => {
                let operand = self.expression(inner);
                if let Type::Float(bits) = inner.ty {
                    let bits = bits.bits();
                    return self.temporary(inner.ty, &format!("zeo_f{bits}_neg({operand})"));
                }
                let op = if op == "-" { "neg" } else { op };
                self.integer_operation(op, inner.ty, &operand, Type::I32, "0")
            }
            E::Binary(op, left, right) => {
                let left_value = self.expression(left);
                let left_value = self.temporary(left.ty, &left_value);
                if op == "&&" || op == "||" {
                    let condition = if op == "&&" {
                        left_value.clone()
                    } else {
                        format!("!{left_value}")
                    };
                    self.line(&format!("if ({condition}) {{"));
                    let right = self.expression(right);
                    self.line(&format!("{left_value} = {right};"));
                    self.line("}");
                    left_value
                } else {
                    let right_type = right.ty;
                    let constant_shift = match &right.kind {
                        E::Integer(value) => value.parse::<u8>().ok(),
                        _ => None,
                    };
                    let right = self.expression(right);
                    let right = self.temporary(right_type, &right);
                    if let Type::Float(bits) = left.ty {
                        let bits = bits.bits();
                        let (kind, operation) = match op.as_str() {
                            "==" => ("compare", 0),
                            "!=" => ("compare", 1),
                            "<" => ("compare", 2),
                            "<=" => ("compare", 3),
                            ">" => ("compare", 4),
                            ">=" => ("compare", 5),
                            op => ("binary", crate::arithmetic::integer::operation(op)),
                        };
                        return self.temporary(
                            expression.ty,
                            &format!("zeo_f{bits}_{kind}({operation}, {left_value}, {right})"),
                        );
                    }
                    if expression.ty == Type::Bool {
                        let comparison = if let Type::Integer(integer) = left.ty
                            && integer.bits > 64
                        {
                            format!(
                                "(zeo_wide_compare({left_value}, {right}, {}, {}) {op} 0)",
                                integer.bits, integer.signed
                            )
                        } else {
                            format!("({left_value} {op} {right})")
                        };
                        self.temporary(Type::Bool, &comparison)
                    } else {
                        if op == ">>"
                            && let Type::Integer(integer) = left.ty
                            && !integer.signed
                            && matches!(integer.bits, 8 | 16 | 32 | 64)
                            && constant_shift.is_some_and(|count| count < integer.bits)
                        {
                            return self.temporary(left.ty, &format!("({left_value} >> {right})"));
                        }
                        self.integer_operation(op, left.ty, &left_value, right_type, &right)
                    }
                }
            }
            E::Call(id, arguments) => {
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                let call = format!(
                    "{}({})",
                    self.program.functions[*id].symbol,
                    values.join(", ")
                );
                if expression.ty == Type::Void {
                    self.line(&format!("{call};"));
                    String::new()
                } else {
                    self.temporary(expression.ty, &call)
                }
            }
            E::TestExpect(condition, location) => {
                let value = self.expression(condition);
                let value = self.temporary(condition.ty, &value);
                let message = format!("Zeo test assertion failed at {location}\n");
                let encoded: String = message
                    .bytes()
                    .map(|byte| format!("\\{byte:03o}"))
                    .collect();
                self.line(&format!(
                    "if (!{value}) {{ fputs(\"{encoded}\", stderr); fflush(stderr); _Exit(101); }}"
                ));
                String::new()
            }
            E::ConvertedLiteral(mode, value, error) => {
                let number = crate::arithmetic::convert::Number::from_type(value.ty).unwrap();
                let value = self.expression(value);
                let value = self.temporary(number.ty(), &value);
                if mode.checked() {
                    let bits = match number {
                        crate::arithmetic::convert::Number::Integer(integer)
                            if integer.bits > 64 =>
                        {
                            value.clone()
                        }
                        crate::arithmetic::convert::Number::Integer(integer) => {
                            format!("((uint64_t){value} & zeo_mask({}))", integer.bits)
                        }
                        crate::arithmetic::convert::Number::Float(_) => {
                            format!("{}_bits({value})", number.runtime())
                        }
                    };
                    self.temporary(expression.ty, &format!("{{{bits}, {}}}", u8::from(*error)))
                } else {
                    if *mode == crate::arithmetic::convert::Mode::Assert {
                        self.line(&format!("zeo_require_conversion({});", u8::from(*error)));
                    }
                    value
                }
            }
            E::Convert(mode, target, value) => {
                use crate::arithmetic::convert::{Mode, Number};
                let source = Number::from_type(value.ty).unwrap();
                let value = self.expression(value);
                let value = self.temporary(source.ty(), &value);
                if let (Number::Integer(source), Number::Integer(target)) = (source, *target)
                    && *mode == Mode::Truncate
                    && !source.signed
                    && !target.signed
                    && matches!(source.bits, 8 | 16 | 32 | 64)
                    && matches!(target.bits, 8 | 16 | 32 | 64)
                {
                    return self
                        .temporary(expression.ty, &format!("(({}){value})", target.c_type()));
                }
                if let (Number::Integer(source), Number::Integer(target)) = (source, *target)
                    && *mode == Mode::Assert
                    && source.signed
                    && !target.signed
                    && source.bits == target.bits
                    && source.bits <= 64
                {
                    self.line(&format!("zeo_require_conversion({value} < 0);"));
                    return self
                        .temporary(expression.ty, &format!("(({}){value})", target.c_type()));
                }
                let call =
                    if let (Number::Integer(source), Number::Integer(target)) = (source, *target) {
                        format!(
                            "zeo_convert_integer({}, {}, {}, {}, {}, {})",
                            source.operand(&value, true),
                            source.bits,
                            source.signed,
                            target.bits,
                            target.signed,
                            *mode == Mode::Truncate
                        )
                    } else {
                        let input = match source {
                            Number::Integer(integer) => format!(
                                "zeo_conversion_integer({}, {}, {})",
                                integer.operand(&value, true),
                                integer.bits,
                                integer.signed
                            ),
                            Number::Float(format) => format!(
                                "zeo_conversion_float((uint64_t){}_bits({value}), {})",
                                source.runtime(),
                                format.bits()
                            ),
                        };
                        let rounding = if let Mode::Round(rounding) = mode {
                            rounding.code()
                        } else {
                            0
                        };
                        format!(
                            "zeo_convert_number({input}, {}, {}, {}, {}, {rounding})",
                            target.width(),
                            target.signed(),
                            matches!(target, Number::Float(_)),
                            !matches!(mode, Mode::Round(_))
                        )
                    };
                let converted = self.temporary_c("zeo_wide_number", &call);
                let bits = if target.wide() {
                    format!("{converted}.bits")
                } else {
                    format!("{converted}.bits.lo")
                };
                if mode.checked() {
                    self.temporary(expression.ty, &format!("{{{bits}, {converted}.error}}"))
                } else {
                    if *mode == Mode::Assert {
                        self.line(&format!("zeo_require_conversion({converted}.error);"));
                    }
                    self.temporary(expression.ty, &target.decode(&bits))
                }
            }
            E::Numeric(name, arguments) => {
                let mut values = Vec::new();
                for argument in arguments {
                    let value = self.expression(argument);
                    values.push(self.temporary(argument.ty, &value));
                }
                if name == "to_bits" {
                    let Type::Float(format) = arguments[0].ty else {
                        unreachable!()
                    };
                    return self.temporary(
                        expression.ty,
                        &format!("zeo_f{}_bits({})", format.bits(), values[0]),
                    );
                }
                if name == "from_bits" {
                    let Type::Float(format) = expression.ty else {
                        unreachable!()
                    };
                    return self.temporary(
                        expression.ty,
                        &format!("zeo_f{}_literal({})", format.bits(), values[0]),
                    );
                }
                if let Type::Float(bits) = arguments[0].ty {
                    let bits = bits.bits();
                    let call = if name == "fma" {
                        format!("zeo_f{bits}_fma({})", values.join(", "))
                    } else {
                        let op = match name.as_str() {
                            "is_nan" => 0,
                            "is_inf" => 1,
                            "signbit" => 2,
                            _ => unreachable!(),
                        };
                        format!("zeo_f{bits}_classify({op}, {})", values[0])
                    };
                    return self.temporary(expression.ty, &call);
                }
                if name == "is_ok" {
                    self.temporary(Type::Bool, &format!("({}.error == 0)", values[0]))
                } else if name == "value_or" {
                    let number =
                        crate::arithmetic::convert::Number::from_type(expression.ty).unwrap();
                    self.temporary(
                        expression.ty,
                        &format!(
                            "({}.error == 0 ? {} : {})",
                            values[0],
                            number.decode(&format!("{}.bits", values[0])),
                            values[1]
                        ),
                    )
                } else {
                    let Type::Integer(integer) = arguments[0].ty else {
                        unreachable!()
                    };
                    let (mode, op) = name.split_once('_').unwrap();
                    let symbol = match op {
                        "add" => "+",
                        "sub" => "-",
                        "mul" => "*",
                        "div" => "/",
                        "rem" => "%",
                        "shl" => "<<",
                        "shr" => ">>",
                        "neg" => "neg",
                        _ => unreachable!(),
                    };
                    let mode = match mode {
                        "checked" => 0,
                        "wrapping" => 1,
                        "saturating" => 2,
                        _ => unreachable!(),
                    };
                    let right_type = match arguments.get(1).map(|arg| arg.ty).unwrap_or(Type::I32) {
                        Type::Integer(integer) => integer,
                        _ => unreachable!(),
                    };
                    let runtime = integer.runtime();
                    let call = format!(
                        "{runtime}_number_mode({}, {}, {}, {}, {}, {mode})",
                        crate::arithmetic::integer::operation(symbol),
                        integer.operand(&values[0], integer.bits > 64),
                        right_type
                            .operand(values.get(1).map_or("0", String::as_str), integer.bits > 64),
                        integer.bits,
                        integer.signed
                    );
                    if mode == 0 {
                        self.temporary(expression.ty, &call)
                    } else {
                        self.temporary(
                            expression.ty,
                            &integer.decode(&format!("{runtime}_require_number({call})")),
                        )
                    }
                }
            }
            E::Assign(place, value) => {
                let value = self.expression(value);
                let value = self.temporary(place.ty, &value);
                let target = self.place(place, true);
                let target =
                    self.temporary_c(&format!("{} *", c_type(place.ty)), &format!("&({target})"));
                self.line(&format!("*{target} = {value};"));
                String::new()
            }
        }
    }

    fn place(&mut self, expression: &Expression, mutable: bool) -> String {
        match &expression.kind {
            E::SliceIndex(base, index) => {
                let value = self.expression(base);
                let value = self.temporary(base.ty, &value);
                let index_value = self.expression(index);
                let index_value = self.temporary(index.ty, &index_value);
                if self.runtime_checks {
                    self.line(&format!("if ({index_value} >= {value}.length) zeo_memory_panic(\"Zeo panic: slice index out of bounds\\n\");"));
                }
                format!("{value}.data[{index_value}]")
            }
            E::Field(base, index) => {
                let member = self.member(base.ty, *index);
                let base = self.place(base, mutable);
                format!("({base}).{member}")
            }
            E::Index(base, index, length) => {
                let base_type = base.ty;
                let base = self.place(base, mutable);
                let qualifier = if mutable { "" } else { "const " };
                let base = self.temporary_c(
                    &format!("{} {qualifier}*", c_type(base_type)),
                    &format!("&({base})"),
                );
                let value = self.expression(index);
                let value = self.temporary(index.ty, &value);
                let Type::Integer(integer) = index.ty else {
                    unreachable!()
                };
                if self.runtime_checks {
                    let invalid = if integer.bits > 64 {
                        format!("{value}.hi != 0 || {value}.lo >= UINT64_C({length})")
                    } else {
                        format!("(uint64_t){value} >= UINT64_C({length})")
                    };
                    self.line(&format!("if ({invalid}) zeo_bounds_failure();"));
                }
                let value = if integer.bits > 64 {
                    format!("{value}.lo")
                } else {
                    value
                };
                // No valid element exists here. The guard always exits in checked
                // builds; unchecked invalid indexing has no defined result.
                if *length == 0 {
                    format!(
                        "(({} {qualifier}*)(void const *){base})[(uintptr_t){value}]",
                        c_type(expression.ty)
                    )
                } else {
                    format!("({base})->items[(uintptr_t){value}]")
                }
            }
            _ => self.expression(expression),
        }
    }

    fn integer_operation(
        &mut self,
        op: &str,
        ty: Type,
        left: &str,
        right_type: Type,
        right: &str,
    ) -> String {
        let Type::Integer(integer) = ty else {
            unreachable!()
        };
        let Type::Integer(right_type) = right_type else {
            unreachable!()
        };
        let runtime = integer.runtime();
        let arguments = format!(
            "{}, {}, {}, {}, {}",
            crate::arithmetic::integer::operation(op),
            integer.operand(left, integer.bits > 64),
            right_type.operand(right, integer.bits > 64),
            integer.bits,
            integer.signed
        );
        let call = if self.runtime_checks {
            format!("{runtime}_require_number({runtime}_calculate({arguments}))")
        } else {
            format!("{runtime}_unchecked_calculate({arguments}).bits")
        };
        self.temporary(ty, &integer.decode(&call))
    }
}

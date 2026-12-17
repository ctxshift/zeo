//! Stackless polling with compiler-sized frames and no implicit allocation.
use super::{Emitter, Expression, Features, Function, Program, Type, c_type, collect_statements};
use crate::tasks::{Kind, Operation as Op, Task};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[derive(Default)]
pub(super) struct State {
    pub fields: Vec<(String, String)>,
    labels: usize,
    children: BTreeSet<usize>,
}
pub(super) struct Frame {
    fields: Vec<(String, String)>,
    children: BTreeSet<usize>,
    pub(super) features: Features,
    pub code: String,
}
pub(super) fn task_id(program: &Program, task: &Task) -> usize {
    program
        .functions
        .iter()
        .position(|f| {
            f.task
                .is_some_and(|ty| program.types.task(ty).unwrap().1.function == task.function)
        })
        .expect("checked async function")
}
pub(super) fn frames(
    program: &Program,
    runtime_checks: bool,
    float_mode: crate::config::FloatMode,
    strict_float_boundaries: bool,
    program_uses_heap_text: bool,
    source_mappings: &[super::units::SourceMapping],
) -> BTreeMap<usize, Frame> {
    program
        .functions
        .iter()
        .enumerate()
        .filter(|(_, f)| f.task.is_some())
        .map(|(id, f)| {
            let fields = f
                .parameters
                .iter()
                .map(|(id, ty)| (c_type(*ty), format!("zeo_v{id}")))
                .collect();
            let mut emitter = Emitter {
                program,
                current_function: None,
                output: String::new(),
                next: 0,
                mapping: String::new(),
                source_mapping: source_mappings.get(f.file),
                report_panic_source: !f.generated,
                runtime_checks,
                float_mode,
                strict_float_boundaries,
                program_uses_heap_text,
                inlined_callees: BTreeSet::new(),
                task_state: Some(State {
                    fields,
                    ..Default::default()
                }),
                threaded_dispatch: Vec::new(),
                inner_loop_depth: 0,
            };
            let mut features = Features::default();
            collect_statements(&f.body, &mut BTreeSet::new(), &mut features);
            features.observe(f.result);
            for (_, ty) in &f.parameters {
                features.observe(*ty);
            }
            features.expand(&program.types);
            emitter.statements(&f.body);
            if f.result == Type::Void {
                emitter.finish_task_or_return("");
            }
            let state = emitter.task_state.take().unwrap();
            let mut dispatch = String::from("switch (zeo_frame->pc) { case 0: break; ");
            for label in 1..=state.labels {
                let _ = write!(dispatch, "case {label}: goto zeo_resume_{label}; ");
            }
            dispatch.push_str("default: return true; }\n");
            let code = format!(
                "{}bool {name}_poll({name}_frame *zeo_frame) {{\n{dispatch}{}\n}}\n",
                super::GENERATED_LINE,
                emitter.output,
                name = f.symbol
            );
            (
                id,
                Frame {
                    fields: state.fields,
                    children: state.children,
                    features,
                    code,
                },
            )
        })
        .collect()
}
pub(super) fn expand_frames(
    features: &mut Features,
    program: &Program,
    frames: &BTreeMap<usize, Frame>,
) {
    let mut visited = BTreeSet::new();
    loop {
        for key in &features.aggregates {
            if let crate::aggregate::Shape::Task { kind, task } = program.types.get(*key)
                && *kind != Kind::Value
            {
                features.frames.insert(task_id(program, task));
            }
        }
        let pending: Vec<_> = features.frames.difference(&visited).copied().collect();
        if pending.is_empty() {
            break;
        }
        for id in pending {
            visited.insert(id);
            let frame = &frames[&id];
            features.frames.extend(&frame.children);
            features.aggregates.extend(&frame.features.aggregates);
            features.memory |= frame.features.memory;
            features.indices |= frame.features.indices;
            features.floating |= frame.features.floating;
            features.callback_call |= frame.features.callback_call;
            features.pointer_sentinel |= frame.features.pointer_sentinel;
            features
                .callback_targets
                .extend(&frame.features.callback_targets);
            features.conversions |= frame.features.conversions;
            features.bounds |= frame.features.bounds;
        }
        features.expand(&program.types);
    }
}
impl Emitter<'_> {
    pub(super) fn worker_resume(&mut self, handle: &str) {
        let state = self.task_state.as_mut().expect("awaited worker");
        state.labels += 1;
        let label = state.labels;
        self.line(&format!("zeo_frame->pc={label}; zeo_resume_{label}: ; if (!zeo_atomic_load(&{handle}.worker->done)) return false;"));
    }
    pub(super) fn task_definitions(
        &mut self,
        features: &Features,
        frames: &BTreeMap<usize, Frame>,
    ) -> Result<(), usize> {
        let mut types = BTreeSet::new();
        let mut done = BTreeSet::new();
        let mut active = BTreeSet::new();
        for key in &features.aggregates {
            self.task_type_definition(*key, frames, &mut types, &mut done, &mut active)?;
        }
        for id in &features.frames {
            self.frame_definition(*id, frames, &mut types, &mut done, &mut active)?;
        }
        Ok(())
    }
    fn task_type_definition(
        &mut self,
        key: crate::aggregate::Key,
        frames: &BTreeMap<usize, Frame>,
        types: &mut BTreeSet<crate::aggregate::Key>,
        done: &mut BTreeSet<usize>,
        active: &mut BTreeSet<usize>,
    ) -> Result<(), usize> {
        if types.contains(&key) {
            return Ok(());
        }
        if let crate::aggregate::Shape::Task { kind, task } = self.program.types.get(key)
            && *kind != Kind::Value
        {
            self.frame_definition(task_id(self.program, task), frames, types, done, active)?;
        }
        let mut dependencies = Features::default();
        dependencies.aggregates.insert(key);
        dependencies.expand(&self.program.types);
        for child in &dependencies.aggregates {
            if *child != key {
                self.task_type_definition(*child, frames, types, done, active)?;
            }
        }
        if types.insert(key) {
            let definition = self
                .program
                .types
                .definitions
                .iter()
                .find(|d| d.key == key)
                .unwrap();
            self.definition(definition);
        }
        Ok(())
    }
    fn frame_definition(
        &mut self,
        id: usize,
        frames: &BTreeMap<usize, Frame>,
        types: &mut BTreeSet<crate::aggregate::Key>,
        done: &mut BTreeSet<usize>,
        active: &mut BTreeSet<usize>,
    ) -> Result<(), usize> {
        if done.contains(&id) {
            return Ok(());
        }
        if !active.insert(id) {
            return Err(id);
        }
        let frame = &frames[&id];
        for key in &frame.features.aggregates {
            self.task_type_definition(*key, frames, types, done, active)?;
        }
        for child in &frame.children {
            self.frame_definition(*child, frames, types, done, active)?;
        }
        let function = &self.program.functions[id];
        self.line("typedef struct { unsigned pc;");
        for (ty, name) in &frame.fields {
            self.line(&format!("{ty} {name};"));
        }
        if function.result != Type::Void {
            self.line(&format!("{} result;", c_type(function.result)));
        }
        self.line(&format!("}} {}_frame;", function.symbol));
        active.remove(&id);
        done.insert(id);
        Ok(())
    }
    pub(super) fn task_definition(&mut self, name: &str, kind: Kind, task: &Task) {
        let function = &self.program.functions[task_id(self.program, task)];
        match kind {
            Kind::Value => {
                let fields = if task.parameters.is_empty() {
                    "unsigned char empty;".into()
                } else {
                    task.parameters
                        .iter()
                        .enumerate()
                        .map(|(i, ty)| format!("{} f{i};", c_type(*ty)))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                self.line(&format!("typedef struct {{ {fields} }} {name};"));
            }
            Kind::Storage => self.line(&format!(
                "typedef union {{ unsigned char vacant; {}_frame live; }} {name};",
                function.symbol
            )),
            Kind::Running => self.line(&format!(
                "typedef struct {{ {}_frame *frame; }} {name};",
                function.symbol
            )),
            Kind::WorkerStorage => self.line(&format!(
                "typedef struct {{ {}_frame live; zeo_worker worker; }} {name};",
                function.symbol
            )),
            Kind::Worker => self.line(&format!(
                "typedef struct {{ {}_frame *frame; zeo_worker *worker; }} {name};",
                function.symbol
            )),
        }
    }
    pub(super) fn task_constructor(&mut self, function: &Function) {
        let values = if function.parameters.is_empty() {
            "0".into()
        } else {
            function
                .parameters
                .iter()
                .map(|(id, _)| format!("zeo_v{id}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        self.line(&format!(
            "return ({}){{{values}}};",
            c_type(function.task.unwrap())
        ));
    }
    pub(super) fn local_name(&self, id: usize) -> String {
        if self.task_state.is_some() {
            format!("zeo_frame->zeo_v{id}")
        } else {
            format!("zeo_v{id}")
        }
    }
    pub(super) fn local(&mut self, id: usize, ty: Type, value: Option<&str>) {
        let name = self.local_name(id);
        if let Some(state) = &mut self.task_state {
            state.fields.push((c_type(ty), format!("zeo_v{id}")));
            if let Some(value) = value {
                self.line(&format!("{name} = {value};"));
            }
        } else {
            self.line(&format!(
                "{} {name}{};",
                c_type(ty),
                value.map_or(String::new(), |v| format!(" = {v}"))
            ));
        }
    }
    pub(super) fn finish_task_or_return(&mut self, value: &str) {
        if self.task_state.is_some() {
            if !value.is_empty() {
                self.line(&format!("zeo_frame->result = {value};"));
            }
            self.line("zeo_frame->pc = UINT_MAX; return true;");
        } else {
            self.line(&format!("return {value};"));
        }
    }
    pub(super) fn create_task(&mut self, id: usize, args: &[Expression], ty: Type) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        self.temporary(
            ty,
            &format!(
                "{}({})",
                self.program.functions[id].symbol,
                values.join(", ")
            ),
        )
    }
    pub(super) fn initialize_frame(&mut self, place: &str, value: &str, id: usize) {
        self.line(&format!("{place}.pc = 0;"));
        for (i, (parameter, _)) in self.program.functions[id].parameters.iter().enumerate() {
            self.line(&format!("{place}.zeo_v{parameter} = {value}.f{i};"));
        }
    }
    pub(super) fn task_operation(&mut self, op: Op, args: &[Expression], ty: Type) -> String {
        if matches!(op, Op::Storage) {
            return self.temporary(ty, "{0}");
        }
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        let first = &values[0];
        match op {
            Op::Storage => unreachable!(),
            Op::Discard => String::new(),
            Op::Start => {
                let (_, task) = self.program.types.task(args[1].ty).unwrap();
                let id = task_id(self.program, task);
                self.initialize_frame(&format!("{first}->live"), &values[1], id);
                self.temporary(ty, &format!("{{ &{first}->live }}"))
            }
            Op::Poll | Op::Run => {
                let handle = if matches!(op, Op::Poll) {
                    self.program.types.reference_parts(args[0].ty).unwrap().0
                } else {
                    args[0].ty
                };
                let (_, task) = self.program.types.task(handle).unwrap();
                let id = task_id(self.program, task);
                let access = if matches!(op, Op::Poll) { "->" } else { "." };
                let pointer = format!("{first}{access}frame");
                let poll = format!("{}_poll({pointer})", self.program.functions[id].symbol);
                if matches!(op, Op::Poll) {
                    self.temporary(Type::Bool, &poll)
                } else {
                    self.line(&format!("while (!{poll}) {{ }}"));
                    if ty == Type::Void {
                        String::new()
                    } else {
                        self.temporary(ty, &format!("{pointer}->result"))
                    }
                }
            }
        }
    }
    pub(super) fn yield_task(&mut self) -> String {
        let state = self.task_state.as_mut().expect("async yield");
        state.labels += 1;
        let label = state.labels;
        self.line(&format!(
            "zeo_frame->pc = {label}; return false; zeo_resume_{label}: ;"
        ));
        String::new()
    }
    pub(super) fn await_task(&mut self, value: &Expression, ty: Type) -> String {
        let (_, task) = self.program.types.task(value.ty).unwrap();
        let id = task_id(self.program, task);
        let captured = self.expression(value);
        let captured = self.temporary(value.ty, &captured);
        let state = self.task_state.as_mut().expect("async await");
        state.labels += 1;
        let label = state.labels;
        let field = format!("child{label}");
        state.fields.push((
            format!("{}_frame", self.program.functions[id].symbol),
            field.clone(),
        ));
        state.children.insert(id);
        let child = format!("zeo_frame->{field}");
        self.initialize_frame(&child, &captured, id);
        self.line(&format!(
            "zeo_frame->pc = {label}; zeo_resume_{label}: ; if (!{}_poll(&{child})) return false;",
            self.program.functions[id].symbol
        ));
        if ty == Type::Void {
            String::new()
        } else {
            self.temporary(ty, &format!("{child}.result"))
        }
    }
    pub(super) fn scoped_tasks(&mut self, args: &[Expression], ty: Type) -> String {
        let mut values = Vec::new();
        for arg in args {
            let value = self.expression(arg);
            values.push(self.temporary(arg.ty, &value));
        }
        let count = args.len() - 1;
        let ids: Vec<_> = args[..count]
            .iter()
            .map(|a| task_id(self.program, self.program.types.task(a.ty).unwrap().1))
            .collect();
        let state = self.task_state.as_mut().expect("awaited scoped helper");
        state.labels += 1;
        let label = state.labels;
        let mut children = Vec::new();
        for (index, id) in ids.iter().enumerate() {
            let field = format!("scope{label}_{index}");
            state.fields.push((
                format!("{}_frame", self.program.functions[*id].symbol),
                field.clone(),
            ));
            state.children.insert(*id);
            children.push(format!("zeo_frame->{field}"));
        }
        for index in 0..count {
            self.initialize_frame(&children[index], &values[index], ids[index]);
        }
        self.line(&format!("zeo_frame->pc = {label}; zeo_resume_{label}: ;"));
        let mut ready = Vec::new();
        for (id, child) in ids.iter().zip(&children) {
            let done = self.temporary(
                Type::Bool,
                &format!("{}_poll(&{child})", self.program.functions[*id].symbol),
            );
            self.line(&format!(
                "if ({done} && {child}.result.tag == 1) *((bool *)&{}->requested) = true;",
                values[count]
            ));
            ready.push(done);
        }
        self.line(&format!(
            "if ({}) return false;",
            ready
                .iter()
                .map(|value| format!("!{value}"))
                .collect::<Vec<_>>()
                .join(" || ")
        ));
        self.temporary(
            ty,
            &format!(
                "{{{}}}",
                children
                    .iter()
                    .map(|child| format!("{child}.result"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    }
}

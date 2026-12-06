use super::{E, Expression, Function, I, Lowerer, Type, index, layout, memory, visit};
use crate::syntax::Boundary;
use std::collections::{BTreeMap, BTreeSet};
use wasm_encoder::BlockType;

const MAX_DEPTH: usize = 6;
const SMALL_BODY: usize = 32;
const SINGLE_USE_BODY: usize = 96;
const CALLER_BUDGET: usize = 768;

#[derive(Default)]
struct FunctionInfo {
    nodes: usize,
    sites: usize,
    recursive: bool,
    dereference_only: BTreeSet<usize>,
    modified: BTreeSet<usize>,
}

pub(in crate::codegen::direct_wasm) struct Inlining(Vec<FunctionInfo>);

impl Inlining {
    pub(in crate::codegen::direct_wasm) fn analyze(functions: &[Function]) -> Self {
        let mut info: Vec<_> = functions.iter().map(|_| FunctionInfo::default()).collect();
        let mut edges = vec![Vec::new(); functions.len()];
        let mut incoming = vec![Vec::new(); functions.len()];
        for (id, f) in functions.iter().enumerate() {
            let mut dereference_only: BTreeSet<_> =
                f.parameters.iter().map(|&(id, _)| id).collect();
            let mut modified = BTreeSet::new();
            let nodes = visit::statements(&f.body, &mut |e, usage| match e.kind {
                E::Call(callee, _) => {
                    info[callee].sites += 1;
                    edges[id].push(callee);
                    incoming[callee].push(id);
                }
                E::Local(id) if usage != visit::Use::Dereference => {
                    dereference_only.remove(&id);
                    if matches!(usage, visit::Use::Address | visit::Use::Assign) {
                        modified.insert(id);
                    }
                }
                _ => {}
            });
            info[id].nodes = nodes;
            info[id].dereference_only = dereference_only;
            info[id].modified = modified;
        }

        // Find call-graph components with iterative DFS so deep call chains
        // do not consume the compiler's host stack.
        let mut seen = vec![false; functions.len()];
        let mut order = Vec::with_capacity(functions.len());
        let mut pending = Vec::new();
        for id in 0..functions.len() {
            pending.push((id, false));
            while let Some((node, exit)) = pending.pop() {
                if exit {
                    order.push(node);
                } else if !std::mem::replace(&mut seen[node], true) {
                    pending.push((node, true));
                    pending.extend(edges[node].iter().map(|&callee| (callee, false)));
                }
            }
        }
        let mut component = Vec::new();
        let mut pending = Vec::new();
        for id in order.into_iter().rev() {
            pending.push(id);
            while let Some(node) = pending.pop() {
                if std::mem::replace(&mut seen[node], false) {
                    component.push(node);
                    pending.extend(&incoming[node]);
                }
            }
            let recursive = component.len() > 1 || edges[id].contains(&id);
            for node in component.drain(..) {
                info[node].recursive = recursive;
            }
        }
        Self(info)
    }

    pub(super) fn budget(&self, id: usize) -> usize {
        CALLER_BUDGET.saturating_sub(self.0[id].nodes)
    }

    pub(super) fn modified(&self, function: usize, local: usize) -> bool {
        self.0[function].modified.contains(&local)
    }
}

impl Lowerer<'_> {
    pub(super) fn inline_call(&mut self, id: usize, args: &[Expression]) -> Result<bool, String> {
        let f = &self.functions[id];
        let info = &self.inlining.0[id];
        let cost = info.nodes.max(1);
        if info.recursive
            || f.task.is_some()
            || f.boundary == Some(Boundary::Import)
            || self.inline_depth >= MAX_DEPTH
            || cost > self.inline_budget
            || !(f.inline
                || f.boundary.is_none()
                    && (info.nodes <= SMALL_BODY
                        || f.private && info.sites == 1 && info.nodes <= SINGLE_USE_BODY))
        {
            return Ok(false);
        }
        self.inline_budget -= cost;

        let mut borrows = BTreeMap::new();
        for ((_, ty), arg) in f.parameters.iter().zip(args) {
            if let Some(local) = borrowed_local(arg)
                && let Some((_, mutable)) = self.types.reference_parts(*ty)
            {
                let (count, any_mutable) = borrows.entry(local).or_insert((0usize, false));
                *count += 1;
                *any_mutable |= mutable;
            }
        }
        let mut bindings = BTreeMap::new();
        let mut references = BTreeMap::new();
        let mut constants = BTreeMap::new();
        let mut parameters = Vec::new();
        for ((param, ty), arg) in f.parameters.iter().zip(args) {
            if !info.modified.contains(param)
                && let Some(constant) = self
                    .evaluated_integer(arg)
                    .or_else(|| matches!(arg.kind, E::Bool(_)).then(|| arg.clone()))
            {
                constants.insert(*param, constant);
                continue;
            }
            if let Some(local) = borrowed_local(arg)
                && borrows
                    .get(&local)
                    .is_some_and(|&(count, mutable)| count == 1 || !mutable)
                && info.dereference_only.contains(param)
                && let Some((inner, _)) = self.types.reference_parts(*ty)
                && (matches!(inner, Type::Bool | Type::Integer(_) | Type::Float(_))
                    || memory::is_spin_guard(self.types, inner))
            {
                references.insert(*param, self.slot(local)?);
                continue;
            }
            if !memory::by_address(self.arch, self.types, *ty)
                && !info.modified.contains(param)
                && let E::Local(src) = visit::without_reference(arg).kind
                && !self.inlining.modified(self.function, src)
                && !self.constants.contains_key(&src)
                && !self.scalar_references.contains_key(&src)
            {
                bindings.insert(*param, self.slot(src)?);
                continue;
            }
            let slot = self.snapshot(arg)?;
            self.slot_types.insert(slot, *ty);
            bindings.insert(*param, slot);
            parameters.push(slot);
        }

        let output = if memory::by_address(self.arch, self.types, f.result) {
            Some(self.reserve(f.result)?)
        } else {
            None
        };
        let sret = if let Some(offset) = output {
            let slot = self.temp(self.arch.ptr_val_type())?;
            self.frame_address(offset)?;
            self.push(I::LocalSet(slot));
            Some(slot)
        } else {
            None
        };
        let result = if sret.is_some() {
            None
        } else {
            layout(self.arch, self.types, f.result)?
        };
        let start = self.body.instructions.len();
        let outer_locals = self.parameters as usize + self.body.locals.len();
        // Acquire the callee's frame only after argument evaluation. The
        // caller owns the result slot so it survives the callee's exit.
        let outer_frame = std::mem::take(&mut self.frame);
        self.push(I::Block(result.map_or(BlockType::Empty, BlockType::Result)));
        let outer_bindings = std::mem::replace(&mut self.bindings, bindings);
        let outer_references = std::mem::replace(&mut self.scalar_references, references);
        let outer_constants = std::mem::replace(&mut self.constants, constants);
        let outer_loops = std::mem::take(&mut self.loops);
        let outer_sret = std::mem::replace(&mut self.sret, sret);
        let outer_exit = self.inline_exit.replace(self.depth);
        let outer_function = std::mem::replace(&mut self.function, id);
        self.inline_depth += 1;
        self.statements(&f.body)?;
        self.inline_depth -= 1;
        self.function = outer_function;
        self.inline_exit = outer_exit;
        self.sret = outer_sret;
        self.loops = outer_loops;
        self.scalar_references = outer_references;
        self.constants = outer_constants;
        self.bindings = outer_bindings;
        if f.result != Type::Void {
            self.push(I::Unreachable);
        }
        self.push(I::End);
        self.finish_inline_frame(start, index(outer_locals)?, &parameters)?;
        self.frame = outer_frame;
        if let Some(offset) = output {
            self.frame_address(offset)?;
        }
        Ok(true)
    }

    pub(super) fn direct_local(&self, e: &Expression) -> Result<Option<u32>, String> {
        match &e.kind {
            E::Local(id) if !memory::by_address(self.arch, self.types, e.ty) => {
                self.slot(*id).map(Some)
            }
            E::Deref(base) => Ok(match visit::without_reference(base).kind {
                E::Local(id) => self.scalar_references.get(&id).copied(),
                _ => None,
            }),
            _ => Ok(None),
        }
    }

    pub(super) fn return_to_caller(&mut self) {
        self.push(
            self.inline_exit
                .map_or(I::Return, |depth| I::Br(self.depth - depth)),
        );
    }
}

fn borrowed_local(arg: &Expression) -> Option<usize> {
    if let E::Borrow(inner) = &visit::without_reference(arg).kind
        && let E::Local(id) = inner.kind
    {
        Some(id)
    } else {
        None
    }
}

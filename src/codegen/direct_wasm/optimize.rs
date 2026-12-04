use super::{RelocRef, lower::Body};
use wasm_encoder::{BlockType, Instruction as I, ValType};

type Op = (I<'static>, Option<RelocRef>);

const MAX_PASSES: usize = 3;

pub(super) fn optimize(
    body: &mut Body,
    locals: usize,
    parameters: u32,
    spilled: impl Fn(u32) -> bool,
) {
    let mut relocs = std::mem::take(&mut body.relocs);
    let mut code: Vec<_> = std::mem::take(&mut body.instructions)
        .into_iter()
        .enumerate()
        .map(|(pos, i)| (i, relocs.remove(&pos)))
        .collect();
    for _ in 0..MAX_PASSES {
        let ranged = eliminate_range_checks(&mut code, locals, parameters, &spilled);
        let (mut next, folded) = peepholes(code, locals, &spilled);
        let pruned = prune_control(&mut next);
        let dead_writes = drop_dead_writes(&mut next, locals, &spilled);
        code = next;
        if !(ranged || folded || pruned || dead_writes) {
            break;
        }
    }
    body.instructions.reserve(code.len());
    for (i, reloc) in code {
        if let Some(reloc) = reloc {
            body.relocs.insert(body.instructions.len(), reloc);
        }
        body.instructions.push(i);
    }
}

#[derive(Clone, Copy, Default)]
struct Bound {
    max_u: Option<u64>,
    local: Option<LocalVersion>,
    // A non-wrapping sum is at least the value read from this local version.
    ge_local: Option<LocalVersion>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LocalVersion {
    slot: usize,
    write: usize,
}

#[derive(Default)]
struct LocalBound {
    write: usize,
    global_max: Option<u64>,
    scoped: Option<Bound>,
    single_definition: bool,
}

#[derive(Default)]
enum Exits {
    #[default]
    Unreachable,
    Reachable(Option<u64>),
}

impl Exits {
    fn join(&mut self, max_u: Option<u64>) {
        *self = Self::Reachable(match *self {
            Self::Unreachable => max_u,
            Self::Reachable(previous) => previous.zip(max_u).map(|(a, b)| a.max(b)),
        });
    }
}

struct RangeBlock {
    ty: BlockType,
    is_loop: bool,
    implicit_else: bool,
    entered: bool,
    exits: Exits,
    guard: Option<(usize, u64)>,
}

impl RangeBlock {
    fn exit(&mut self, value: Bound) {
        let max_u = match self.ty {
            BlockType::Result(ValType::I32 | ValType::I64) => value.max_u,
            _ => None,
        };
        self.exits.join(max_u);
    }
}

struct RangeAnalysis {
    // Track only the suffix whose stack effects are known. Popping past it
    // loses information about a value without disturbing later pushes.
    stack: Vec<Bound>,
    locals: Vec<LocalBound>,
    dirty: Vec<usize>,
    blocks: Vec<RangeBlock>,
    reachable: bool,
}

impl RangeAnalysis {
    fn pop(&mut self) -> Bound {
        self.stack.pop().unwrap_or_default()
    }

    fn barrier(&mut self) {
        self.stack.clear();
        self.clear_scoped();
    }

    fn clear_scoped(&mut self) {
        for slot in self.dirty.drain(..) {
            self.locals[slot].scoped = None;
        }
    }

    fn set_scoped(&mut self, slot: usize, bound: Bound) {
        let local = &mut self.locals[slot];
        if local.scoped.is_none() {
            self.dirty.push(slot);
        }
        local.scoped = Some(bound);
    }

    fn current(&self, local: LocalVersion) -> bool {
        self.locals[local.slot].write == local.write
    }

    fn branch(&mut self, depth: u32, value: Bound) {
        if self.reachable
            && let Some(index) = self.blocks.len().checked_sub(1)
            && let Some(index) = index.checked_sub(depth as usize)
            && !self.blocks[index].is_loop
        {
            self.blocks[index].exit(value);
        }
    }

    fn guard_limit(&self, guard: &[Op], spilled: &impl Fn(u32) -> bool) -> Option<(usize, u64)> {
        let [(I::LocalGet(slot), None), (rhs, None), (cmp, None)] = guard else {
            return None;
        };
        if spilled(*slot) {
            return None;
        }
        let slot = *slot as usize;
        let local = self.locals.get(slot)?;
        let limit = match (rhs, cmp) {
            (I::I32Const(c), I::I32GeU) => u64::from(c.cast_unsigned()).checked_sub(1),
            (I::I64Const(c), I::I64GeU) => c.cast_unsigned().checked_sub(1),
            (I::I32Const(c), I::I32GtU) => Some(u64::from(c.cast_unsigned())),
            (I::I64Const(c), I::I64GtU) => Some(c.cast_unsigned()),
            _ => None,
        }?;
        let max = local
            .scoped
            .and_then(|bound| bound.max_u)
            .into_iter()
            .chain(local.global_max)
            .fold(limit, u64::min);
        Some((slot, max))
    }

    fn narrow(&mut self, guard: Option<(usize, u64)>) {
        if let Some((slot, max)) = guard {
            self.set_scoped(
                slot,
                Bound {
                    max_u: Some(max),
                    ..Bound::default()
                },
            );
        }
    }

    fn scan(&mut self, code: &[Op], spilled: &impl Fn(u32) -> bool) -> Vec<ComparisonFold> {
        let mut folds = Vec::new();
        for (pos, (op, reloc)) in code.iter().enumerate() {
            if reloc.is_some() {
                // Constants with relocations are placeholders. A relocated call
                // has an unknown stack effect, just like any other call.
                if matches!(op, I::I32Const(_) | I::I64Const(_) | I::GlobalGet(_)) {
                    self.stack.push(Bound::default());
                } else {
                    self.barrier();
                }
                continue;
            }
            match *op {
                I::Block(ty) | I::Loop(ty) | I::If(ty) => {
                    let guard = if self.reachable
                        && matches!(op, I::If(BlockType::Empty))
                        && matches!(
                            code.get(pos + 1..pos + 3),
                            Some([(I::Unreachable, None), (I::End, None)])
                        ) {
                        code.get(pos.wrapping_sub(3)..pos)
                            .and_then(|guard| self.guard_limit(guard, spilled))
                    } else {
                        None
                    };
                    self.blocks.push(RangeBlock {
                        ty,
                        is_loop: matches!(op, I::Loop(_)),
                        implicit_else: matches!(op, I::If(_)),
                        entered: self.reachable,
                        exits: Exits::Unreachable,
                        guard,
                    });
                    self.barrier();
                }
                I::Else => {
                    let value = self.pop();
                    if let Some(block) = self.blocks.last_mut() {
                        if self.reachable {
                            block.exit(value);
                        }
                        block.implicit_else = false;
                        self.reachable = block.entered;
                    }
                    self.barrier();
                }
                I::End => {
                    let value = self.pop();
                    self.barrier();
                    if let Some(mut block) = self.blocks.pop() {
                        if self.reachable {
                            block.exit(value);
                        }
                        if block.implicit_else && block.entered {
                            block.exits.join(None);
                        }
                        self.reachable = matches!(block.exits, Exits::Reachable(_));
                        if let Exits::Reachable(max_u) = block.exits
                            && matches!(block.ty, BlockType::Result(_))
                        {
                            self.stack.push(Bound {
                                max_u,
                                ..Bound::default()
                            });
                        }
                        if self.reachable {
                            self.narrow(block.guard);
                        }
                    }
                }
                I::BrIf(depth) => {
                    self.pop(); // Condition above any branch result.
                    self.branch(depth, self.stack.last().copied().unwrap_or_default());
                    let guard = if self.reachable {
                        code.get(pos.wrapping_sub(3)..pos)
                            .and_then(|guard| self.guard_limit(guard, spilled))
                    } else {
                        None
                    };
                    self.clear_scoped();
                    self.narrow(guard);
                }
                I::Br(depth) => {
                    self.branch(depth, self.stack.last().copied().unwrap_or_default());
                    self.barrier();
                    self.reachable = false;
                }
                I::BrTable(ref targets, default) => {
                    for depth in targets.iter().copied().chain([default]) {
                        self.branch(depth, Bound::default());
                    }
                    self.barrier();
                    self.reachable = false;
                }
                I::Return | I::Unreachable => {
                    self.barrier();
                    self.reachable = false;
                }
                _ if !self.reachable => {}
                I::LocalGet(slot) if !spilled(slot) && (slot as usize) < self.locals.len() => {
                    let slot = slot as usize;
                    let local = &self.locals[slot];
                    let bound = local.scoped.unwrap_or(Bound {
                        max_u: local.global_max,
                        ..Bound::default()
                    });
                    self.stack.push(Bound {
                        local: Some(LocalVersion {
                            slot,
                            write: local.write,
                        }),
                        ..bound
                    });
                }
                I::LocalSet(slot) | I::LocalTee(slot) => {
                    let mut bound = self.pop();
                    if !spilled(slot)
                        && let Some(local) = self.locals.get_mut(slot as usize)
                    {
                        let slot = slot as usize;
                        local.write = pos + 1;
                        if local.single_definition
                            && let Some(max) = bound.max_u
                        {
                            local.global_max =
                                Some(local.global_max.map_or(max, |old| old.min(max)));
                        }
                        bound.local = Some(LocalVersion {
                            slot,
                            write: local.write,
                        });
                        self.set_scoped(slot, bound);
                    } else {
                        bound = Bound::default();
                    }
                    if matches!(op, I::LocalTee(_)) {
                        self.stack.push(bound);
                    }
                }
                I::Drop => {
                    self.pop();
                }
                I::Select => {
                    self.pop();
                    let b = self.pop();
                    let a = self.pop();
                    self.push_max(a.max_u.zip(b.max_u).map(|(a, b)| a.max(b)));
                }
                I::I32Const(_) | I::I64Const(_) => self.push_max(unsigned_const(op)),
                I::LocalGet(_) | I::GlobalGet(_) | I::F32Const(_) | I::F64Const(_) => {
                    self.push_max(None);
                }
                I::I32Load8U(_) | I::I64Load8U(_) => {
                    self.pop();
                    self.push_max(Some(u64::from(u8::MAX)));
                }
                I::I32Load16U(_) | I::I64Load16U(_) => {
                    self.pop();
                    self.push_max(Some(u64::from(u16::MAX)));
                }
                I::I64Load32U(_) | I::I64ExtendI32U | I::I32WrapI64 => {
                    let value = self.pop();
                    let max32 = u64::from(u32::MAX);
                    let max = match op {
                        I::I64Load32U(_) => max32,
                        _ => value.max_u.filter(|&max| max <= max32).unwrap_or(max32),
                    };
                    self.push_max(Some(max));
                }
                I::I32Eqz | I::I64Eqz => {
                    self.pop();
                    self.push_max(Some(1));
                }
                _ if boolean(op) => {
                    let rhs = self.pop();
                    let lhs = self.pop();
                    if let Some(fold) = self.fold_comparison(code, pos, lhs, rhs, spilled) {
                        self.push_max(Some(u64::from(fold.value.cast_unsigned())));
                        folds.push(fold);
                    } else {
                        self.push_max(Some(1));
                    }
                }
                _ => self.transfer_binary(code, pos),
            }
        }
        folds
    }

    fn push_max(&mut self, max_u: Option<u64>) {
        self.stack.push(Bound {
            max_u,
            ..Bound::default()
        });
    }

    fn transfer_binary(&mut self, code: &[Op], pos: usize) {
        let op = &code[pos].0;
        let limit = match op {
            I::I32And
            | I::I32Or
            | I::I32Xor
            | I::I32Add
            | I::I32Mul
            | I::I32ShrU
            | I::I32RemU
            | I::I32DivU => u64::from(u32::MAX),
            I::I64And
            | I::I64Or
            | I::I64Xor
            | I::I64Add
            | I::I64Mul
            | I::I64ShrU
            | I::I64RemU
            | I::I64DivU => u64::MAX,
            _ => {
                self.stack.clear();
                return;
            }
        };
        let rhs = self.pop().max_u;
        let lhs = self.pop();
        let both = lhs.max_u.zip(rhs);
        let constant = || plain(code, pos.wrapping_sub(1)).and_then(unsigned_const);
        let max_u = match op {
            I::I32And | I::I64And => lhs.max_u.into_iter().chain(rhs).min(),
            I::I32Or | I::I32Xor | I::I64Or | I::I64Xor => {
                both.map(|(a, b)| u64::MAX.checked_shr((a | b).leading_zeros()).unwrap_or(0))
            }
            I::I32Add | I::I64Add => both.and_then(|(a, b)| a.checked_add(b)),
            I::I32Mul | I::I64Mul => both.and_then(|(a, b)| a.checked_mul(b)),
            I::I32ShrU | I::I64ShrU => constant()
                .map(|k| lhs.max_u.unwrap_or(limit) >> (k & u64::from(limit.count_ones() - 1))),
            I::I32RemU | I::I64RemU => constant().and_then(|c| c.checked_sub(1)),
            I::I32DivU | I::I64DivU => {
                constant().and_then(|c| lhs.max_u.unwrap_or(limit).checked_div(c))
            }
            _ => None,
        }
        .filter(|&max| max <= limit);
        let ge_local = if max_u.is_some() && matches!(op, I::I32Add | I::I64Add) {
            lhs.local.filter(|&local| self.current(local))
        } else {
            None
        };
        self.stack.push(Bound {
            max_u,
            ge_local,
            local: None,
        });
    }

    fn fold_comparison(
        &self,
        code: &[Op],
        pos: usize,
        lhs: Bound,
        rhs: Bound,
        spilled: &impl Fn(u32) -> bool,
    ) -> Option<ComparisonFold> {
        let op = &code[pos].0;
        let left = plain(code, pos.wrapping_sub(2));
        let right = plain(code, pos.wrapping_sub(1))?;
        let test = if matches!(op, I::I32GtU | I::I64GtU)
            && let (Some(I::LocalGet(_)), I::LocalGet(_)) = (left, right)
            && let Some(source) = rhs.ge_local
            && lhs.local == Some(source)
            && self.current(source)
        {
            false
        } else {
            let c = unsigned_const(right)?;
            let max = lhs.max_u?;
            match op {
                I::I32GeU | I::I64GeU | I::I32Eq | I::I64Eq if max < c => false,
                I::I32GtU | I::I64GtU if max <= c => false,
                I::I32LtU | I::I64LtU | I::I32Ne | I::I64Ne if max < c => true,
                I::I32LeU | I::I64LeU if max <= c => true,
                I::I32LtS if c == 0 && max <= u64::from(i32::MAX.cast_unsigned()) => false,
                I::I64LtS if c == 0 && max <= i64::MAX.cast_unsigned() => false,
                _ => return None,
            }
        };
        let pure_lhs = matches!(left, Some(I::LocalGet(slot)) if !spilled(*slot))
            || left.and_then(unsigned_const).is_some();
        Some(ComparisonFold {
            pos,
            pure_lhs,
            value: i32::from(test),
        })
    }
}

struct ComparisonFold {
    pos: usize,
    pure_lhs: bool,
    value: i32,
}

fn plain(code: &[Op], pos: usize) -> Option<&I<'static>> {
    code.get(pos)
        .and_then(|(op, reloc)| reloc.is_none().then_some(op))
}

fn unsigned_const(op: &I<'_>) -> Option<u64> {
    match op {
        I::I32Const(n) => Some(u64::from(n.cast_unsigned())),
        I::I64Const(n) => Some(n.cast_unsigned()),
        _ => None,
    }
}

fn eliminate_range_checks(
    code: &mut Vec<Op>,
    locals: usize,
    parameters: u32,
    spilled: &impl Fn(u32) -> bool,
) -> bool {
    let mut writes = vec![0u8; locals];
    for (op, _) in code.iter() {
        if let I::LocalSet(slot) | I::LocalTee(slot) = *op
            && slot >= parameters
            && !spilled(slot)
            && let Some(count) = writes.get_mut(slot as usize)
        {
            *count = count.saturating_add(1);
        }
    }
    let mut analysis = RangeAnalysis {
        stack: Vec::new(),
        locals: writes
            .into_iter()
            .map(|count| LocalBound {
                single_definition: count == 1,
                ..LocalBound::default()
            })
            .collect(),
        dirty: Vec::new(),
        blocks: Vec::new(),
        reachable: true,
    };
    let mut folds = analysis.scan(code, spilled);
    // A bound at the only definition also holds before the write, where
    // the local is zero, and at loop entries reached after the write.
    if analysis
        .locals
        .iter()
        .any(|local| local.global_max.is_some())
    {
        analysis.barrier();
        for local in &mut analysis.locals {
            local.write = 0;
        }
        analysis.reachable = true;
        analysis.blocks.clear();
        folds = analysis.scan(code, spilled);
    }
    if folds.is_empty() {
        return false;
    }
    let mut removed = vec![false; code.len()];
    for fold in folds {
        if fold.pure_lhs {
            removed[fold.pos - 2..fold.pos].fill(true);
        } else {
            code[fold.pos - 1].0 = I::Drop;
        }
        code[fold.pos].0 = I::I32Const(fold.value);
    }
    let mut removed = removed.into_iter();
    code.retain(|_| removed.next() == Some(false));
    true
}

fn peepholes(code: Vec<Op>, locals: usize, spilled: &impl Fn(u32) -> bool) -> (Vec<Op>, bool) {
    let mut out = Vec::with_capacity(code.len());
    let mut values = vec![None::<I<'static>>; locals];
    let mut dependents = vec![Vec::<u32>::new(); locals];
    let mut dirty = Vec::new();
    let mut changed = false;
    for (mut i, reloc) in code {
        if reloc.is_some() {
            out.push((i, reloc));
            continue;
        }
        match i {
            I::LocalGet(slot) if !spilled(slot) => {
                if let Some(Some(value)) = values.get(slot as usize) {
                    i = value.clone();
                    changed = true;
                }
            }
            I::LocalSet(slot) | I::LocalTee(slot) if (slot as usize) < locals && !spilled(slot) => {
                let index = slot as usize;
                values[index] = None;
                for dependent in dependents[index].drain(..) {
                    let value = &mut values[dependent as usize];
                    if matches!(*value, Some(I::LocalGet(source)) if source == slot) {
                        *value = None;
                    }
                }
                match out.last() {
                    Some((constant @ (I::I32Const(_) | I::I64Const(_)), None)) => {
                        let constant = constant.clone();
                        values[index] = Some(constant.clone());
                        dirty.push(slot);
                        if matches!(i, I::LocalTee(_)) {
                            out.push((I::LocalSet(slot), None));
                            out.push((constant, None));
                            changed = true;
                            continue;
                        }
                    }
                    Some((I::LocalGet(source), None))
                        if *source != slot && (*source as usize) < locals && !spilled(*source) =>
                    {
                        values[index] = Some(I::LocalGet(*source));
                        let copies = &mut dependents[*source as usize];
                        if copies.is_empty() {
                            dirty.push(*source);
                        }
                        copies.push(slot);
                        dirty.push(slot);
                    }
                    _ => {}
                }
            }
            I::Block(_)
            | I::Loop(_)
            | I::If(_)
            | I::Else
            | I::End
            | I::Br(_)
            | I::BrIf(_)
            | I::BrTable(..)
            | I::Return
            | I::Unreachable => {
                for slot in dirty.drain(..) {
                    values[slot as usize] = None;
                    dependents[slot as usize].clear();
                }
            }
            _ => {}
        }
        let count = out.len();
        if let Some((operands, replacement)) = rewrite(&out, &i, spilled) {
            out.truncate(count - operands);
            if let Some(replacement) = replacement {
                out.push((replacement, None));
            }
            changed = true;
        } else if let Some((count, shift)) = out.last().and_then(|last| strength_reduce(last, &i)) {
            out.pop();
            out.push((count, None));
            out.push((shift, None));
            changed = true;
        } else {
            out.push((i, None));
        }
    }
    (out, changed)
}

fn rewrite(
    out: &[Op],
    op: &I<'static>,
    spilled: &impl Fn(u32) -> bool,
) -> Option<(usize, Option<I<'static>>)> {
    let (last, None) = out.last()? else {
        return None;
    };
    let previous = out
        .get(out.len().wrapping_sub(2))
        .and_then(|(i, r)| r.is_none().then_some(i));
    let unary = match (last, op) {
        (I::I32Const(n), I::I32Eqz) => Some(I::I32Const(i32::from(*n == 0))),
        (I::I64Const(n), I::I64Eqz) => Some(I::I32Const(i32::from(*n == 0))),
        (I::I32Const(0), I::I32Eq) if !matches!(previous, Some(I::I32Const(_))) => Some(I::I32Eqz),
        (I::I64Const(0), I::I64Eq) if !matches!(previous, Some(I::I64Const(_))) => Some(I::I64Eqz),
        (I::I32Const(n), I::I64ExtendI32S) => Some(I::I64Const(i64::from(*n))),
        (I::I32Const(n), I::I64ExtendI32U) => Some(I::I64Const(i64::from(n.cast_unsigned()))),
        (I::I64Const(value), I::I32WrapI64) => {
            let [a, b, c, d, ..] = value.to_le_bytes();
            Some(I::I32Const(i32::from_le_bytes([a, b, c, d])))
        }
        (I::I32Const(n), I::I32Extend8S) => Some(I::I32Const(n.wrapping_shl(24) >> 24)),
        (I::I32Const(n), I::I32Extend16S) => Some(I::I32Const(n.wrapping_shl(16) >> 16)),
        (I::I64ExtendI32S | I::I64ExtendI32U, I::I32WrapI64)
        | (I::I32Const(0), I::BrIf(_))
        | (I::Block(wasm_encoder::BlockType::Empty), I::End)
        | (I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_), I::Drop) => {
            return Some((1, None));
        }
        (I::I32Const(_), I::BrIf(depth)) => Some(I::Br(*depth)),
        (I::LocalGet(slot), I::Drop) if !spilled(*slot) => return Some((1, None)),
        (I::LocalSet(set), I::LocalGet(get)) if set == get && !spilled(*set) => {
            Some(I::LocalTee(*set))
        }
        (I::LocalTee(slot), I::Drop) if !spilled(*slot) => Some(I::LocalSet(*slot)),
        (I::I32Eqz, I::I32Eqz) if previous.is_some_and(boolean) => return Some((1, None)),
        _ => None,
    };
    if let Some(unary) = unary {
        return Some((1, Some(unary)));
    }
    if let (I::Select, I::I32Const(test)) = (op, last) {
        let second = previous?;
        let (first, None) = out.get(out.len().checked_sub(3)?)? else {
            return None;
        };
        // Both values have already been evaluated. Drop the unselected
        // producer only if evaluating it has no effects and cannot trap.
        let pure = |i: &I<'_>| {
            matches!(
                i,
                I::I32Const(_) | I::I64Const(_) | I::F32Const(_) | I::F64Const(_)
            ) || matches!(i, I::LocalGet(slot) if !spilled(*slot))
        };
        if pure(first) && pure(second) {
            return Some((3, Some(if *test == 0 { second } else { first }.clone())));
        }
    }
    macro_rules! integer {
        ($c:ident, $n:ident, $t:ty, $add:ident, $sub:ident, $mul:ident,
         $and:ident, $or:ident, $xor:ident, $shl:ident, $shr_s:ident, $shr_u:ident,
         $eq:ident, $ne:ident, $lt_s:ident, $lt_u:ident, $le_s:ident, $le_u:ident,
         $gt_s:ident, $gt_u:ident, $ge_s:ident, $ge_u:ident) => {{
            let rhs: $t = *$n;
            if let Some(I::$c(lhs)) = previous {
                let lhs = *lhs;
                // Only the low five or six bits participate in a Wasm shift.
                let shift = u32::from(rhs.to_le_bytes()[0]);
                let value = match op {
                    I::$add => Some(lhs.wrapping_add(rhs)),
                    I::$sub => Some(lhs.wrapping_sub(rhs)),
                    I::$mul => Some(lhs.wrapping_mul(rhs)),
                    I::$and => Some(lhs & rhs),
                    I::$or => Some(lhs | rhs),
                    I::$xor => Some(lhs ^ rhs),
                    I::$shl => Some(lhs.wrapping_shl(shift)),
                    I::$shr_s => Some(lhs.wrapping_shr(shift)),
                    I::$shr_u => Some(lhs.cast_unsigned().wrapping_shr(shift).cast_signed()),
                    _ => None,
                };
                if let Some(value) = value {
                    return Some((2, Some(I::$c(value))));
                }
                let cmp = match op {
                    I::$eq => Some(lhs == rhs),
                    I::$ne => Some(lhs != rhs),
                    I::$lt_s => Some(lhs < rhs),
                    I::$lt_u => Some(lhs.cast_unsigned() < rhs.cast_unsigned()),
                    I::$le_s => Some(lhs <= rhs),
                    I::$le_u => Some(lhs.cast_unsigned() <= rhs.cast_unsigned()),
                    I::$gt_s => Some(lhs > rhs),
                    I::$gt_u => Some(lhs.cast_unsigned() > rhs.cast_unsigned()),
                    I::$ge_s => Some(lhs >= rhs),
                    I::$ge_u => Some(lhs.cast_unsigned() >= rhs.cast_unsigned()),
                    _ => None,
                };
                if let Some(cmp) = cmp {
                    return Some((2, Some(I::I32Const(i32::from(cmp)))));
                }
            }
            match (op, rhs) {
                (I::$add | I::$sub | I::$or | I::$xor | I::$shl | I::$shr_s | I::$shr_u, 0)
                | (I::$mul, 1)
                | (I::$and, -1) => Some((1, None)),
                _ => None,
            }
        }};
    }
    match last {
        I::I32Const(n) => integer!(
            I32Const, n, i32, I32Add, I32Sub, I32Mul, I32And, I32Or, I32Xor, I32Shl, I32ShrS,
            I32ShrU, I32Eq, I32Ne, I32LtS, I32LtU, I32LeS, I32LeU, I32GtS, I32GtU, I32GeS, I32GeU
        ),
        I::I64Const(n) => integer!(
            I64Const, n, i64, I64Add, I64Sub, I64Mul, I64And, I64Or, I64Xor, I64Shl, I64ShrS,
            I64ShrU, I64Eq, I64Ne, I64LtS, I64LtU, I64LeS, I64LeU, I64GtS, I64GtU, I64GeS, I64GeU
        ),
        _ => None,
    }
}

fn strength_reduce(last: &Op, op: &I<'static>) -> Option<(I<'static>, I<'static>)> {
    match (last, op) {
        ((I::I32Const(n), None), I::I32Mul) if n.cast_unsigned().is_power_of_two() => {
            Some((I::I32Const(n.trailing_zeros().cast_signed()), I::I32Shl))
        }
        ((I::I64Const(n), None), I::I64Mul) if n.cast_unsigned().is_power_of_two() => {
            Some((I::I64Const(i64::from(n.trailing_zeros())), I::I64Shl))
        }
        _ => None,
    }
}

fn boolean(i: &I<'_>) -> bool {
    matches!(
        i,
        I::I32Const(0 | 1)
            | I::I32Eqz
            | I::I64Eqz
            | I::I32Eq
            | I::I32Ne
            | I::I32LtS
            | I::I32LtU
            | I::I32LeS
            | I::I32LeU
            | I::I32GtS
            | I::I32GtU
            | I::I32GeS
            | I::I32GeU
            | I::I64Eq
            | I::I64Ne
            | I::I64LtS
            | I::I64LtU
            | I::I64LeS
            | I::I64LeU
            | I::I64GtS
            | I::I64GtU
            | I::I64GeS
            | I::I64GeU
    )
}

fn opens_block(i: &I<'_>) -> bool {
    matches!(i, I::Block(_) | I::Loop(_) | I::If(_))
}

fn prune_control(code: &mut Vec<Op>) -> bool {
    let original_len = code.len();
    let mut removed = vec![false; original_len];
    let mut blocks: Vec<(usize, Option<usize>)> = Vec::new();
    let mut reloc_count = Vec::with_capacity(original_len + 1);
    reloc_count.push(0);
    for (_, reloc) in code.iter() {
        reloc_count.push(reloc_count[reloc_count.len() - 1] + usize::from(reloc.is_some()));
    }
    let has_reloc = |start, end| reloc_count[start] != reloc_count[end];
    for end in 0..original_len {
        match code[end].0 {
            ref i if opens_block(i) => blocks.push((end, None)),
            I::Else => {
                if let Some((_, alternative)) = blocks.last_mut() {
                    *alternative = Some(end);
                }
            }
            I::End => {
                let Some((start, alternative)) = blocks.pop() else {
                    continue;
                };
                let Some(condition) = start.checked_sub(1) else {
                    continue;
                };
                let ((I::I32Const(test), None), (I::If(ty), None)) =
                    (&code[condition], &code[start])
                else {
                    continue;
                };
                let (first, last) = if *test == 0 {
                    (start + 1, alternative.map_or(end, |pos| pos + 1))
                } else {
                    (alternative.unwrap_or(end), end)
                };
                if has_reloc(first, last) {
                    continue;
                }
                // Retain the If's label and type so branch depths and stack
                // validation stay unchanged in the selected arm.
                code[start].0 = I::Block(*ty);
                removed[condition] = true;
                removed[first..last].fill(true);
            }
            _ => {}
        }
    }
    let mut pos = 0;
    while pos < original_len {
        if !removed[pos]
            && matches!(
                code[pos].0,
                I::Br(_) | I::BrTable(..) | I::Return | I::Unreachable
            )
        {
            let start = pos + 1;
            let mut nesting = 0;
            pos = start;
            while pos < original_len {
                if !removed[pos] {
                    match code[pos].0 {
                        ref i if opens_block(i) => nesting += 1,
                        I::End | I::Else if nesting == 0 => break,
                        I::End => nesting -= 1,
                        _ => {}
                    }
                }
                pos += 1;
            }
            if !has_reloc(start, pos) {
                removed[start..pos].fill(true);
            }
        } else {
            pos += 1;
        }
    }
    let mut remove = removed.into_iter();
    code.retain(|_| {
        !remove
            .next()
            .expect("one removal flag per Wasm instruction")
    });
    original_len != code.len()
}

fn drop_dead_writes(code: &mut Vec<Op>, locals: usize, spilled: &impl Fn(u32) -> bool) -> bool {
    let mut read = vec![false; locals];
    for (i, _) in code.iter() {
        if let I::LocalGet(slot) = i
            && let Some(read) = read.get_mut(*slot as usize)
        {
            *read = true;
        }
    }
    let mut changed = false;
    code.retain_mut(|(i, reloc)| {
        if reloc.is_none()
            && let I::LocalSet(slot) | I::LocalTee(slot) = *i
            && read.get(slot as usize) == Some(&false)
            && !spilled(slot)
        {
            changed = true;
            if matches!(i, I::LocalTee(_)) {
                return false;
            }
            *i = I::Drop;
        }
        true
    });
    changed
}

pub(super) fn compact_locals(body: &mut Body, parameters: u32) {
    let mut slots = vec![None; body.locals.len()];
    for i in &body.instructions {
        if let I::LocalGet(slot) | I::LocalSet(slot) | I::LocalTee(slot) = *i
            && slot >= parameters
        {
            slots[(slot - parameters) as usize] = Some(slot);
        }
    }
    let mut next = parameters;
    let mut entries = slots.iter_mut();
    body.locals.retain(|_| {
        let entry = entries.next().expect("one remapping entry per Wasm local");
        if entry.is_some() {
            *entry = Some(next);
            next += 1;
            true
        } else {
            false
        }
    });
    for i in &mut body.instructions {
        if let I::LocalGet(slot) | I::LocalSet(slot) | I::LocalTee(slot) = i
            && *slot >= parameters
        {
            *slot = slots[(*slot - parameters) as usize].expect("referenced Wasm local has a slot");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Body, I, Op, RelocRef, compact_locals, eliminate_range_checks, optimize, peepholes,
    };
    use wasm_encoder::{BlockType, ValType};

    fn range_code(instructions: Vec<I<'static>>, locals: usize, parameters: u32) -> Vec<Op> {
        let mut code = instructions.into_iter().map(|op| (op, None)).collect();
        eliminate_range_checks(&mut code, locals, parameters, &|_| false);
        code
    }

    #[test]
    fn bounds_integer_transfers_without_dropping_the_producer() {
        use I::*;
        let mem = wasm_encoder::MemArg {
            offset: 0,
            align: 0,
            memory_index: 0,
        };
        for (producer, cmp, rhs) in [
            (vec![LocalGet(0), I32Load8U(mem)], I32GeU, I32Const(256)),
            (vec![LocalGet(0), I64Load16U(mem)], I64GeU, I64Const(65536)),
            (
                vec![LocalGet(0), I64Load32U(mem)],
                I64GtU,
                I64Const(i64::from(u32::MAX)),
            ),
            (vec![LocalGet(0), I64ExtendI32U], I64LtS, I64Const(0)),
            (vec![LocalGet(1), I32WrapI64], I32GtU, I32Const(-1)),
            (
                vec![LocalGet(0), I32Const(63), I32ShrU],
                I32GtU,
                I32Const(1),
            ),
            (
                vec![LocalGet(1), I64Const(127), I64ShrU],
                I64GtU,
                I64Const(1),
            ),
            (vec![LocalGet(0), I32Const(9), I32RemU], I32GeU, I32Const(9)),
            (
                vec![LocalGet(1), I64Const(-1), I64DivU],
                I64GeU,
                I64Const(2),
            ),
            (
                vec![LocalGet(0), I32Const(0), I32And, I32Const(0), I32Or],
                I32GtU,
                I32Const(0),
            ),
            (
                vec![I64Const(4), LocalGet(1), I64Const(2), I64And, I64Xor],
                I64GeU,
                I64Const(8),
            ),
            (
                vec![LocalGet(0), I32Const(7), I32And, I32Const(3), I32Mul],
                I32GtU,
                I32Const(21),
            ),
            (
                vec![
                    I64Const(7),
                    I64Const(9),
                    LocalGet(0),
                    Select,
                    I64Const(9),
                    I64Add,
                ],
                I64GtU,
                I64Const(18),
            ),
        ] {
            let prefix = producer.len();
            let code = range_code(producer.into_iter().chain([rhs, cmp]).collect(), 2, 2);
            assert!(matches!(
                &code[prefix..],
                [(Drop, None), (I32Const(0), None)]
            ));
        }
        for cmp in [I64LtU, I64LeU, I64Ne] {
            let code = range_code(
                vec![LocalGet(0), I64Const(1), I64And, I64Const(2), cmp],
                1,
                1,
            );
            assert!(matches!(&code[3..], [(Drop, None), (I32Const(1), None)]));
        }
    }

    #[test]
    fn joins_all_reachable_block_exits() {
        use I::*;
        for (branch, folded) in [
            (Br(1), true),
            (BrIf(1), true),
            (BrTable([1].as_slice().into(), 1), false),
        ] {
            let mut code = vec![
                Block(BlockType::Result(ValType::I64)),
                LocalGet(0),
                If(BlockType::Empty),
                I64Const(6),
            ];
            if !matches!(branch, Br(_)) {
                code.push(LocalGet(0));
            }
            let drop_fallthrough = matches!(branch, BrIf(_));
            code.push(branch);
            if drop_fallthrough {
                code.push(Drop);
            }
            code.extend([End, I64Const(7), End, I64Const(8), I64GeU]);
            let code = range_code(code, 1, 1);
            assert_eq!(matches!(code.last(), Some((I32Const(0), None))), folded);
        }
        let code = range_code(
            vec![
                LocalGet(0),
                If(BlockType::Result(ValType::I64)),
                I64Const(0),
                Else,
                LocalGet(1),
                End,
                I64Const(1),
                I64GeU,
            ],
            2,
            2,
        );
        assert!(matches!(code.last(), Some((I64GeU, None))));
    }

    #[test]
    fn bounds_single_definitions_across_control_flow() {
        use I::*;
        for (parameters, multiple, folded) in
            [(1, false, true), (2, false, false), (1, true, false)]
        {
            let mut code = vec![
                Loop(BlockType::Empty),
                LocalGet(1),
                I64Const(8),
                I64GeU,
                Drop,
                LocalGet(0),
                I64Const(7),
                I64And,
                LocalSet(1),
            ];
            if multiple {
                code.extend([I64Const(-1), LocalSet(1)]);
            }
            code.extend([Br(0), End]);
            let code = range_code(code, 2, parameters);
            assert_eq!(code.iter().all(|(op, _)| !matches!(op, I64GeU)), folded);
        }
    }

    #[test]
    fn narrows_guard_fallthrough_and_invalidates_on_write() {
        use I::*;
        for guard in [
            vec![
                LocalGet(0),
                I64Const(8),
                I64GeU,
                If(BlockType::Empty),
                Unreachable,
                End,
            ],
            vec![LocalGet(0), I64Const(7), I64GtU, BrIf(0)],
        ] {
            let mut code = vec![Block(BlockType::Empty)];
            code.extend(guard);
            let after_guard = code.len();
            code.extend([
                LocalGet(0),
                I64Const(8),
                I64GeU,
                Drop,
                I64Const(8),
                LocalSet(0),
                LocalGet(0),
                I64Const(8),
                I64GeU,
                Drop,
                End,
                LocalGet(0),
                I64Const(8),
                I64GeU,
            ]);
            let code = range_code(code, 1, 1);
            assert!(matches!(code[after_guard], (I32Const(0), None)));
            assert_eq!(
                code[after_guard..]
                    .iter()
                    .filter(|(op, _)| matches!(op, I64GeU))
                    .count(),
                2
            );
        }
    }

    #[test]
    fn proves_add_order_only_for_the_same_local_version() {
        use I::*;
        for (lhs_max, change_source, folded) in
            [(7, false, true), (7, true, false), (-1, false, false)]
        {
            let mut code = vec![
                LocalGet(0),
                I64Const(lhs_max),
                I64And,
                LocalTee(1),
                I64Const(1),
                I64Add,
                LocalTee(2),
                Drop,
            ];
            if change_source {
                code.extend([I64Const(-1), LocalSet(1)]);
            }
            code.extend([LocalGet(1), LocalGet(2), I64GtU]);
            let code = range_code(code, 3, 1);
            assert_eq!(matches!(code.last(), Some((I32Const(0), None))), folded);
        }
    }

    #[test]
    fn relocated_constants_are_unknown_and_survive_range_folding() {
        use I::*;
        let mut code = vec![
            (I64Const(0), Some(RelocRef::Static(1))),
            (I64Const(1), None),
            (I64GeU, None),
            (Drop, None),
            (I64Const(0), Some(RelocRef::Static(2))),
            (I64Const(7), None),
            (I64And, None),
            (I64Const(8), None),
            (I64GeU, None),
        ];
        assert!(eliminate_range_checks(&mut code, 0, 0, &|_| false));
        assert!(matches!(code[2], (I64GeU, None)));
        assert!(matches!(code[4], (I64Const(0), Some(RelocRef::Static(2)))));
        assert!(matches!(
            &code[6..],
            [(I64And, None), (Drop, None), (I32Const(0), None)]
        ));
    }

    #[test]
    fn propagates_bounds_through_many_straight_line_locals() {
        use I::*;
        let locals = 16_000;
        let mut body = Body::with_locals(vec![ValType::I64; locals as usize]);
        let code = &mut body.instructions;
        code.extend([LocalGet(0), I64Const(7), I64And, LocalSet(1)]);
        for slot in 2..=locals {
            code.extend([LocalGet(slot - 1), I64Const(1), I64Add, LocalSet(slot)]);
        }
        code.extend([LocalGet(locals), I64Const(i64::from(locals) + 7), I64GeU]);
        optimize(&mut body, locals as usize + 1, 1, |_| false);
        assert!(matches!(body.instructions.last(), Some(I32Const(0))));
    }

    #[test]
    fn keeps_relocated_instructions_through_control_pruning() {
        let mut body = Body::with_locals(vec![]);
        body.instructions = vec![
            I::I32Const(0),
            I::BrIf(0),
            I::I32Const(0),
            I::If(BlockType::Empty),
            I::Unreachable,
            I::End,
            I::I32Const(0),
            I::If(BlockType::Empty),
            I::I32Const(0),
            I::Drop,
            I::End,
            I::Return,
            I::I32Const(0),
            I::Drop,
            I::End,
        ];
        body.relocs.insert(8, RelocRef::Static(3));
        body.relocs.insert(12, RelocRef::FuncPtr(4));
        optimize(&mut body, 0, 0, |_| false);
        assert_eq!(body.relocs.len(), 2);
        assert!(matches!(body.relocs[&2], RelocRef::Static(3)));
        assert!(matches!(body.relocs[&6], RelocRef::FuncPtr(4)));
        assert!(matches!(body.instructions[1], I::If(BlockType::Empty)));
        assert!(
            !body
                .instructions
                .iter()
                .any(|i| matches!(i, I::BrIf(_) | I::Unreachable))
        );
    }

    #[test]
    fn drops_dead_locals_and_keeps_the_live_renumbered_slot() {
        let mut body = Body::with_locals(vec![ValType::I32, ValType::I32, ValType::I64]);
        body.instructions = vec![
            I::I32Const(6),
            I::I32Const(7),
            I::I32Mul,
            I::LocalSet(1),
            I::LocalGet(0),
            I::LocalSet(3),
            I::Block(BlockType::Empty),
            I::LocalGet(3),
            I::GlobalSet(0),
            I::End,
            I::End,
        ];
        optimize(&mut body, 4, 1, |_| false);
        compact_locals(&mut body, 1);
        assert_eq!(body.locals, [ValType::I64]);
        assert!(matches!(
            &body.instructions[..],
            [
                I::LocalGet(0),
                I::LocalSet(1),
                I::Block(_),
                I::LocalGet(1),
                I::GlobalSet(0),
                I::End,
                I::End
            ]
        ));
    }

    #[test]
    fn invalidates_many_copies_when_their_source_changes() {
        let copies = 16_000;
        let mut code = vec![(I::LocalGet(0), None), (I::LocalSet(1), None)];
        for slot in 2..=copies {
            code.extend([(I::LocalGet(1), None), (I::LocalSet(slot), None)]);
        }
        code.extend([(I::I32Const(1), None), (I::LocalSet(0), None)]);
        let first_read = code.len();
        for slot in 1..=copies {
            code.extend([(I::LocalGet(slot), None), (I::GlobalSet(0), None)]);
        }

        let (code, changed) = peepholes(code, copies as usize + 1, &|_| false);
        assert!(changed);
        assert_eq!(code.len() - first_read, 2 * copies as usize);
        for (slot, pair) in (1..=copies).zip(code[first_read..].chunks_exact(2)) {
            assert!(
                matches!(pair, [(I::LocalGet(source), None), (I::GlobalSet(0), None)] if *source == slot)
            );
        }
    }

    #[test]
    fn propagates_tee_constants_and_folds_integer_zero_comparisons() {
        let mut body = Body::with_locals(vec![ValType::I32]);
        body.instructions = vec![
            I::I32Const(3),
            I::LocalTee(0),
            I::Drop,
            I::LocalGet(0),
            I::I32Const(3),
            I::I32Eq,
            I::Return,
            I::End,
        ];
        optimize(&mut body, 1, 0, |_| false);
        assert!(matches!(
            &body.instructions[..],
            [I::I32Const(1), I::Return, I::End]
        ));

        let code = vec![
            (I::LocalGet(0), None),
            (I::I32Const(0), None),
            (I::I32Eq, None),
            (I::LocalGet(1), None),
            (I::I64Const(0), None),
            (I::I64Eq, None),
        ];
        let (code, _) = peepholes(code, 0, &|_| false);
        assert!(matches!(
            &code[..],
            [
                (I::LocalGet(0), None),
                (I::I32Eqz, None),
                (I::LocalGet(1), None),
                (I::I64Eqz, None)
            ]
        ));
    }
}

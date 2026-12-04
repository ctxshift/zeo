use super::{RelocRef, lower::Body};
use wasm_encoder::Instruction as I;

type Op = (I<'static>, Option<RelocRef>);

const MAX_PASSES: usize = 3;

pub(super) fn optimize(body: &mut Body, locals: usize, spilled: impl Fn(u32) -> bool) {
    let mut relocs = std::mem::take(&mut body.relocs);
    let mut code: Vec<_> = std::mem::take(&mut body.instructions)
        .into_iter()
        .enumerate()
        .map(|(pos, i)| (i, relocs.remove(&pos)))
        .collect();
    for _ in 0..MAX_PASSES {
        let (mut next, folded) = peepholes(code, locals, &spilled);
        let pruned = prune_control(&mut next);
        let dead_writes = drop_dead_writes(&mut next, locals, &spilled);
        code = next;
        if !(folded || pruned || dead_writes) {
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
    use super::{Body, I, RelocRef, compact_locals, optimize, peepholes};
    use wasm_encoder::{BlockType, ValType};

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
        optimize(&mut body, 0, |_| false);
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
        optimize(&mut body, 4, |_| false);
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
        optimize(&mut body, 1, |_| false);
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

//! Backward local-name liveness across structured control flow.
use crate::syntax::{Expression, ExpressionKind as E, PatternBindings, Statement as S};
use std::collections::BTreeSet;

pub(super) type Names = BTreeSet<String>;

#[derive(Clone, Default)]
pub(super) struct LoopNames {
    pub label: Option<String>,
    pub on_break: Names,
    pub on_continue: Names,
}

#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    pub project: &'a crate::project::Project,
    pub file: usize,
}

pub(super) fn boundaries(
    ctx: Context<'_>,
    body: &[S],
    after: &Names,
    loops: &[LoopNames],
) -> Vec<Names> {
    let mut result = vec![after.clone(); body.len() + 1];
    for (index, statement) in body.iter().enumerate().rev() {
        result[index] = before(ctx, statement, result[index + 1].clone(), loops);
    }
    result
}

pub(super) fn loop_header(
    ctx: Context<'_>,
    label: Option<&str>,
    condition: &Expression,
    body: &[S],
    after: &Names,
    outer: &[LoopNames],
) -> Names {
    let mut header = after.clone();
    expression_with_loops(ctx, condition, &mut header, outer);
    let mut loops = outer.to_vec();
    loops.push(LoopNames {
        label: label.map(str::to_owned),
        on_break: after.clone(),
        on_continue: Names::new(),
    });
    loop {
        loops
            .last_mut()
            .expect("loop frame pushed above")
            .on_continue
            .clone_from(&header);
        let entry = boundaries(ctx, body, &header, &loops).remove(0);
        let old = header.len();
        header.extend(entry);
        if old == header.len() {
            return header;
        }
    }
}

pub(super) fn for_header(
    ctx: Context<'_>,
    label: Option<&str>,
    var: &str,
    body: &[S],
    after: &Names,
    outer: &[LoopNames],
) -> Names {
    let mut header = after.clone();
    let mut loops = outer.to_vec();
    loops.push(LoopNames {
        label: label.map(str::to_owned),
        on_break: after.clone(),
        on_continue: Names::new(),
    });
    loop {
        loops
            .last_mut()
            .expect("loop frame pushed above")
            .on_continue
            .clone_from(&header);
        let mut entry = boundaries(ctx, body, &header, &loops).remove(0);
        entry.remove(var);
        let old = header.len();
        header.extend(entry);
        if old == header.len() {
            return header;
        }
    }
}

fn find_loop<'a>(loops: &'a [LoopNames], label: Option<&str>) -> Option<&'a LoopNames> {
    match label {
        Some(name) => loops
            .iter()
            .rev()
            .find(|l| l.label.as_deref() == Some(name)),
        None => loops.last(),
    }
}

pub(super) fn block_entry(
    ctx: Context<'_>,
    statements: &[S],
    tail: Option<&Expression>,
    after: &Names,
    loops: &[LoopNames],
) -> Names {
    let mut names = after.clone();
    if let Some(tail) = tail {
        expression_with_loops(ctx, tail, &mut names, loops);
    }
    boundaries(ctx, statements, &names, loops).remove(0)
}

fn before(ctx: Context<'_>, statement: &S, mut live: Names, loops: &[LoopNames]) -> Names {
    match statement {
        S::Local { name, value, .. } => {
            live.remove(&name.text);
            if let Some(value) = value {
                expression_with_loops(ctx, value, &mut live, loops);
            }
        }
        S::Return(_, value) => {
            live.clear();
            if let Some(value) = value {
                expression_with_loops(ctx, value, &mut live, loops);
            }
        }
        S::TailReturn(_, value) => {
            live.clear();
            expression_with_loops(ctx, value, &mut live, loops);
        }
        S::Expression(value) => {
            if let E::Assign(left, right) = &value.kind
                && matches!(left.kind, E::Name)
                && !left.token.text.contains('.')
            {
                live.remove(&left.token.text);
                expression_with_loops(ctx, right, &mut live, loops);
            } else {
                expression_with_loops(ctx, value, &mut live, loops);
            }
        }
        S::Block(body) | S::Unsafe(body) => {
            let entry = boundaries(ctx, body, &live, loops).remove(0);
            // Declarations inside the child scope cannot kill names that
            // refer to enclosing bindings in the continuation.
            live.extend(entry);
        }
        S::Defer { body, .. } => live.extend(boundaries(ctx, body, &Names::new(), &[]).remove(0)),
        S::If {
            comptime,
            condition,
            yes,
            no,
        } => {
            if *comptime
                && let Ok(Some(taken)) =
                    crate::constants::try_eval_comptime_bool(ctx.project, ctx.file, condition)
            {
                let branch = if taken { yes } else { no };
                live = boundaries(ctx, branch, &live, loops).remove(0);
            } else {
                let mut entry = boundaries(ctx, yes, &live, loops).remove(0);
                entry.extend(boundaries(ctx, no, &live, loops).remove(0));
                entry.extend(live);
                expression_with_loops(ctx, condition, &mut entry, loops);
                live = entry;
            }
        }
        S::While(label, condition, body) => {
            live = loop_header(
                ctx,
                label.as_ref().map(|t| t.text.as_str()),
                condition,
                body,
                &live,
                loops,
            );
        }
        S::For {
            label,
            var,
            start,
            end,
            body,
            ..
        } => {
            live = for_header(
                ctx,
                label.as_ref().map(|t| t.text.as_str()),
                &var.text,
                body,
                &live,
                loops,
            );
            expression(ctx, start, &mut live);
            expression(ctx, end, &mut live);
        }
        S::Break(_, label) => {
            live = find_loop(loops, label.as_ref().map(|t| t.text.as_str()))
                .map(|l| l.on_break.clone())
                .unwrap_or_default();
        }
        S::Continue(_, label) => {
            live = find_loop(loops, label.as_ref().map(|t| t.text.as_str()))
                .map(|l| l.on_continue.clone())
                .unwrap_or_default();
        }
        S::Match { value, arms, .. } => {
            let mut entry = live.clone();
            for arm in arms {
                let mut names = block_entry(ctx, &arm.body, arm.tail.as_deref(), &live, loops);
                if let Some(guard) = &arm.guard {
                    expression_with_loops(ctx, guard, &mut names, loops);
                }
                match &arm.bindings {
                    PatternBindings::Unit => {}
                    PatternBindings::Tuple(bindings) => {
                        for name in bindings {
                            names.remove(&name.text);
                        }
                    }
                    PatternBindings::Record(bindings) => {
                        for (_, name) in bindings {
                            names.remove(&name.text);
                        }
                    }
                }
                entry.extend(names);
            }
            expression_with_loops(ctx, value, &mut entry, loops);
            live = entry;
        }
    }
    live
}

pub(super) fn expression(ctx: Context<'_>, value: &Expression, names: &mut Names) {
    expression_with_loops(ctx, value, names, &[]);
}

pub(super) fn expression_with_loops(
    ctx: Context<'_>,
    value: &Expression,
    names: &mut Names,
    loops: &[LoopNames],
) {
    match &value.kind {
        E::Specialize(callee, _) => expression_with_loops(ctx, callee, names, loops),
        E::Name => {
            names.insert(value.token.text.split('.').next().unwrap().to_owned());
        }
        E::Literal | E::Void | E::Type(_) => {}
        E::Not(inner)
        | E::Unary(inner)
        | E::Deref(inner)
        | E::Try(inner)
        | E::Await(inner)
        | E::Move(inner)
        | E::Borrow { inner, .. }
        | E::Repeat(inner, _)
        | E::Field(inner, _) => expression_with_loops(ctx, inner, names, loops),
        E::Binary(left, right)
        | E::BoundCompare { left, right, .. }
        | E::Assign(left, right)
        | E::CompoundAssign(left, right)
        | E::Index(left, right) => {
            expression_with_loops(ctx, left, names, loops);
            expression_with_loops(ctx, right, names, loops);
        }
        E::Call(callee, arguments) => {
            expression_with_loops(ctx, callee, names, loops);
            for argument in arguments {
                expression_with_loops(ctx, argument, names, loops);
            }
        }
        E::Tuple(values) | E::Array(values) | E::TupleRecord(_, values) => {
            for value in values {
                expression_with_loops(ctx, value, names, loops);
            }
        }
        E::Record(_, fields) => {
            for (_, value) in fields {
                expression_with_loops(ctx, value, names, loops);
            }
        }
        E::If {
            comptime,
            condition,
            yes,
            no,
        } => {
            let after = names.clone();
            if *comptime
                && let Ok(Some(taken)) =
                    crate::constants::try_eval_comptime_bool(ctx.project, ctx.file, condition)
            {
                let branch = if taken { yes } else { no };
                names.extend(block_entry(
                    ctx,
                    &branch.statements,
                    branch.tail.as_deref(),
                    &after,
                    loops,
                ));
            } else {
                names.extend(block_entry(
                    ctx,
                    &yes.statements,
                    yes.tail.as_deref(),
                    &after,
                    loops,
                ));
                names.extend(block_entry(
                    ctx,
                    &no.statements,
                    no.tail.as_deref(),
                    &after,
                    loops,
                ));
                expression_with_loops(ctx, condition, names, loops);
            }
        }
        E::Match { value, arms } => {
            let after = names.clone();
            for arm in arms {
                let mut arm_names = block_entry(ctx, &arm.body, arm.tail.as_deref(), &after, loops);
                if let Some(guard) = &arm.guard {
                    expression_with_loops(ctx, guard, &mut arm_names, loops);
                }
                match &arm.bindings {
                    PatternBindings::Unit => {}
                    PatternBindings::Tuple(bindings) => {
                        for name in bindings {
                            arm_names.remove(&name.text);
                        }
                    }
                    PatternBindings::Record(bindings) => {
                        for (_, name) in bindings {
                            arm_names.remove(&name.text);
                        }
                    }
                }
                names.extend(arm_names);
            }
            expression_with_loops(ctx, value, names, loops);
        }
    }
}

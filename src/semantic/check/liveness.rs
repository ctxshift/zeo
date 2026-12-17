//! Backward local-name liveness across structured control flow.
use crate::constants::{Data, ScalarBinding, ScalarValue};
use crate::syntax::{Expression, ExpressionKind as E, PatternBindings, Statement as S};
use std::collections::{BTreeSet, HashMap};

pub(super) type Names = BTreeSet<String>;

#[derive(Clone, Default)]
pub(super) struct LoopNames {
    pub label: Option<String>,
    pub on_break: Names,
    pub on_continue: Names,
}

#[derive(Clone, Copy)]
pub(super) struct Context<'a> {
    project: &'a crate::project::Project,
    file: usize,
    scopes: &'a [HashMap<String, super::Binding>],
    constants: &'a HashMap<usize, Data>,
    overlay: Option<&'a dyn Fn(&str) -> ScalarBinding>,
}

pub(super) fn local_constant(
    scopes: &[HashMap<String, super::Binding>],
    constants: &HashMap<usize, Data>,
    name: &str,
) -> ScalarBinding {
    let binding = scopes.iter().rev().find_map(|scope| scope.get(name))?;
    Some(constants.get(&binding.id).cloned().map(|data| ScalarValue {
        ty: Some(binding.ty),
        data,
    }))
}

impl<'a> Context<'a> {
    pub(super) fn new(
        project: &'a crate::project::Project,
        file: usize,
        scopes: &'a [HashMap<String, super::Binding>],
        constants: &'a HashMap<usize, Data>,
    ) -> Self {
        Self {
            project,
            file,
            scopes,
            constants,
            overlay: None,
        }
    }

    fn scalar(self, name: &str) -> ScalarBinding {
        self.overlay
            .and_then(|lookup| lookup(name))
            .or_else(|| local_constant(self.scopes, self.constants, name))
    }

    fn comptime_bool(self, condition: &Expression) -> crate::syntax::Result<Option<bool>> {
        crate::constants::try_eval_comptime_bool_with(self.project, self.file, condition, &|name| {
            self.scalar(name)
        })
    }

    fn with_overlay<T>(
        self,
        lookup: impl Fn(&str) -> ScalarBinding,
        action: impl FnOnce(Context<'_>) -> T,
    ) -> T {
        let combined = |name: &str| lookup(name).or_else(|| self.scalar(name));
        action(Context {
            overlay: Some(&combined),
            ..self
        })
    }

    fn with_locals<T>(self, locals: &Locals, action: impl FnOnce(Context<'_>) -> T) -> T {
        self.with_overlay(|name| locals.get(name).cloned(), action)
    }

    fn with_shadowed<T>(
        self,
        shadowed: impl Fn(&str) -> bool,
        action: impl FnOnce(Context<'_>) -> T,
    ) -> T {
        self.with_overlay(|name| shadowed(name).then_some(None), action)
    }
}

type Locals = HashMap<String, Option<ScalarValue>>;

struct LocalPrefixes<'a> {
    locals: Locals,
    undo: Vec<Option<(&'a str, ScalarBinding)>>,
}

impl<'a> LocalPrefixes<'a> {
    fn collect(ctx: Context<'_>, body: &'a [S]) -> Self {
        let mut locals = Locals::new();
        let mut undo = Vec::with_capacity(body.len());
        for statement in body {
            let previous = if let S::Local {
                name,
                mutable,
                ty,
                value,
            } = statement
            {
                let data = if *mutable {
                    None
                } else {
                    value.as_ref().and_then(|expr| {
                        crate::constants::try_eval_local_scalar(
                            ctx.project,
                            ctx.file,
                            expr,
                            ty.as_ref(),
                            &|name| locals.get(name).cloned().or_else(|| ctx.scalar(name)),
                        )
                    })
                };
                Some((name.text.as_str(), locals.insert(name.text.clone(), data)))
            } else {
                None
            };
            undo.push(previous);
        }
        Self { locals, undo }
    }

    fn step_back(&mut self) {
        // Replay the forward pass in reverse to recover each prefix without
        // copying the whole scope at every statement.
        match self.undo.pop().expect("one undo entry per statement") {
            Some((name, Some(previous))) => {
                self.locals.insert(name.to_owned(), previous);
            }
            Some((name, None)) => {
                self.locals.remove(name);
            }
            None => {}
        }
    }
}

fn binds(pattern: &PatternBindings, name: &str) -> bool {
    match pattern {
        PatternBindings::Unit => false,
        PatternBindings::Tuple(bindings) => bindings.iter().any(|binding| binding.text == name),
        PatternBindings::Record(bindings) => {
            bindings.iter().any(|(_, binding)| binding.text == name)
        }
    }
}

pub(super) fn boundaries(
    ctx: Context<'_>,
    body: &[S],
    after: &Names,
    loops: &[LoopNames],
) -> Vec<Names> {
    boundaries_with_prefixes(ctx, body, after, loops, LocalPrefixes::collect(ctx, body))
}

fn boundaries_with_prefixes(
    ctx: Context<'_>,
    body: &[S],
    after: &Names,
    loops: &[LoopNames],
    mut prefixes: LocalPrefixes<'_>,
) -> Vec<Names> {
    let mut result = vec![after.clone(); body.len() + 1];
    for (index, statement) in body.iter().enumerate().rev() {
        prefixes.step_back();
        result[index] = ctx.with_locals(&prefixes.locals, |ctx| {
            before(ctx, statement, result[index + 1].clone(), loops)
        });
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
        let mut entry = ctx.with_shadowed(
            |name| name == var,
            |ctx| boundaries(ctx, body, &header, &loops).remove(0),
        );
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
    let prefixes = LocalPrefixes::collect(ctx, statements);
    if let Some(tail) = tail {
        ctx.with_locals(&prefixes.locals, |ctx| {
            expression_with_loops(ctx, tail, &mut names, loops);
        });
    }
    boundaries_with_prefixes(ctx, statements, &names, loops, prefixes).remove(0)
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
            if *comptime && let Ok(Some(taken)) = ctx.comptime_bool(condition) {
                let branch = if taken { yes } else { no };
                live = boundaries(ctx, branch, &live, loops).remove(0);
                expression_with_loops(ctx, condition, &mut live, loops);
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
        S::Match { value, .. } if expression_exits(ctx, value) => {
            live.clear();
            expression_with_loops(ctx, value, &mut live, loops);
        }
        S::Match { value, arms, .. } => {
            let mut entry = live.clone();
            for arm in arms {
                let mut names = ctx.with_shadowed(
                    |name| binds(&arm.bindings, name),
                    |ctx| {
                        let mut entry =
                            block_entry(ctx, &arm.body, arm.tail.as_deref(), &live, loops);
                        if let Some(guard) = &arm.guard {
                            expression_with_loops(ctx, guard, &mut entry, loops);
                        }
                        entry
                    },
                );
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

fn block_exits(ctx: Context<'_>, statements: &[S], tail: Option<&Expression>) -> bool {
    let mut prefixes = LocalPrefixes::collect(ctx, statements);
    if tail.is_some_and(|tail| ctx.with_locals(&prefixes.locals, |ctx| expression_exits(ctx, tail)))
    {
        return true;
    }
    statements.iter().rev().any(|statement| {
        prefixes.step_back();
        ctx.with_locals(&prefixes.locals, |ctx| match statement {
            S::Return(..) | S::TailReturn(..) | S::Break(..) | S::Continue(..) => true,
            S::Block(body) | S::Unsafe(body) => block_exits(ctx, body, None),
            S::Expression(value) => expression_exits(ctx, value),
            S::If {
                comptime,
                condition,
                yes,
                no,
            } => {
                if *comptime && let Ok(Some(taken)) = ctx.comptime_bool(condition) {
                    block_exits(ctx, if taken { yes } else { no }, None)
                } else {
                    block_exits(ctx, yes, None) && block_exits(ctx, no, None)
                }
            }
            S::Match { value, arms, .. } => expression_exits(ctx, value) || match_exits(ctx, arms),
            _ => false,
        })
    })
}

fn match_exits(ctx: Context<'_>, arms: &[crate::syntax::Arm]) -> bool {
    // Valid matches are exhaustive. A rejected guard can only choose another arm.
    !arms.is_empty()
        && arms.iter().all(|arm| {
            ctx.with_shadowed(
                |name| binds(&arm.bindings, name),
                |ctx| block_exits(ctx, &arm.body, arm.tail.as_deref()),
            )
        })
}

fn expression_exits(ctx: Context<'_>, expression: &Expression) -> bool {
    match &expression.kind {
        E::Assign(target, value)
            if matches!(target.kind, E::Name)
                && target.token.text == "_"
                && ctx.scalar("_").is_none() =>
        {
            expression_exits(ctx, value)
        }
        E::If {
            comptime,
            condition,
            yes,
            no,
        } => {
            if *comptime && let Ok(Some(taken)) = ctx.comptime_bool(condition) {
                let branch = if taken { yes } else { no };
                block_exits(ctx, &branch.statements, branch.tail.as_deref())
            } else {
                block_exits(ctx, &yes.statements, yes.tail.as_deref())
                    && block_exits(ctx, &no.statements, no.tail.as_deref())
            }
        }
        E::Match { value, arms } => expression_exits(ctx, value) || match_exits(ctx, arms),
        E::Call(callee, arguments) => {
            expression_exits(ctx, callee)
                || arguments
                    .iter()
                    .any(|argument| expression_exits(ctx, argument))
        }
        _ => false,
    }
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
            if !expression_exits(ctx, callee) {
                for argument in arguments {
                    expression_with_loops(ctx, argument, names, loops);
                    if expression_exits(ctx, argument) {
                        break;
                    }
                }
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
            if *comptime && let Ok(Some(taken)) = ctx.comptime_bool(condition) {
                let branch = if taken { yes } else { no };
                names.extend(block_entry(
                    ctx,
                    &branch.statements,
                    branch.tail.as_deref(),
                    &after,
                    loops,
                ));
                expression_with_loops(ctx, condition, names, loops);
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
        E::Match { value, .. } if expression_exits(ctx, value) => {
            expression_with_loops(ctx, value, names, loops);
        }
        E::Match { value, arms } => {
            let after = names.clone();
            for arm in arms {
                let mut arm_names = ctx.with_shadowed(
                    |name| binds(&arm.bindings, name),
                    |ctx| {
                        let mut entry =
                            block_entry(ctx, &arm.body, arm.tail.as_deref(), &after, loops);
                        if let Some(guard) = &arm.guard {
                            expression_with_loops(ctx, guard, &mut entry, loops);
                        }
                        entry
                    },
                );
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

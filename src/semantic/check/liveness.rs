//! Backward local-name liveness across structured control flow.
use crate::syntax::{Expression, ExpressionKind as E, PatternBindings, Statement as S};
use std::collections::BTreeSet;

pub(super) type Names = BTreeSet<String>;

#[derive(Clone, Default)]
pub(super) struct LoopNames {
    pub on_break: Names,
    pub on_continue: Names,
}

pub(super) fn boundaries(body: &[S], after: &Names, frame: &LoopNames) -> Vec<Names> {
    let mut result = vec![after.clone(); body.len() + 1];
    for (index, statement) in body.iter().enumerate().rev() {
        result[index] = before(statement, result[index + 1].clone(), frame);
    }
    result
}

pub(super) fn loop_header(condition: &Expression, body: &[S], after: &Names) -> Names {
    let mut header = after.clone();
    expression(condition, &mut header);
    loop {
        let frame = LoopNames {
            on_break: after.clone(),
            on_continue: header.clone(),
        };
        let entry = boundaries(body, &header, &frame).remove(0);
        let old = header.len();
        header.extend(entry);
        if old == header.len() {
            return header;
        }
    }
}

fn before(statement: &S, mut live: Names, frame: &LoopNames) -> Names {
    match statement {
        S::Local { name, value, .. } => {
            live.remove(&name.text);
            if let Some(value) = value {
                expression(value, &mut live);
            }
        }
        S::Return(_, value) => {
            live.clear();
            if let Some(value) = value {
                expression(value, &mut live);
            }
        }
        S::TailReturn(_, value) => {
            live.clear();
            expression(value, &mut live);
        }
        S::Expression(value) => {
            if let E::Assign(left, right) = &value.kind
                && matches!(left.kind, E::Name)
            {
                live.remove(&left.token.text);
                expression(right, &mut live);
            } else {
                expression(value, &mut live);
            }
        }
        S::Block(body) | S::Unsafe(body) => {
            let entry = boundaries(body, &live, frame).remove(0);
            // Declarations inside the child scope cannot kill names that
            // refer to enclosing bindings in the continuation.
            live.extend(entry);
        }
        S::Defer { body, .. } => {
            live.extend(boundaries(body, &Names::new(), &LoopNames::default()).remove(0))
        }
        S::If(condition, yes, no) => {
            let mut entry = boundaries(yes, &live, frame).remove(0);
            entry.extend(boundaries(no, &live, frame).remove(0));
            entry.extend(live);
            expression(condition, &mut entry);
            live = entry;
        }
        S::While(condition, body) => live = loop_header(condition, body, &live),
        S::Break(_) => live = frame.on_break.clone(),
        S::Continue(_) => live = frame.on_continue.clone(),
        S::Match(value, arms) => {
            let mut entry = live.clone();
            for arm in arms {
                let mut names = boundaries(&arm.body, &live, frame).remove(0);
                if let Some(guard) = &arm.guard {
                    expression(guard, &mut names);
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
            expression(value, &mut entry);
            live = entry;
        }
    }
    live
}

pub(super) fn expression(value: &Expression, names: &mut Names) {
    match &value.kind {
        E::Specialize(callee, _) => expression(callee, names),
        E::Name => {
            names.insert(value.token.text.split('.').next().unwrap().to_owned());
        }
        E::Literal | E::Void => {}
        E::Not(inner)
        | E::Unary(inner)
        | E::Deref(inner)
        | E::Try(inner)
        | E::Await(inner)
        | E::Move(inner)
        | E::Borrow { inner, .. }
        | E::Repeat(inner, _)
        | E::Field(inner, _) => expression(inner, names),
        E::Binary(left, right) | E::Assign(left, right) | E::Index(left, right) => {
            expression(left, names);
            expression(right, names);
        }
        E::Call(callee, arguments) => {
            expression(callee, names);
            for argument in arguments {
                expression(argument, names);
            }
        }
        E::Tuple(values) | E::Array(values) => {
            for value in values {
                expression(value, names);
            }
        }
        E::Record(_, fields) => {
            for (_, value) in fields {
                expression(value, names);
            }
        }
    }
}

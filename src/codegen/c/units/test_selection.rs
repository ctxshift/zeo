use super::{E, Expression, Program, ReturnMode, S, Type};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn equivalent_test_selection(
    full: &Program,
    full_names: &[String],
    selected: &Program,
    selected_names: &[&str],
) -> bool {
    let full_types = super::compute_c_type_digests(&full.types);
    let selected_types = super::compute_c_type_digests(&selected.types);
    let selected_cases: Vec<_> = selected
        .main
        .into_iter()
        .chain(selected.test_cases.iter().copied())
        .collect();
    if full.test_cases.len() != full_names.len() || selected_cases.len() != selected_names.len() {
        return false;
    }
    let mut signatures = BTreeMap::new();
    for (name, &case) in full_names.iter().zip(&full.test_cases) {
        let Some(signature) = case_signature(full, case, &full_types) else {
            // An omitted test can affect global codegen or the link even when it
            // never runs. Limit sharing to closed scalar and Result operations.
            return false;
        };
        signatures.insert(name.as_str(), signature);
    }
    selected_names
        .iter()
        .zip(selected_cases)
        .all(|(name, case)| {
            case_signature(selected, case, &selected_types)
                .as_ref()
                .is_some_and(|signature| signatures.get(name) == Some(signature))
        })
}

fn case_signature(
    program: &Program,
    case: usize,
    types: &std::collections::HashMap<crate::aggregate::Key, String>,
) -> Option<String> {
    if program
        .types
        .result_parts(program.functions.get(case)?.result)
        != Some((Type::Void, Type::I32))
    {
        return None;
    }
    let mut pending = vec![case];
    let mut seen = BTreeSet::new();
    let mut callees = BTreeMap::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let function = program.functions.get(id)?;
        if function.boundary.is_some()
            || function.task.is_some()
            || function.specialization
            || !scalar(program, function.result)
            || function
                .parameters
                .iter()
                .any(|(_, ty)| !scalar(program, *ty))
            || !statements(program, &function.body, &mut pending)
        {
            return None;
        }
        if id != case {
            callees.insert(
                function.symbol.as_str(),
                (
                    super::hash_fn_signature(types, function, false, false, false),
                    super::hash_checked_body(program, types, &function.body),
                ),
            );
        }
    }
    let case = &program.functions[case];
    crate::codec::digest(&(
        super::hash_checked_body(program, types, &case.body),
        callees,
    ))
    .ok()
}

fn scalar(program: &Program, ty: Type) -> bool {
    matches!(ty, Type::Bool | Type::Void | Type::Integer(_))
        || program.types.result_parts(ty) == Some((Type::Void, Type::I32))
        || matches!(ty, Type::Aggregate(key)
            if matches!(program.types.get(key), crate::aggregate::Shape::Tuple(fields)
                if fields.as_slice() == [Type::I32]))
}

fn statements(program: &Program, body: &[S], pending: &mut Vec<usize>) -> bool {
    body.iter().all(|statement| match statement {
        S::Return {
            value,
            cleanup,
            mode: ReturnMode::Ordinary,
        } => {
            cleanup.normal.is_empty()
                && cleanup.error.is_empty()
                && value
                    .as_ref()
                    .is_none_or(|value| expression(program, value, pending))
        }
        S::If(condition, yes, no) => {
            expression(program, condition, pending)
                && statements(program, yes, pending)
                && statements(program, no, pending)
        }
        S::Block(body) | S::Unsafe(body) => statements(program, body, pending),
        S::VerificationBarrier(..) => true,
        S::Local(_, value) | S::Expression(value) => expression(program, value, pending),
        _ => false,
    })
}

fn expression(program: &Program, value: &Expression, pending: &mut Vec<usize>) -> bool {
    scalar(program, value.ty)
        && match &value.kind {
            E::Bool(_) | E::Integer(_) | E::Void | E::Local(_) => true,
            E::Not(inner) | E::Unary(_, inner) | E::Discard(inner) => {
                expression(program, inner, pending)
            }
            E::Binary(_, left, right) => {
                expression(program, left, pending) && expression(program, right, pending)
            }
            E::Variant(_, payload) => payload
                .as_deref()
                .is_none_or(|inner| expression(program, inner, pending)),
            E::Aggregate(fields) => fields
                .iter()
                .all(|(_, value)| expression(program, value, pending)),
            E::Try(inner, ty, cleanup, _) => {
                scalar(program, *ty) && cleanup.is_empty() && expression(program, inner, pending)
            }
            E::Call(id, args) => {
                pending.push(*id);
                args.iter().all(|arg| expression(program, arg, pending))
            }
            _ => false,
        }
}

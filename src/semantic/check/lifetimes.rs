//! Signature-only relationships; lifetime names never enter machine-code types.
use crate::aggregate::Types;
use crate::project::Project;
use crate::syntax::{Diagnostic, Function, Result, TypeKind};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub(super) enum LifetimeUse<'a> {
    Elided,
    Named(&'a crate::syntax::Token),
}

impl LifetimeUse<'_> {
    fn name(&self) -> Option<&str> {
        match self {
            Self::Elided => None,
            Self::Named(token) => Some(&token.text),
        }
    }
}

pub(super) fn lifetime<'a>(
    project: &Project,
    file: usize,
    types: &mut Types,
    ty: &'a crate::syntax::TypeExpr,
) -> Result<Option<LifetimeUse<'a>>> {
    if ty.token.text.starts_with('\'') {
        return Ok(Some(LifetimeUse::Named(&ty.token)));
    }
    if matches!(ty.kind, TypeKind::Name)
        && (matches!(ty.token.text.as_str(), "true" | "false")
            || ty
                .token
                .text
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_digit() || *b == b'-'))
    {
        return Ok(None);
    }
    if (ty.token.text == "Closure" || crate::tasks::Kind::parse(&ty.token.text).is_some())
        && Types::builtin_generic(project, file, &ty.token.text)
    {
        let resolved = types.resolve(project, file, ty)?;
        if !types.carries_borrow(resolved) {
            return Ok(None);
        }
        if let TypeKind::Applied(arguments) = &ty.kind {
            return Ok(Some(
                arguments
                    .first()
                    .filter(|arg| arg.token.text.starts_with('\''))
                    .map_or(LifetimeUse::Elided, |arg| LifetimeUse::Named(&arg.token)),
            ));
        }
    }
    if matches!(
        ty.token.text.as_str(),
        "View" | "ViewMut" | "OwnedView" | "CancelToken" | "SmallCString"
    ) && Types::builtin_generic(project, file, &ty.token.text)
    {
        return Ok(Some(if let TypeKind::Applied(arguments) = &ty.kind {
            arguments
                .first()
                .filter(|a| a.token.text.starts_with('\''))
                .map_or(LifetimeUse::Elided, |a| LifetimeUse::Named(&a.token))
        } else {
            LifetimeUse::Elided
        }));
    }
    if crate::memory::objects::Kind::parse(&ty.token.text)
        .is_some_and(super::super::memory::objects::Kind::owns)
    {
        return Ok(Some(if let TypeKind::Applied(arguments) = &ty.kind {
            arguments
                .first()
                .filter(|argument| argument.token.text.starts_with('\''))
                .map_or(LifetimeUse::Elided, |argument| {
                    LifetimeUse::Named(&argument.token)
                })
        } else {
            LifetimeUse::Elided
        }));
    }
    if let TypeKind::Reference { lifetime, .. } = &ty.kind {
        return Ok(Some(
            lifetime
                .as_ref()
                .map_or(LifetimeUse::Elided, LifetimeUse::Named),
        ));
    }
    if matches!(ty.token.text.as_str(), "Slice" | "SliceMut")
        && Types::builtin_generic(project, file, &ty.token.text)
    {
        let (outer, element) = if let TypeKind::Applied(arguments) = &ty.kind {
            if let Some(first) = arguments.first()
                && first.token.text.starts_with('\'')
            {
                (LifetimeUse::Named(&first.token), arguments.get(1))
            } else {
                (LifetimeUse::Elided, arguments.first())
            }
        } else {
            (LifetimeUse::Elided, None)
        };
        if let Some(element) = element
            && let Some(found) = lifetime(project, file, types, element)?
            && found.name() != outer.name()
        {
            return Err(Diagnostic::new(
                ty.token.offset,
                "compound memory values currently require one common lifetime",
            ));
        }
        return Ok(Some(outer));
    }
    if crate::memory::Kind::parse(&ty.token.text).is_some_and(super::super::memory::Kind::borrows)
        && Types::builtin_generic(project, file, &ty.token.text)
    {
        return Ok(Some(if let TypeKind::Applied(arguments) = &ty.kind {
            arguments.first().map_or(LifetimeUse::Elided, |argument| {
                LifetimeUse::Named(&argument.token)
            })
        } else {
            LifetimeUse::Elided
        }));
    }
    let children: Vec<_> = match &ty.kind {
        TypeKind::Applied(arguments) | TypeKind::Tuple(arguments) => arguments.iter().collect(),
        TypeKind::Array(element, _) => vec![element.as_ref()],
        _ => Vec::new(),
    };
    let mut result: Option<LifetimeUse<'_>> = None;
    for child in children {
        if let Some(found) = lifetime(project, file, types, child)? {
            if let Some(previous) = result
                && previous.name() != found.name()
            {
                return Err(Diagnostic::new(
                    ty.token.offset,
                    "compound memory values currently require one common lifetime",
                ));
            }
            result = Some(found);
        }
    }
    if result.is_none() {
        let resolved = types.resolve(project, file, ty)?;
        if types.carries_borrow(resolved) {
            result = Some(LifetimeUse::Elided);
        }
    }
    Ok(result)
}

#[derive(Clone, serde::Serialize)]
pub(super) struct Contract {
    pub names: BTreeSet<String>,
    pub return_sources: BTreeSet<usize>,
    pub named_sources: BTreeMap<String, BTreeSet<usize>>,
}

impl Contract {
    pub fn validate_local(
        &self,
        project: &Project,
        file: usize,
        types: &mut Types,
        ty: &crate::syntax::TypeExpr,
    ) -> Result<()> {
        if let Some(LifetimeUse::Named(name)) = lifetime(project, file, types, ty)?
            && name.text != "'static"
            && !self.names.contains(&name.text)
        {
            return Err(Diagnostic::new(name.offset, "undeclared local lifetime"));
        }
        Ok(())
    }

    pub fn check(
        project: &Project,
        file: usize,
        types: &mut Types,
        function: &Function,
    ) -> Result<Self> {
        let mut names = BTreeSet::new();
        for name in &function.lifetimes {
            if name.text == "'static" {
                return Err(Diagnostic::new(
                    name.offset,
                    "'static is a built-in lifetime",
                ));
            }
            if !names.insert(name.text.clone()) {
                return Err(Diagnostic::new(name.offset, "duplicate lifetime parameter"));
            }
        }
        let mut relations = BTreeSet::new();
        for (longer, shorter) in &function.outlives {
            for name in [longer, shorter] {
                if !names.contains(&name.text) {
                    return Err(Diagnostic::new(
                        name.offset,
                        "undeclared lifetime in outlives relationship",
                    ));
                }
            }
            relations.insert((longer.text.clone(), shorter.text.clone()));
        }
        let mut inputs = Vec::new();
        for (index, (_, ty)) in function.parameters.iter().enumerate() {
            if let Some(lifetime) = lifetime(project, file, types, ty)? {
                let name = if let LifetimeUse::Named(name) = lifetime {
                    if name.text == "'static" {
                        return Err(Diagnostic::new(
                            name.offset,
                            "static parameter lifetimes are not supported yet",
                        ));
                    }
                    if !names.contains(&name.text) {
                        return Err(Diagnostic::new(
                            name.offset,
                            "undeclared parameter lifetime",
                        ));
                    }
                    name.text.clone()
                } else {
                    format!("#input{index}")
                };
                inputs.push((index, name));
            }
        }
        let mut return_sources = BTreeSet::new();
        let sources_for = |output: &str| {
            let mut reaches = BTreeSet::from([output.to_owned()]);
            let mut pending = vec![output.to_owned()];
            while let Some(shorter) = pending.pop() {
                for (longer, target) in &relations {
                    if target == &shorter && reaches.insert(longer.clone()) {
                        pending.push(longer.clone());
                    }
                }
            }
            inputs
                .iter()
                .filter(|(_, name)| reaches.contains(name))
                .map(|(index, _)| *index)
                .collect::<BTreeSet<_>>()
        };
        let mut named_sources: BTreeMap<String, BTreeSet<usize>> = names
            .iter()
            .map(|name| (name.clone(), sources_for(name)))
            .collect();
        named_sources.insert("'static".into(), BTreeSet::new());
        if let Some(lifetime) = lifetime(project, file, types, &function.result)? {
            let output = if let LifetimeUse::Named(name) = lifetime {
                if name.text == "'static" {
                    return Ok(Self {
                        names,
                        return_sources,
                        named_sources,
                    });
                }
                if !names.contains(&name.text) {
                    return Err(Diagnostic::new(name.offset, "undeclared return lifetime"));
                }
                name.text.clone()
            } else {
                let distinct: BTreeSet<_> = inputs.iter().map(|(_, name)| name).collect();
                if distinct.len() != 1 {
                    return Err(Diagnostic::new(
                        function.result.token.offset,
                        "ambiguous returned borrow: declare a named lifetime relationship",
                    ));
                }
                (*distinct.first().unwrap()).clone()
            };
            return_sources = sources_for(&output);
            if return_sources.is_empty() {
                return Err(Diagnostic::new(
                    function.result.token.offset,
                    "returned borrow has no input lifetime that outlives it",
                ));
            }
        }
        Ok(Self {
            names,
            return_sources,
            named_sources,
        })
    }
}

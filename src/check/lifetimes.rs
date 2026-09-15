//! Signature-only relationships; lifetime names never enter machine-code types.
use crate::syntax::{Diagnostic, Function, Result, TypeKind};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(super) struct Contract {
    pub names: BTreeSet<String>,
    pub return_sources: BTreeSet<usize>,
    pub named_sources: BTreeMap<String, BTreeSet<usize>>,
}

impl Contract {
    pub fn validate_local(&self, ty: &crate::syntax::TypeExpr) -> Result<()> {
        if let TypeKind::Reference {
            lifetime: Some(name),
            ..
        } = &ty.kind
            && !self.names.contains(&name.text)
        {
            return Err(Diagnostic::new(name.offset, "undeclared local lifetime"));
        }
        Ok(())
    }

    pub fn check(function: &Function) -> Result<Self> {
        let mut names = BTreeSet::new();
        for name in &function.lifetimes {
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
            if let TypeKind::Reference { lifetime, .. } = &ty.kind {
                let name = if let Some(name) = lifetime {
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
        let named_sources = names
            .iter()
            .map(|name| (name.clone(), sources_for(name)))
            .collect();
        if let TypeKind::Reference { lifetime, .. } = &function.result.kind {
            let output = if let Some(name) = lifetime {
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

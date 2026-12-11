use super::{
    positions,
    workspace::{ProjectAnalysis, Workspace},
};
use crate::analysis::{Analysis, Location, Symbol, SymbolKind};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

impl Workspace {
    pub(super) fn rename(
        &self,
        analyses: &[ProjectAnalysis],
        analysis: &Analysis,
        symbol: &Symbol,
        method: &str,
        params: &Value,
        position: (&Path, usize),
    ) -> Result<Value, (i32, &'static str)> {
        let (path, offset) = position;
        let failure = (
            -32602,
            "rename requires complete, unambiguous, editable source references",
        );
        if !symbol.editable
            || symbol.name == "main"
            || analyses
                .iter()
                .any(|project| !project.analysis.is_complete())
        {
            return Err(failure);
        }
        let definition = analysis.document(&symbol.location.path).ok_or(failure)?;
        let (unit, _) = crate::syntax::parse_recover(&definition.text);
        if unit
            .interfaces
            .iter()
            .map(|item| (&item.methods, &item.types, &item.constants))
            .chain(
                unit.implementations
                    .iter()
                    .map(|item| (&item.methods, &item.types, &item.constants)),
            )
            .any(|(methods, types, constants)| {
                methods
                    .iter()
                    .any(|item| item.name.offset == symbol.location.byte_start)
                    || types
                        .iter()
                        .any(|item| item.name.offset == symbol.location.byte_start)
                    || constants
                        .iter()
                        .any(|item| item.name.offset == symbol.location.byte_start)
            })
        {
            return Err((
                -32602,
                "rename of associated contracts requires a complete implementation relationship index",
            ));
        }
        if symbol.kind == SymbolKind::Module
            && unit.imports.iter().any(|import| {
                import.alias.offset == symbol.location.byte_start
                    && import.alias.offset < import.path.end
            })
        {
            return Err((-32602, "add an explicit import alias before renaming it"));
        }
        if symbol.kind != SymbolKind::Variable && symbol.kind != SymbolKind::Module {
            self.rename_coverage(analyses, &symbol.name)?;
        }
        let mut occurrences = BTreeSet::from([symbol.location.clone()]);
        for ProjectAnalysis {
            analysis: other, ..
        } in analyses
        {
            for reference in other
                .references()
                .iter()
                .filter(|r| r.definition == symbol.location)
            {
                if reference.generated
                    || other
                        .symbols_at(&reference.location.path, reference.location.byte_start)
                        .len()
                        != 1
                {
                    return Err(failure);
                }
                occurrences.insert(reference.location.clone());
            }
            // A lexical occurrence absent from the semantic index may be a use
            // in a compiler construct whose source mapping is not yet available.
            for (path, document) in other.documents() {
                if document.version.is_none()
                    && std::fs::read_to_string(path).ok().as_deref() != Some(document.text.as_str())
                {
                    return Err((-32801, "source changed since analysis"));
                }
                for token in crate::syntax::lex(&document.text)
                    .map_err(|_| failure)?
                    .into_iter()
                    .filter(|token| token.text == symbol.name)
                {
                    if other.symbols_at(path, token.offset).is_empty() {
                        return Err(failure);
                    }
                }
            }
        }
        for location in &occurrences {
            let owner = analyses
                .iter()
                .map(|project| &project.analysis)
                .find(|analysis| analysis.document(&location.path).is_some())
                .ok_or(failure)?;
            let document = owner.document(&location.path).ok_or(failure)?;
            if !owner.is_editable(&location.path)
                || document.text.get(location.byte_start..location.byte_end)
                    != Some(symbol.name.as_str())
            {
                return Err(failure);
            }
            if let Ok(metadata) = std::fs::metadata(&location.path)
                && metadata.permissions().readonly()
            {
                return Err(failure);
            }
            if document.version.is_none()
                && std::fs::read_to_string(&location.path).ok().as_deref()
                    != Some(document.text.as_str())
            {
                return Err((-32801, "source changed since analysis"));
            }
        }
        if method == "textDocument/prepareRename" {
            let document = analysis.document(path).ok_or(failure)?;
            let token = crate::syntax::lex(&document.text)
                .map_err(|_| failure)?
                .into_iter()
                .find(|token| token.offset <= offset && offset < token.end)
                .ok_or(failure)?;
            return Ok(
                json!({"range":positions::range(&document.text,token.offset,token.end),"placeholder":symbol.name}),
            );
        }
        let name = params["newName"]
            .as_str()
            .ok_or((-32602, "newName is required"))?;
        if name == symbol.name {
            return Ok(json!({"documentChanges":[]}));
        }
        if !crate::syntax::is_identifier(name) {
            return Err((-32602, "newName must be a Zeo identifier"));
        }
        if matches!(
            symbol.kind,
            SymbolKind::Record | SymbolKind::Enumeration | SymbolKind::Type
        ) && crate::check::Type::parse(
            &crate::syntax::Token {
                text: name.into(),
                offset: 0,
                end: name.len(),
            },
            64,
        )
        .is_ok()
        {
            return Err((-32602, "newName collides with a built-in type"));
        }
        if analyses.iter().map(|project| &project.analysis).any(|a| {
            a.symbols().iter().any(|s| s.name == name)
                || a.documents().any(|(_, document)| {
                    crate::syntax::lex(&document.text)
                        .is_ok_and(|tokens| tokens.iter().any(|token| token.text == name))
                })
        }) {
            return Err((-32602, "newName collides with an existing symbol"));
        }
        self.versioned_edit(analyses, &occurrences, name)
    }

    pub(super) fn versioned_edit(
        &self,
        analyses: &[ProjectAnalysis],
        occurrences: &BTreeSet<Location>,
        replacement: &str,
    ) -> Result<Value, (i32, &'static str)> {
        let mut changes = std::collections::BTreeMap::<String, Value>::new();
        for location in occurrences {
            let analysis = analyses
                .iter()
                .map(|project| &project.analysis)
                .find(|analysis| analysis.document(&location.path).is_some())
                .ok_or((-32602, "source unavailable"))?;
            let document = analysis.document(&location.path).unwrap();
            let uri = self
                .document_uri(&location.path, analysis)
                .ok_or((-32602, "source URI unavailable"))?;
            let change = changes.entry(uri.clone()).or_insert_with(
                || json!({"textDocument":{"uri":uri,"version":document.version},"edits":[]}),
            );
            change["edits"].as_array_mut().unwrap().push(json!({"range":positions::range(&document.text,location.byte_start,location.byte_end),"newText":replacement}));
        }
        Ok(json!({"documentChanges":changes.into_values().collect::<Vec<_>>()}))
    }

    fn rename_coverage(
        &self,
        analyses: &[ProjectAnalysis],
        name: &str,
    ) -> Result<(), (i32, &'static str)> {
        let failure = (
            -32602,
            "open all affected project files before renaming this symbol",
        );
        let mut directories: Vec<_> = if self.roots.is_empty() {
            self.buffers
                .iter()
                .filter(|(uri, _)| positions::path(uri).is_some())
                .filter_map(|(_, buffer)| buffer.path.parent().map(Path::to_owned))
                .collect()
        } else {
            self.roots.iter().cloned().collect()
        };
        let mut visited = BTreeSet::new();
        let mut entries = 0;
        while let Some(directory) = directories.pop() {
            if !visited.insert(directory.clone()) {
                continue;
            }
            let Ok(files) = std::fs::read_dir(directory) else {
                return Err(failure);
            };
            for entry in files {
                entries += 1;
                if entries > 10_000 {
                    return Err(failure);
                }
                let entry = entry.map_err(|_| failure)?;
                let path = entry.path();
                let kind = entry.file_type().map_err(|_| failure)?;
                if matches!(
                    entry.file_name().to_str(),
                    Some(
                        ".git"
                            | ".bees"
                            | ".zeo-cache"
                            | ".zeo-packages"
                            | "target"
                            | "node_modules"
                    )
                ) {
                    continue;
                }
                if kind.is_symlink() {
                    return Err(failure);
                }
                if kind.is_dir() {
                    directories.push(path);
                    continue;
                }
                if path.extension().is_none_or(|extension| extension != "zeo")
                    || analyses
                        .iter()
                        .any(|project| project.analysis.document(&path).is_some())
                {
                    continue;
                }
                let text = std::fs::read_to_string(path).map_err(|_| failure)?;
                if crate::syntax::lex(&text)
                    .map_err(|_| failure)?
                    .iter()
                    .any(|token| token.text == name)
                {
                    return Err(failure);
                }
            }
        }
        Ok(())
    }
}

use super::{positions, workspace::Workspace};
use crate::analysis::{Analysis, Location, SymbolKind};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub(super) const TOKEN_TYPES: [&str; 8] = [
    "namespace",
    "type",
    "struct",
    "enum",
    "interface",
    "function",
    "variable",
    "property",
];

fn token_kind(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Module => 0,
        SymbolKind::Schema | SymbolKind::Type => 1,
        SymbolKind::Record => 2,
        SymbolKind::Enumeration => 3,
        SymbolKind::Interface => 4,
        SymbolKind::Function => 5,
        SymbolKind::Variable | SymbolKind::Static => 6,
        SymbolKind::Field => 7,
    }
}

impl Workspace {
    pub(super) fn semantic_tokens(&self, analysis: &Analysis, path: &Path) -> Value {
        let Some(document) = analysis.document(path) else {
            return json!({"data":[]});
        };
        let mut tokens = BTreeMap::<(usize, usize), Option<(u32, u32)>>::new();
        let mut add = |location: &Location, kind, modifiers| {
            if !analysis
                .document(&location.path)
                .is_some_and(|other| std::ptr::eq(document, other))
                || location.byte_start >= location.byte_end
                || document
                    .text
                    .get(location.byte_start..location.byte_end)
                    .is_none_or(|text| !crate::syntax::is_identifier(text))
            {
                return;
            }
            tokens
                .entry((location.byte_start, location.byte_end))
                .and_modify(|existing| {
                    if let Some((previous, flags)) = existing {
                        if *previous == kind {
                            *flags |= modifiers;
                        } else {
                            *existing = None;
                        }
                    }
                })
                .or_insert(Some((kind, modifiers)));
        };
        for symbol in analysis.symbols().iter().filter(|symbol| symbol.editable) {
            add(
                &symbol.location,
                token_kind(symbol.kind),
                1 | if symbol.generated { 2 } else { 0 },
            );
        }
        let symbols: BTreeMap<_, _> = analysis
            .symbols()
            .iter()
            .map(|symbol| (&symbol.location, symbol))
            .collect();
        for reference in analysis.references() {
            if let Some(symbol) = symbols.get(&reference.definition) {
                add(
                    &reference.location,
                    if reference.generated {
                        7
                    } else {
                        token_kind(symbol.kind)
                    },
                    if reference.generated || symbol.generated {
                        2
                    } else {
                        0
                    },
                );
            }
        }
        let mut data = Vec::new();
        let mut previous_line = 0;
        let mut previous_character = 0;
        for ((start, end), classification) in tokens {
            let Some((kind, modifiers)) = classification else {
                continue;
            };
            let position = positions::position(&document.text, start);
            let line = position["line"].as_u64().unwrap();
            let character = position["character"].as_u64().unwrap();
            data.extend([
                line - previous_line,
                if line == previous_line {
                    character - previous_character
                } else {
                    character
                },
                document.text[start..end].encode_utf16().count() as u64,
                u64::from(kind),
                u64::from(modifiers),
            ]);
            previous_line = line;
            previous_character = character;
        }
        json!({"data":data})
    }

    pub(super) fn code_actions(
        &self,
        analysis: &Analysis,
        uri: &str,
        params: &Value,
    ) -> Result<Value, (i32, &'static str)> {
        if let Some(only) = params["context"]["only"].as_array()
            && !only.iter().any(|kind| kind == "quickfix" || kind == "")
        {
            return Ok(json!([]));
        }
        let mut actions = Vec::new();
        for report in &analysis.diagnostics.diagnostics {
            let Some(primary) = &report.primary else {
                continue;
            };
            let path = Path::new(&primary.path);
            if self.document_uri(path, analysis).as_deref() != Some(uri) {
                continue;
            }
            let Some(document) = analysis.document(path) else {
                continue;
            };
            let start = positions::offset(&document.text, &params["range"]["start"])
                .ok_or((-32602, "invalid code action range"))?;
            let end = positions::offset(&document.text, &params["range"]["end"])
                .ok_or((-32602, "invalid code action range"))?;
            if start > end {
                return Err((-32602, "invalid code action range"));
            }
            if primary.byte_start > end || primary.byte_end < start {
                continue;
            }
            for suggestion in &report.suggestions {
                let path = Path::new(&suggestion.path);
                let Some(document) = analysis.document(path) else {
                    continue;
                };
                if !analysis.is_editable(path)
                    || document
                        .text
                        .get(suggestion.byte_start..suggestion.byte_end)
                        .is_none()
                {
                    continue;
                }
                if std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly()) {
                    continue;
                }
                if document.version.is_none()
                    && std::fs::read_to_string(path).ok().as_deref() != Some(document.text.as_str())
                {
                    continue;
                }
                let Some(uri) = self.document_uri(path, analysis) else {
                    continue;
                };
                let machine = suggestion.applicability == "machine-applicable";
                let action = json!({"title":if machine {suggestion.message.clone()} else {format!("Review: {}",suggestion.message)},"kind":"quickfix","isPreferred":machine,"data":{"applicability":suggestion.applicability},"edit":{"documentChanges":[{"textDocument":{"uri":uri,"version":document.version},"edits":[{"range":positions::range(&document.text,suggestion.byte_start,suggestion.byte_end),"newText":suggestion.replacement}]}]}});
                if !actions.contains(&action) {
                    actions.push(action);
                }
            }
        }
        Ok(json!(actions))
    }
}

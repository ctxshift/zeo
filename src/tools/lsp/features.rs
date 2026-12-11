use super::{
    positions,
    workspace::{ProjectAnalysis, Workspace},
};
use crate::analysis::{Analysis, Location, SymbolKind};
use serde_json::{Value, json};

fn kind(kind: SymbolKind) -> u32 {
    match kind {
        SymbolKind::Function => 12,
        SymbolKind::Record => 23,
        SymbolKind::Enumeration => 10,
        SymbolKind::Interface => 11,
        SymbolKind::Static | SymbolKind::Variable => 13,
        SymbolKind::Field => 8,
        SymbolKind::Module => 2,
        SymbolKind::Schema | SymbolKind::Type => 26,
    }
}

impl Workspace {
    pub(super) fn location(&self, analysis: &Analysis, location: &Location) -> Option<Value> {
        let external = analysis.document(&location.path).is_none();
        let text = if let Some(document) = analysis.document(&location.path) {
            document.text.clone()
        } else {
            std::fs::read_to_string(&location.path).ok()?
        };
        let uri = if external {
            positions::uri(&location.path)?
        } else {
            self.document_uri(&location.path, analysis)?
        };
        Some(
            json!({"uri":uri,"range":positions::range(&text,location.byte_start,location.byte_end)}),
        )
    }

    pub(super) fn feature(
        &self,
        analyses: &[ProjectAnalysis],
        method: &str,
        params: &Value,
    ) -> Result<Value, (i32, &'static str)> {
        if matches!(method, "workspace/symbol" | "textDocument/documentSymbol") {
            let uri = params["textDocument"]["uri"].as_str();
            let query = params["query"].as_str().unwrap_or("").to_lowercase();
            let mut result = Vec::new();
            for ProjectAnalysis { analysis, .. } in analyses {
                for symbol in analysis.symbols() {
                    if !symbol.editable || !symbol.name.to_lowercase().contains(&query) {
                        continue;
                    }
                    let Some(location) = self.location(analysis, &symbol.location) else {
                        continue;
                    };
                    if uri.is_some_and(|uri| location["uri"] != uri) {
                        continue;
                    }
                    let item =
                        json!({"name":symbol.name,"kind":kind(symbol.kind),"location":location});
                    if !result.contains(&item) {
                        result.push(item);
                    }
                }
            }
            return Ok(json!(result));
        }
        if !matches!(
            method,
            "textDocument/hover"
                | "textDocument/definition"
                | "textDocument/references"
                | "textDocument/rename"
                | "textDocument/prepareRename"
                | "textDocument/codeAction"
                | "textDocument/semanticTokens/full"
                | "textDocument/signatureHelp"
        ) {
            return Err((-32601, "method not supported"));
        }
        let uri = params["textDocument"]["uri"]
            .as_str()
            .ok_or((-32602, "document URI is required"))?;
        let path = self
            .buffers
            .get(uri)
            .map(|b| b.path.clone())
            .or_else(|| positions::path(uri))
            .ok_or((-32602, "unsupported document URI"))?;
        // Prefer the document's own project when multiple target contexts include it.
        let analysis = analyses
            .iter()
            .find(|project| project.owner == uri)
            .or_else(|| {
                analyses
                    .iter()
                    .find(|project| project.analysis.document(&path).is_some())
            });
        let Some(ProjectAnalysis { analysis, .. }) = analysis else {
            return Ok(Value::Null);
        };
        let Some(document) = analysis.document(&path) else {
            return Ok(Value::Null);
        };
        if method == "textDocument/codeAction" {
            return self.code_actions(analysis, uri, params);
        }
        if method == "textDocument/semanticTokens/full" {
            return Ok(Self::semantic_tokens(analysis, &path));
        }
        let offset = positions::offset(&document.text, &params["position"])
            .ok_or((-32602, "invalid UTF-16 position"))?;
        if method == "textDocument/signatureHelp" {
            return Ok(Self::signature_help(
                analysis,
                &path,
                &document.text,
                offset,
            ));
        }
        if let Some(buffer) = self.buffers.get(uri)
            && let Some(result) = self.std_feature(buffer, analysis, method, offset)
        {
            return Ok(result);
        }
        let symbols = analysis.symbols_at(&path, offset);
        if matches!(method, "textDocument/rename" | "textDocument/prepareRename") {
            if symbols.len() != 1 {
                return Err((-32602, "rename requires one resolved symbol"));
            }
            return self.rename(
                analyses,
                analysis,
                symbols[0],
                method,
                params,
                (&path, offset),
            );
        }
        if method == "textDocument/references" {
            let mut locations = Vec::new();
            for symbol in symbols {
                for ProjectAnalysis {
                    analysis: other, ..
                } in analyses
                {
                    for reference in other
                        .references()
                        .iter()
                        .filter(|reference| reference.definition == symbol.location)
                    {
                        if !params["context"]["includeDeclaration"]
                            .as_bool()
                            .unwrap_or(false)
                            && reference.location == symbol.location
                        {
                            continue;
                        }
                        if let Some(location) = self.location(other, &reference.location)
                            && !locations.contains(&location)
                        {
                            locations.push(location);
                        }
                    }
                }
                if params["context"]["includeDeclaration"] == true
                    && let Some(location) = self.location(analysis, &symbol.location)
                    && !locations.contains(&location)
                {
                    locations.push(location);
                }
            }
            return Ok(json!(locations));
        }
        if symbols.is_empty() {
            return Ok(Value::Null);
        }
        Ok(if method == "textDocument/definition" {
            let mut locations: Vec<_> = symbols
                .iter()
                .map(|symbol| &symbol.location)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .filter_map(|location| self.location(analysis, location))
                .collect();
            if locations.len() == 1 {
                locations.remove(0)
            } else {
                json!(locations)
            }
        } else {
            let mut details: Vec<_> = symbols
                .iter()
                .map(|symbol| {
                    if symbol.detail.is_empty() {
                        symbol.name.as_str()
                    } else {
                        symbol.detail.as_str()
                    }
                })
                .collect();
            details.sort_unstable();
            details.dedup();
            json!({"contents":{"kind":"plaintext","value":details.join("\n")}})
        })
    }
}

impl Workspace {
    fn signature_help(
        analysis: &Analysis,
        path: &std::path::Path,
        source: &str,
        offset: usize,
    ) -> Value {
        let Some(prefix) = source.get(..offset) else {
            return Value::Null;
        };
        let Ok(tokens) = crate::syntax::lex(prefix) else {
            return Value::Null;
        };
        let mut frames: Vec<(char, Option<usize>, usize)> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            match token.text.as_str() {
                "(" => {
                    let callee = index.checked_sub(1).and_then(|previous| {
                        let previous = &tokens[previous];
                        crate::syntax::is_identifier(&previous.text).then_some(previous.offset)
                    });
                    frames.push(('(', callee, 0));
                }
                "[" => frames.push(('[', None, 0)),
                "{" => frames.push(('{', None, 0)),
                ")" | "]" | "}" => {
                    frames.pop();
                }
                "," => {
                    if let Some(('(', _, commas)) = frames.last_mut() {
                        *commas += 1;
                    }
                }
                _ => {}
            }
        }
        let Some((_, Some(callee), argument)) = frames
            .iter()
            .rev()
            .find(|(delimiter, callee, _)| *delimiter == '(' && callee.is_some())
        else {
            return Value::Null;
        };
        let Some(symbol) = analysis
            .symbols_at(path, *callee)
            .into_iter()
            .find(|symbol| symbol.kind == SymbolKind::Function)
        else {
            return Value::Null;
        };
        let label = &symbol.detail;
        let parameters = signature_parameters(label);
        json!({"signatures":[{"label":label,"parameters":parameters.iter().map(|label|json!({"label":label})).collect::<Vec<_>>()}],"activeSignature":0,"activeParameter":argument.min(&parameters.len().saturating_sub(1))})
    }
}

fn signature_parameters(label: &str) -> Vec<&str> {
    let Some(open) = label.find('(') else {
        return Vec::new();
    };
    let mut depth = 0;
    let mut close = None;
    for (index, character) in label.char_indices().skip_while(|(index, _)| *index <= open) {
        match character {
            '(' | '<' | '[' => depth += 1,
            ')' if depth == 0 => {
                close = Some(index);
                break;
            }
            ')' | '>' | ']' => depth -= 1,
            _ => {}
        }
    }
    let Some(close) = close else {
        return Vec::new();
    };
    let body = &label[open + 1..close];
    if body.trim().is_empty() {
        return Vec::new();
    }
    let mut parameters = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    for (index, character) in body.char_indices() {
        match character {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parameters.push(body[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parameters.push(body[start..].trim());
    parameters
}

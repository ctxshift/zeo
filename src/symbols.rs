use crate::{project::Project, syntax::Token};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    pub path: PathBuf,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Record,
    Enumeration,
    Interface,
    Static,
    Schema,
    Module,
    Variable,
    Field,
    Type,
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub generated: bool,
    pub name: String,
    pub location: Location,
    pub kind: SymbolKind,
    pub detail: String,
    pub editable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
    pub location: Location,
    pub definition: Location,
    pub generated: bool,
    pub(crate) symbol: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub detail: String,
    pub kind: SymbolKind,
}

#[derive(PartialEq, Eq)]
pub(crate) struct PatternCompletion {
    pub end: usize,
    pub items: Vec<Completion>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct MatchCompletion {
    pub arms: Vec<usize>,
    pub receivers: std::collections::BTreeMap<String, Vec<Completion>>,
}

#[derive(Default)]
pub(crate) struct Index {
    pub templates: Vec<(usize, Token, crate::syntax::Visibility)>,
    pub completion: Option<(PathBuf, usize)>,
    pub completions: std::collections::BTreeMap<String, Completion>,
    pub pattern_completions: std::collections::BTreeMap<
        PathBuf,
        std::collections::BTreeMap<usize, Option<PatternCompletion>>,
    >,
    pub match_completions: std::collections::BTreeMap<
        PathBuf,
        std::collections::BTreeMap<usize, Option<MatchCompletion>>,
    >,
    pub symbols: Vec<Symbol>,
    pub references: Vec<Reference>,
    pub navigation: Vec<(Location, usize)>,
    locations: std::collections::BTreeMap<(Location, String), usize>,
    seen: std::collections::BTreeSet<Reference>,
}

impl Index {
    pub(crate) fn record_match_completion(
        &mut self,
        path: &std::path::Path,
        start: usize,
        completion: MatchCompletion,
    ) {
        self.match_completions
            .entry(path.to_owned())
            .or_default()
            .entry(start)
            .and_modify(|known| {
                if known.as_ref() != Some(&completion) {
                    *known = None;
                }
            })
            .or_insert(Some(completion));
    }

    pub(crate) fn record_pattern_completion(
        &mut self,
        path: &std::path::Path,
        start: usize,
        completion: Option<PatternCompletion>,
    ) {
        self.pattern_completions
            .entry(path.to_owned())
            .or_default()
            .entry(start)
            .and_modify(|known| {
                if *known != completion {
                    *known = None;
                }
            })
            .or_insert(completion);
    }

    pub fn cpp_import_selection(
        &mut self,
        project: &Project,
        file: usize,
        selection: &Token,
        alias: Option<&Token>,
    ) {
        let offset = alias.unwrap_or(selection).offset;
        let Some(exports) = project.cpp_selections.get(&(file, offset)) else {
            return;
        };
        for (owner, name) in exports {
            let generated = &project.sources[*owner];
            let (token, kind, detail) = if let Some(function) = generated
                .unit
                .functions
                .iter()
                .find(|function| function.name.text == *name)
            {
                (&function.name, SymbolKind::Function, String::new())
            } else if let Some(record) = generated
                .unit
                .records
                .iter()
                .find(|record| record.name.text == *name)
            {
                (&record.name, SymbolKind::Record, format!("struct {name}"))
            } else if let Some(constant) = generated
                .unit
                .constants
                .iter()
                .find(|constant| constant.name.text == *name)
            {
                let value = generated.text.get(constant.value.span()).unwrap_or("");
                (
                    &constant.name,
                    SymbolKind::Static,
                    format!("const {name}: {} = {value}", constant.ty.token.text),
                )
            } else {
                continue;
            };
            let (_, symbol) = self.define_entry(project, *owner, token, kind, detail);
            self.navigate_from(
                &project.sources[file].path,
                std::iter::once(selection).chain(alias),
                symbol,
            );
        }
    }

    pub fn cpp_exception_mapping(
        &mut self,
        project: &Project,
        file: usize,
        mapping: &crate::syntax::CppExceptionMapping,
    ) {
        let Some(location) = project
            .cpp_exception_origins
            .get(&(file, mapping.cpp_type.offset))
            .and_then(cpp_location)
        else {
            return;
        };
        let symbol = self.symbols.len();
        let name = format!("CppError.{}", mapping.variant.text);
        self.symbols.push(Symbol {
            detail: format!("{name} catches C++ exception {}", mapping.cpp_type.text),
            name,
            location,
            kind: SymbolKind::Type,
            generated: true,
            editable: false,
        });
        self.navigate_from(
            &project.sources[file].path,
            [&mapping.cpp_type, &mapping.variant],
            symbol,
        );
    }

    fn navigate_from<'a>(
        &mut self,
        path: &std::path::Path,
        tokens: impl IntoIterator<Item = &'a Token>,
        symbol: usize,
    ) {
        self.navigation.extend(tokens.into_iter().map(|token| {
            (
                Location {
                    path: path.to_owned(),
                    byte_start: token.offset,
                    byte_end: token.end,
                },
                symbol,
            )
        }));
    }

    pub fn import_selection(
        &mut self,
        project: &Project,
        file: usize,
        selection: &Token,
        target: (usize, &Token),
        kind: SymbolKind,
        detail: String,
    ) {
        let source = &project.sources[file];
        if source.text.get(selection.offset..selection.end) != Some(selection.text.as_str()) {
            return;
        }
        let (definition, symbol) = self.define_entry(project, target.0, target.1, kind, detail);
        let reference = Reference {
            location: Location {
                path: source.path.clone(),
                byte_start: selection.offset,
                byte_end: selection.end,
            },
            definition,
            generated: false,
            symbol,
        };
        if self.seen.insert(reference.clone()) {
            self.references.push(reference);
        }
    }

    pub fn define(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        kind: SymbolKind,
        detail: String,
    ) -> Location {
        self.define_entry(project, file, token, kind, detail).0
    }

    fn define_entry(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        kind: SymbolKind,
        detail: String,
    ) -> (Location, usize) {
        let source = &project.sources[file];
        let origin = project.cpp_origins.get(&(file, token.text.clone()));
        let location = origin.and_then(cpp_location).unwrap_or_else(|| Location {
            path: source.path.clone(),
            byte_start: token.offset,
            byte_end: token.end.min(source.text.len()),
        });
        let key = (location.clone(), token.text.clone());
        if let Some(&id) = self.locations.get(&key) {
            let symbol = &mut self.symbols[id];
            if symbol.detail.is_empty() {
                symbol.detail = detail;
            }
            return (location, id);
        }
        let id = self.symbols.len();
        self.locations.insert(key, id);
        self.symbols.push(Symbol {
            generated: origin.is_some(),
            name: token.text.clone(),
            location: location.clone(),
            kind,
            detail,
            editable: origin.is_none()
                && source.text.get(token.offset..token.end) == Some(&token.text)
                && !token.text.starts_with('$'),
        });
        (location, id)
    }

    pub fn mark_generated(&mut self, location: &Location) {
        for symbol in &mut self.symbols {
            if &symbol.location == location {
                symbol.generated = true;
            }
        }
    }

    pub fn reference(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        target: (usize, &Token),
        kind: SymbolKind,
        detail: String,
    ) {
        let (definition, symbol) = self.define_entry(project, target.0, target.1, kind, detail);
        let source = &project.sources[file];
        let Some(text) = source.text.get(token.offset..token.end) else {
            return;
        };
        let Ok(tokens) = crate::syntax::lex(text) else {
            return;
        };
        let Some(last) = tokens.iter().rev().find(|token| {
            token
                .text
                .as_bytes()
                .first()
                .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        }) else {
            return;
        };
        let start = token.offset + last.offset;
        let end = token.offset + last.end;
        let cpp_method = project
            .cpp_origins
            .contains_key(&(target.0, target.1.text.clone()))
            && (target.1.text.ends_with(&format!("_{}", last.text))
                || target.1.text == format!("{}_new", last.text)
                || (last.text == "destroy" && target.1.text.ends_with("_release")));
        if start == end
            || source.text.get(start..end) != Some(target.1.text.as_str()) && !cpp_method
        {
            return;
        }
        let reference = Reference {
            location: Location {
                path: source.path.clone(),
                byte_start: start,
                byte_end: end,
            },
            definition,
            generated: false,
            symbol,
        };
        if self.seen.insert(reference.clone()) {
            self.references.push(reference);
        }
        if tokens.iter().any(|token| token.text == ".")
            && let Some(first) = tokens.first()
            && let alias = first.text.as_str()
            && let Some(import) = source
                .unit
                .imports
                .iter()
                .find(|import| import.alias.text == alias)
        {
            let (definition, symbol) = self.define_entry(
                project,
                file,
                &import.alias,
                SymbolKind::Module,
                "module".into(),
            );
            let reference = Reference {
                location: Location {
                    path: source.path.clone(),
                    byte_start: token.offset + first.offset,
                    byte_end: token.offset + first.end,
                },
                definition,
                generated: false,
                symbol,
            };
            if self.seen.insert(reference.clone()) {
                self.references.push(reference);
            }
        }
    }

    pub fn generated_reference(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        owner: usize,
        builder: &Token,
    ) {
        let source = &project.sources[file];
        if source.text.get(token.offset..token.end) != Some(token.text.as_str()) {
            return;
        }
        let (definition, symbol) = self.define_entry(
            project,
            owner,
            builder,
            SymbolKind::Record,
            format!("generated struct {}", builder.text),
        );
        let reference = Reference {
            location: Location {
                path: source.path.clone(),
                byte_start: token.offset,
                byte_end: token.end,
            },
            definition,
            generated: true,
            symbol,
        };
        if self.seen.insert(reference.clone()) {
            self.references.push(reference);
        }
    }
}

fn cpp_location(origin: &crate::foreign::Location) -> Option<Location> {
    let text = std::fs::read_to_string(&origin.path).ok()?;
    let line = usize::try_from(origin.line).ok()?.checked_sub(1)?;
    let column = usize::try_from(origin.column).ok()?.checked_sub(1)?;
    let start = if line == 0 {
        0
    } else {
        text.match_indices('\n').nth(line - 1)?.0 + 1
    };
    let byte = start.checked_add(column)?;
    text.get(byte..byte + 1)?;
    Some(Location {
        path: origin.path.clone(),
        byte_start: byte,
        byte_end: byte + 1,
    })
}

impl Project {
    pub(crate) fn variant_components(&self, file: usize, token: &Token) -> Option<(Token, Token)> {
        self.symbols.as_ref()?;
        let (name, variant) = token.text.rsplit_once('.')?;
        let text = self.sources[file].text.get(token.offset..token.end)?;
        let parts = crate::syntax::lex(text).ok()?;
        let [receiver @ .., dot, member, _eof] = parts.as_slice() else {
            return None;
        };
        if dot.text != "."
            || member.text != variant
            || receiver
                .iter()
                .map(|part| part.text.as_str())
                .collect::<String>()
                != name
        {
            return None;
        }
        Some((
            Token {
                text: name.into(),
                offset: token.offset,
                end: token.offset + receiver.last()?.end,
            },
            Token {
                text: member.text.clone(),
                offset: token.offset + member.offset,
                end: token.offset + member.end,
            },
        ))
    }

    pub(crate) fn source_component(
        &self,
        file: usize,
        token: &Token,
        component: usize,
    ) -> Option<Token> {
        self.symbols.as_ref()?;
        let text = self.sources[file].text.get(token.offset..token.end)?;
        let tokens = crate::syntax::lex(text).ok()?;
        let found = tokens
            .into_iter()
            .filter(|token| token.text != "." && !token.text.is_empty())
            .nth(component)?;
        Some(Token {
            text: found.text,
            offset: token.offset + found.offset,
            end: token.offset + found.end,
        })
    }
    pub(crate) fn record_symbol(
        &self,
        file: usize,
        token: &Token,
        target: (usize, &Token),
        kind: SymbolKind,
        detail: String,
    ) {
        if let Some(index) = &self.symbols {
            index
                .lock()
                .unwrap()
                .reference(self, file, token, target, kind, detail);
        }
    }
    pub(crate) fn source_token(&self, file: usize, offset: usize) -> Token {
        let source = &self.sources[file].text;
        let end = source
            .get(offset..)
            .unwrap_or("")
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count()
            + offset;
        Token {
            text: source.get(offset..end).unwrap_or("").into(),
            offset,
            end,
        }
    }
}

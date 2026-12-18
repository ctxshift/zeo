mod calls;

use crate::{
    diagnostics::Failure,
    project::{Project, Source, lexical_key},
    syntax::{self, Boundary, Token},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(super) fn observe(project: &mut Project) {
    project.call_targets = Some(Arc::new(Mutex::new(BTreeMap::new())));
}

pub(super) struct Inspection {
    root: PathBuf,
    targets: Vec<Target>,
}

impl Inspection {
    pub(super) fn new(input: &Path) -> Result<Self, Failure> {
        let root = if input.is_dir() {
            input
        } else {
            input
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        Ok(Self {
            root: absolute_path(root)?,
            targets: Vec::new(),
        })
    }

    pub(super) fn add(&mut self, name: Option<&str>, project: &Project) -> Result<(), Failure> {
        let foreign_modules: BTreeSet<_> = project
            .sources
            .iter()
            .flat_map(|source| {
                source
                    .unit
                    .c_imports
                    .iter()
                    .map(|import| &import.alias)
                    .chain(source.unit.cpp_imports.iter().map(|import| &import.alias))
                    .filter_map(|alias| source.imports.get(&alias.text))
            })
            .collect();
        let mut modules: BTreeMap<_, BTreeSet<_>> = project
            .modules
            .keys()
            .map(|id| (id.clone(), BTreeSet::new()))
            .collect();
        let mut imports = Vec::new();
        let mut symbols = Vec::new();
        let mut sites = Vec::new();
        let mut declarations = BTreeMap::new();
        for (file, source) in project.sources.iter().enumerate() {
            let generated = source.wit_generated || foreign_modules.contains(&source.module);
            let location = if generated {
                None
            } else {
                let path = absolute_path(&source.path)?;
                let path = path.strip_prefix(&self.root).unwrap_or(&path);
                let path = path.to_str().ok_or("graph source paths must be UTF-8")?;
                let path = if cfg!(windows) {
                    path.replace('\\', "/")
                } else {
                    path.to_owned()
                };
                modules
                    .entry(source.module.clone())
                    .or_default()
                    .insert(path.clone());
                Some(Locations::new(path, &source.text))
            };
            if let Some(location) = &location {
                collect_imports(source, location, &mut imports)?;
                calls::collect(source, |caller, call, callee| {
                    let grouped_start = source.unit.grouped_callee_starts.get(&call.token.offset);
                    let start = grouped_start
                        .copied()
                        .unwrap_or_else(|| callee.span().start.min(call.token.offset));
                    sites.push((
                        (file, call.token.offset),
                        Call {
                            span: location.span(start, call.token.end),
                            module: source.module.clone(),
                            caller: location.token(caller),
                            callee: calls::callee_name(
                                callee,
                                &source.text[start..call.token.offset],
                                grouped_start.is_some(),
                            ),
                            target: None,
                            candidates: BTreeSet::new(),
                        },
                    ));
                });
            }
            for decl in declarations_in(&source.unit) {
                let span = location.as_ref().map(|location| location.token(decl.token));
                let boundary = decl.function.and_then(|function| function.boundary);
                let boundary = boundary.map(|boundary| match boundary {
                    Boundary::Import => "import",
                    Boundary::Export => "export",
                });
                let link_name = decl.function.and_then(|function| {
                    function
                        .link_name
                        .clone()
                        .or_else(|| boundary.map(|_| decl.name.to_owned()))
                });
                if decl.function.is_some() {
                    declarations.insert(
                        (file, decl.token.offset),
                        Destination {
                            module: source.module.clone(),
                            name: decl.name.to_owned(),
                            boundary,
                            link_name: link_name.clone(),
                            span: span.clone(),
                        },
                    );
                }
                if let Some(span) = span {
                    symbols.push(Symbol {
                        span,
                        module: source.module.clone(),
                        name: decl.name.to_owned(),
                        kind: decl.kind,
                        boundary,
                        link_name,
                    });
                }
            }
        }
        for import in &imports {
            if let Some(target) = &import.target {
                modules.entry(target.clone()).or_default();
            }
        }
        let targets = project
            .call_targets
            .as_ref()
            .unwrap()
            .lock()
            .expect("call targets lock poisoned");
        let mut calls: Vec<_> = sites
            .into_iter()
            .map(|(key, mut call)| {
                call.candidates.extend(
                    targets
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .filter_map(|key| declarations.get(key).cloned()),
                );
                if call.candidates.len() == 1 {
                    call.target = call.candidates.pop_first();
                }
                call
            })
            .collect();
        imports.sort_unstable();
        symbols.sort_unstable();
        calls.sort_unstable();
        self.targets.push(Target {
            name: name.map(str::to_owned),
            entry: project.entry.clone(),
            modules: modules
                .into_iter()
                .map(|(id, files)| Module {
                    path: id
                        .rsplit_once(':')
                        .map_or(id.as_str(), |(_, path)| path)
                        .to_owned(),
                    id,
                    files,
                })
                .collect(),
            imports,
            symbols,
            calls,
        });
        Ok(())
    }

    pub(super) fn write(&self, mut output: impl Write) -> Result<(), Failure> {
        #[derive(Serialize)]
        struct Graph<'a> {
            schema_version: u32,
            targets: &'a [Target],
        }
        serde_json::to_writer(
            &mut output,
            &Graph {
                schema_version: 1,
                targets: &self.targets,
            },
        )
        .map_err(graph_error)?;
        writeln!(output).map_err(graph_error)
    }
}

fn graph_error(error: impl std::fmt::Display) -> Failure {
    format!("could not write inspection graph: {error}").into()
}

fn absolute_path(path: &Path) -> Result<PathBuf, Failure> {
    let canonical = path.canonicalize();
    lexical_key(canonical.as_deref().unwrap_or(path))
        .map_err(|error| format!("{}: {error}", path.display()).into())
}

#[derive(Serialize)]
struct Target {
    name: Option<String>,
    entry: String,
    modules: Vec<Module>,
    imports: Vec<Import>,
    symbols: Vec<Symbol>,
    calls: Vec<Call>,
}

#[derive(Serialize)]
struct Module {
    id: String,
    path: String,
    files: BTreeSet<String>,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Import {
    span: Span,
    module: String,
    kind: &'static str,
    path: String,
    alias: String,
    target: Option<String>,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Symbol {
    span: Span,
    module: String,
    name: String,
    kind: &'static str,
    boundary: Option<&'static str>,
    link_name: Option<String>,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Call {
    span: Span,
    module: String,
    caller: Span,
    callee: String,
    target: Option<Destination>,
    candidates: BTreeSet<Destination>,
}

#[derive(Serialize, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Destination {
    module: String,
    name: String,
    boundary: Option<&'static str>,
    link_name: Option<String>,
    span: Option<Span>,
}

#[derive(Serialize, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Span {
    file: String,
    line: usize,
    column: usize,
    end_line: usize,
    end_column: usize,
}

struct Locations {
    path: String,
    line_starts: Vec<usize>,
}

impl Locations {
    fn new(path: String, text: &str) -> Self {
        let line_starts = std::iter::once(0)
            .chain(
                text.bytes()
                    .enumerate()
                    .filter(|&(_, ch)| ch == b'\n')
                    .map(|(i, _)| i + 1),
            )
            .collect();
        Self { path, line_starts }
    }

    fn point(&self, offset: usize) -> (usize, usize) {
        let line = self.line_starts.partition_point(|&start| start <= offset);
        (line, offset - self.line_starts[line - 1] + 1)
    }

    fn span(&self, start: usize, end: usize) -> Span {
        let (line, column) = self.point(start);
        let (end_line, end_column) = self.point(end);
        Span {
            file: self.path.clone(),
            line,
            column,
            end_line,
            end_column,
        }
    }

    fn token(&self, token: &Token) -> Span {
        self.span(token.offset, token.end)
    }
}

fn collect_imports(
    source: &Source,
    location: &Locations,
    out: &mut Vec<Import>,
) -> Result<(), Failure> {
    let mut push = |kind, path: String, alias: &Token, operand: &Token| {
        out.push(Import {
            span: location.span(operand.offset.min(alias.offset), operand.end.max(alias.end)),
            module: source.module.clone(),
            kind,
            path,
            alias: alias.text.clone(),
            target: source.imports.get(&alias.text).cloned(),
        });
    };
    let foreign: BTreeSet<_> = source
        .unit
        .c_imports
        .iter()
        .map(|import| &import.alias.text)
        .chain(
            source
                .unit
                .cpp_imports
                .iter()
                .map(|import| &import.alias.text),
        )
        .collect();
    for import in &source.unit.imports {
        if !foreign.contains(&import.alias.text) {
            push("zeo", import.path.text.clone(), &import.alias, &import.path);
        }
    }
    for (kind, alias, header) in source
        .unit
        .c_imports
        .iter()
        .map(|import| ("c", &import.alias, &import.header))
        .chain(
            source
                .unit
                .cpp_imports
                .iter()
                .map(|import| ("cpp", &import.alias, &import.header)),
        )
    {
        let path = syntax::decode_utf8_string(header, "header")
            .map_err(|error| source.diagnostic(error))?;
        push(kind, path, alias, header);
    }
    Ok(())
}

struct Declaration<'a> {
    token: &'a Token,
    name: &'a str,
    kind: &'static str,
    function: Option<&'a syntax::Function>,
}

fn declarations_in(unit: &syntax::Unit) -> impl Iterator<Item = Declaration<'_>> {
    fn named<'a>(token: &'a Token, kind: &'static str) -> Declaration<'a> {
        Declaration {
            token,
            name: &token.text,
            kind,
            function: None,
        }
    }
    fn function<'a>(function: &'a syntax::Function, kind: &'static str) -> Declaration<'a> {
        Declaration {
            function: Some(function),
            ..named(&function.name, kind)
        }
    }
    unit.functions
        .iter()
        .filter(|f| !f.name.text.starts_with('$'))
        .map(|f| function(f, "function"))
        .chain(unit.tests.iter().map(|test| Declaration {
            name: &test.name,
            ..named(&test.function.name, "test")
        }))
        .chain(unit.constants.iter().map(|x| named(&x.name, "constant")))
        .chain(unit.statics.iter().map(|x| named(&x.name, "static")))
        .chain(unit.records.iter().map(|x| named(&x.name, "record")))
        .chain(unit.enumerations.iter().map(|x| named(&x.name, "enum")))
        .chain(unit.schemas.iter().map(|x| named(&x.name, "schema")))
        .chain(
            unit.generated_records
                .iter()
                .map(|x| named(&x.name, "record")),
        )
        .chain(unit.interfaces.iter().flat_map(|interface| {
            std::iter::once(named(&interface.name, "interface"))
                .chain(interface.methods.iter().map(|f| function(f, "method")))
                .chain(
                    interface
                        .types
                        .iter()
                        .map(|x| named(&x.name, "associated_type")),
                )
                .chain(
                    interface
                        .constants
                        .iter()
                        .map(|x| named(&x.name, "associated_constant")),
                )
        }))
        .chain(unit.implementations.iter().flat_map(|implementation| {
            implementation
                .methods
                .iter()
                .map(|f| function(f, "method"))
                .chain(
                    implementation
                        .types
                        .iter()
                        .map(|x| named(&x.name, "associated_type")),
                )
                .chain(
                    implementation
                        .constants
                        .iter()
                        .map(|x| named(&x.name, "associated_constant")),
                )
        }))
}

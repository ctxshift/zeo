//! Compiler analysis without native compilation or persistent build-cache writes.
pub(crate) use crate::symbols;
use crate::{
    check,
    project::{Disk, Project, SourceProvider, lexical_key},
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
pub use symbols::{Completion, Location, Reference, Symbol, SymbolKind};

pub use crate::comptime::config::Settings;
pub use crate::diagnostics::Failure;

fn document_key(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut ancestor = absolute.as_path();
    let mut suffix = Vec::new();
    loop {
        if let Ok(mut canonical) = ancestor.canonicalize() {
            for part in suffix.into_iter().rev() {
                canonical.push(part);
            }
            return Ok(canonical);
        }
        let Some(name) = ancestor.file_name() else {
            return Ok(absolute);
        };
        suffix.push(name);
        let Some(parent) = ancestor.parent() else {
            return Ok(absolute);
        };
        ancestor = parent;
    }
}

#[derive(Clone, Debug)]
pub struct Document {
    pub text: String,
    pub version: Option<i32>,
}

#[derive(Clone, Debug, Default)]
pub struct Overlays {
    documents: BTreeMap<PathBuf, Document>,
    aliases: BTreeMap<PathBuf, PathBuf>,
}

impl Overlays {
    /// Stores an in-memory overlay document for `path` at `version`.
    ///
    /// # Errors
    /// Returns an error if lexical key normalization or filesystem canonicalization fails.
    pub fn set(
        &mut self,
        path: &Path,
        version: i32,
        text: impl Into<String>,
    ) -> std::io::Result<()> {
        let alias = lexical_key(path)?;
        let key = self
            .aliases
            .get(&alias)
            .cloned()
            .map_or_else(|| document_key(path), Ok)?;
        self.aliases.insert(alias, key.clone());
        self.documents.insert(
            key,
            Document {
                text: text.into(),
                version: Some(version),
            },
        );
        Ok(())
    }

    /// Removes any in-memory overlay for `path`.
    ///
    /// # Errors
    /// Returns an error if lexical key normalization or filesystem canonicalization fails.
    pub fn remove(&mut self, path: &Path) -> std::io::Result<()> {
        let alias = lexical_key(path)?;
        let key = self
            .aliases
            .get(&alias)
            .cloned()
            .map_or_else(|| document_key(path), Ok)?;
        self.documents.remove(&key);
        self.aliases.retain(|_, value| value != &key);
        Ok(())
    }
}

struct Capture<'a> {
    overlays: &'a Overlays,
    scratch: RefCell<Option<crate::Scratch>>,
    documents: RefCell<BTreeMap<PathBuf, Document>>,
    aliases: RefCell<BTreeMap<PathBuf, PathBuf>>,
}

impl SourceProvider for Capture<'_> {
    fn read(&self, path: &Path) -> std::io::Result<String> {
        let key = document_key(path)?;
        self.aliases
            .borrow_mut()
            .insert(lexical_key(path)?, key.clone());
        self.aliases
            .borrow_mut()
            .insert(lexical_key(&key)?, key.clone());
        if let Some(document) = self.documents.borrow().get(&key) {
            return Ok(document.text.clone());
        }
        let document = match self.overlays.documents.get(&key) {
            Some(document) => document.clone(),
            None => Document {
                text: Disk.read(path)?,
                version: None,
            },
        };
        let text = document.text.clone();
        self.documents.borrow_mut().insert(key, document);
        Ok(text)
    }
    fn files(&self, directory: &Path) -> std::io::Result<Vec<PathBuf>> {
        let directory_key = document_key(directory)?;
        let added: Vec<_> = self
            .overlays
            .documents
            .keys()
            .filter(|path| {
                path.parent() == Some(directory_key.as_path())
                    && path.extension().is_some_and(|e| e == "zeo")
            })
            .filter_map(|path| path.file_name().map(|name| directory.join(name)))
            .collect();
        let mut paths = match Disk.files(directory) {
            Ok(paths) => paths,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !added.is_empty() => {
                Vec::new()
            }
            Err(error) => return Err(error),
        };
        paths.extend(added);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
    fn is_dir(&self, path: &Path) -> bool {
        Disk.is_dir(path)
            || document_key(path).is_ok_and(|path| {
                self.overlays
                    .documents
                    .keys()
                    .any(|file| file != &path && file.starts_with(&path))
            })
    }
}

#[derive(Debug, Default)]
pub struct Session {
    pub settings: Settings,
    pub target: Option<String>,
    pub module: Option<String>,
    pub package_cache: Option<PathBuf>,
}

pub struct Snapshot {
    project: Option<Project>,
    module_only: bool,
    diagnostics: Failure,
    documents: BTreeMap<PathBuf, Document>,
    aliases: BTreeMap<PathBuf, PathBuf>,
    scratch: Option<crate::Scratch>,
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("has_project", &self.project.is_some())
            .field("module_only", &self.module_only)
            .field("diagnostics", &self.diagnostics)
            .field("documents", &self.documents.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct Declaration {
    pub path: PathBuf,
    pub name: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub kind: DeclarationKind,
    pub checked: bool,
    pub signature: Option<Signature>,
}

#[derive(Clone, Debug)]
pub struct Signature {
    pub parameters: Vec<String>,
    pub result: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclarationKind {
    Function,
    Record,
    Enumeration,
    Interface,
    Static,
    Schema,
}

pub struct Analysis {
    writable: std::collections::BTreeSet<PathBuf>,
    index: symbols::Index,
    pub diagnostics: Failure,
    pub declarations: Vec<Declaration>,
    program: Option<check::Program>,
    documents: BTreeMap<PathBuf, Document>,
    aliases: BTreeMap<PathBuf, PathBuf>,
    completion_inputs: Option<String>,
    _scratch: Option<crate::Scratch>,
}

impl std::fmt::Debug for Analysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Analysis")
            .field("diagnostics", &self.diagnostics)
            .field("declarations", &self.declarations)
            .field("complete", &self.program.is_some())
            .field("documents", &self.documents.len())
            .finish_non_exhaustive()
    }
}

fn analysis_scratch() -> Result<crate::Scratch, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir();
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!("zeo-analysis-wit-{}-{id}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(crate::Scratch(path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
}

impl Session {
    fn load(
        &self,
        input: &Path,
        provider: &Capture<'_>,
        sources_only: bool,
    ) -> Result<(Project, Failure), Failure> {
        self.settings.validate()?;
        if input.extension().is_some_and(|e| e == "toml") {
            let cache = self.package_cache.clone().unwrap_or_else(|| {
                input
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(".zeo-packages")
            });
            let mut graph = crate::packages::Graph::load(input, &cache, false, false)?;
            let manifest = &graph.packages[&graph.root].manifest;
            if !sources_only
                && graph
                    .packages
                    .values()
                    .any(|package| !package.manifest.build_steps.is_empty())
            {
                return Err("background analysis does not execute build steps; generated dependencies are unavailable".into());
            }
            let selected = if self.module.is_some() {
                None
            } else {
                Some(manifest.target(self.target.as_deref())?.clone())
            };
            let preparation = selected
                .as_ref()
                .filter(|target| {
                    !sources_only && target.kind == crate::config::ArtifactKind::Component
                })
                .map(|target| {
                    let scratch = analysis_scratch()?;
                    let result = crate::wit_bindings::prepare_in(&mut graph, target, &scratch.0);
                    provider.scratch.replace(Some(scratch));
                    result
                })
                .transpose()?
                .flatten();
            let module = match (self.module.as_deref(), selected.as_ref()) {
                (Some(module), _) => module,
                (_, Some(selected)) => &selected.root_module,
                _ => unreachable!(),
            };
            let freestanding_wasm = selected
                .as_ref()
                .is_some_and(|selected| selected.effective_platform().is_freestanding_wasm());
            let (mut project, diagnostics) = if sources_only {
                Project::capture_target_sources_only(&graph, module, provider, !freestanding_wasm)
            } else {
                Project::capture_target_with(&graph, module, provider, !freestanding_wasm)
            };
            project.settings = self.settings.clone();
            if let Some(selected) = selected.as_ref() {
                project.kind = selected.kind;
                project.settings.select_target(selected, false, false)?;
                project.settings.wit_identity = preparation.as_ref().map(|p| p.identity.clone());
            } else {
                project.kind = crate::config::ArtifactKind::StaticLibrary;
            }
            Ok((project, diagnostics))
        } else {
            if self.target.is_some() || self.module.is_some() {
                return Err("target or module selection requires a TOML manifest".into());
            }
            let (mut project, diagnostics) = Project::capture_with(input, provider);
            project.settings = self.settings.clone();
            Ok((project, diagnostics))
        }
    }

    /// Checks manifest target membership using only Zeo sources and overlays.
    #[must_use]
    pub fn target_contains_document(
        &self,
        input: &Path,
        overlays: &Overlays,
        document: &Path,
    ) -> bool {
        if input
            .extension()
            .is_none_or(|extension| extension != "toml")
        {
            return false;
        }
        let provider = Capture {
            overlays,
            scratch: RefCell::default(),
            documents: RefCell::default(),
            aliases: RefCell::new(overlays.aliases.clone()),
        };
        let Ok((project, _)) = self.load(input, &provider, true) else {
            return false;
        };
        let aliases = provider.aliases.into_inner();
        let Some(key) = lexical_key(document)
            .ok()
            .and_then(|path| aliases.get(&path))
        else {
            return false;
        };
        project.sources.iter().any(|source| {
            !source.cpp_generated
                && !source.wit_generated
                && lexical_key(&source.path)
                    .ok()
                    .and_then(|path| aliases.get(&path))
                    == Some(key)
        })
    }

    #[must_use]
    pub fn capture(&self, input: &Path, overlays: &Overlays) -> Snapshot {
        let provider = Capture {
            overlays,
            scratch: RefCell::default(),
            documents: RefCell::default(),
            aliases: RefCell::new(overlays.aliases.clone()),
        };
        let (project, diagnostics) = match self.load(input, &provider, false) {
            Ok((project, diagnostics)) => (Some(project), diagnostics),
            Err(error) => (None, error),
        };
        Snapshot {
            project,
            module_only: self.module.is_some(),
            diagnostics,
            documents: provider.documents.into_inner(),
            aliases: provider.aliases.into_inner(),
            scratch: provider.scratch.into_inner(),
        }
    }
}

impl Snapshot {
    #[must_use]
    pub fn contains_document(&self, path: &Path) -> bool {
        lexical_key(path)
            .ok()
            .and_then(|key| self.aliases.get(&key))
            .is_some_and(|key| self.documents.contains_key(key))
    }

    pub(crate) fn completion_inputs(&self) -> Option<String> {
        if !self.diagnostics.diagnostics.is_empty() {
            return None;
        }
        let project = self.project.as_ref()?;
        let sources = project
            .sources
            .iter()
            .map(|source| {
                if source.cpp_generated
                    || source.wit_generated
                    || !source.unit.c_imports.is_empty()
                    || !source.unit.cpp_imports.is_empty()
                {
                    return None;
                }
                Some((
                    &source.path,
                    &source.logical,
                    &source.module,
                    &source.imports,
                    &source.text,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        let inputs = serde_json::to_vec(&(
            self.module_only,
            project.kind,
            &project.entry,
            &project.settings,
            sources,
        ))
        .ok()?;
        Some(crate::fingerprint::bytes(&inputs))
    }

    #[must_use]
    pub fn analyze(self) -> Analysis {
        self.analyze_at(None)
    }

    #[must_use]
    pub fn complete(self, path: &Path, byte_offset: usize) -> Analysis {
        let key = lexical_key(path)
            .ok()
            .and_then(|path| self.aliases.get(&path));
        let source = self.project.as_ref().and_then(|project| {
            project.sources.iter().find(|source| {
                lexical_key(&source.path)
                    .ok()
                    .and_then(|path| self.aliases.get(&path))
                    == key
            })
        });
        let target = source.map(|source| (source.path.clone(), byte_offset));
        self.analyze_at(target)
    }
    fn analyze_at(self, completion: Option<(PathBuf, usize)>) -> Analysis {
        let completion_inputs = if completion.is_none() {
            self.completion_inputs()
        } else {
            None
        };
        let mut declarations = Vec::new();
        let mut diagnostics = self.diagnostics;
        let mut program = None;
        let mut writable = std::collections::BTreeSet::new();
        let index = std::sync::Arc::new(std::sync::Mutex::new(symbols::Index::default()));
        index.lock().expect("symbol index lock poisoned").completion = completion;
        if let Some(mut project) = self.project {
            writable.extend(
                project
                    .sources
                    .iter()
                    .filter(|source| source.editable)
                    .map(|source| source.path.clone()),
            );
            project.symbols = Some(index.clone());
            for (file, source) in project.sources.iter().enumerate() {
                let mut index = index.lock().expect("symbol index lock poisoned");
                for function in &source.unit.functions {
                    if !function.generics.is_empty() {
                        index
                            .templates
                            .push((file, function.name.clone(), function.visibility));
                    }
                    let location = index.define(
                        &project,
                        file,
                        &function.name,
                        SymbolKind::Function,
                        String::new(),
                    );
                    if function.generator.is_some() {
                        index.mark_generated(&location);
                    }
                }
                for import in &source.unit.imports {
                    index.define(
                        &project,
                        file,
                        &import.alias,
                        SymbolKind::Module,
                        "module".into(),
                    );
                }
                for import in &source.unit.cpp_imports {
                    for mapping in &import.exception_mappings {
                        index.cpp_exception_mapping(&project, file, mapping);
                    }
                    for selection in &import.selections {
                        index.cpp_import_selection(
                            &project,
                            file,
                            &selection.name,
                            selection.alias.as_ref(),
                        );
                        for member in selection.members.iter().flatten() {
                            index.cpp_import_selection(
                                &project,
                                file,
                                &member.name,
                                member.alias.as_ref(),
                            );
                        }
                    }
                }
                for import in &source.unit.c_imports {
                    let Some(owner) = source
                        .imports
                        .get(&import.alias.text)
                        .and_then(|module| project.modules.get(module))
                        .and_then(|files| files.first())
                        .copied()
                    else {
                        continue;
                    };
                    let generated = &project.sources[owner];
                    for selection in &import.selections {
                        let name = selection.alias.as_ref().unwrap_or(&selection.name);
                        if let Some(function) = generated
                            .unit
                            .functions
                            .iter()
                            .find(|function| function.name.text == name.text)
                        {
                            let parameters = function
                                .parameters
                                .iter()
                                .map(|(_, ty)| ty.token.text.clone())
                                .collect::<Vec<_>>();
                            let detail = project.function_detail(
                                owner,
                                function.name.offset,
                                &parameters,
                                &function.result.token.text,
                            );
                            index.import_selection(
                                &project,
                                file,
                                &selection.name,
                                (owner, &function.name),
                                SymbolKind::Function,
                                detail,
                            );
                        } else if let Some(record) = generated
                            .unit
                            .records
                            .iter()
                            .find(|record| record.name.text == name.text)
                        {
                            index.import_selection(
                                &project,
                                file,
                                &selection.name,
                                (owner, &record.name),
                                SymbolKind::Record,
                                format!("repr(C) struct {}", record.name.text),
                            );
                        } else if let Some(constant) = generated
                            .unit
                            .constants
                            .iter()
                            .find(|constant| constant.name.text == name.text)
                        {
                            let detail = project.c_constant_detail(owner, constant);
                            for token in std::iter::once(&selection.name).chain(&selection.alias) {
                                index.import_selection(
                                    &project,
                                    file,
                                    token,
                                    (owner, &constant.name),
                                    SymbolKind::Static,
                                    detail.clone(),
                                );
                            }
                        }
                    }
                }
                for record in &source.unit.records {
                    index.define(
                        &project,
                        file,
                        &record.name,
                        SymbolKind::Record,
                        format!("struct {}", record.name.text),
                    );
                    if !record.tuple {
                        for (name, _, _) in &record.fields {
                            index.define(&project, file, name, SymbolKind::Field, String::new());
                        }
                    }
                }
                for item in &source.unit.enumerations {
                    index.define(
                        &project,
                        file,
                        &item.name,
                        SymbolKind::Enumeration,
                        format!("enum {}", item.name.text),
                    );
                }
                for item in &source.unit.interfaces {
                    index.define(
                        &project,
                        file,
                        &item.name,
                        SymbolKind::Interface,
                        format!("interface {}", item.name.text),
                    );
                }
                for (methods, types, constants) in source
                    .unit
                    .interfaces
                    .iter()
                    .map(|item| (&item.methods, &item.types, &item.constants))
                    .chain(
                        source
                            .unit
                            .implementations
                            .iter()
                            .map(|item| (&item.methods, &item.types, &item.constants)),
                    )
                {
                    for method in methods {
                        index.define(
                            &project,
                            file,
                            &method.name,
                            SymbolKind::Function,
                            String::new(),
                        );
                    }
                    for item in types {
                        index.define(
                            &project,
                            file,
                            &item.name,
                            SymbolKind::Type,
                            format!("type {}", item.name.text),
                        );
                    }
                    for item in constants {
                        index.define(
                            &project,
                            file,
                            &item.name,
                            SymbolKind::Static,
                            item.ty.token.text.clone(),
                        );
                    }
                }
                for function in &source.unit.functions {
                    for parameter in &function.generics {
                        let (name, kind) = match parameter {
                            crate::syntax::GenericParameter::Type(name, _) => {
                                (name, SymbolKind::Type)
                            }
                            crate::syntax::GenericParameter::Value(name, _) => {
                                (name, SymbolKind::Variable)
                            }
                        };
                        index.define(&project, file, name, kind, name.text.clone());
                    }
                }
                for item in &source.unit.statics {
                    index.define(
                        &project,
                        file,
                        &item.name,
                        SymbolKind::Static,
                        String::new(),
                    );
                }
                for item in &source.unit.constants {
                    index.define(
                        &project,
                        file,
                        &item.name,
                        SymbolKind::Static,
                        item.ty.token.text.clone(),
                    );
                }
                for item in &source.unit.schemas {
                    index.define(
                        &project,
                        file,
                        &item.name,
                        SymbolKind::Schema,
                        format!("schema {}", item.name.text),
                    );
                }
                for item in &source.unit.generated_records {
                    let location = index.define(
                        &project,
                        file,
                        &item.name,
                        SymbolKind::Record,
                        format!("generated struct {}", item.name.text),
                    );
                    index.mark_generated(&location);
                }
            }
            for source in &project.sources {
                let mut add = |name: &crate::syntax::Token, kind| {
                    if name.text.starts_with('$') {
                        return;
                    }
                    declarations.push(Declaration {
                        path: source.path.clone(),
                        name: name.text.clone(),
                        byte_start: name.offset,
                        byte_end: name.end,
                        kind,
                        checked: false,
                        signature: None,
                    });
                };
                for item in &source.unit.functions {
                    add(&item.name, DeclarationKind::Function);
                }
                for item in &source.unit.tests {
                    add(
                        &crate::syntax::Token {
                            text: item.name.clone(),
                            offset: item.offset,
                            end: item.offset + item.name.len() + 2,
                        },
                        DeclarationKind::Function,
                    );
                }
                for item in &source.unit.records {
                    add(&item.name, DeclarationKind::Record);
                }
                for item in &source.unit.enumerations {
                    add(&item.name, DeclarationKind::Enumeration);
                }
                for item in &source.unit.interfaces {
                    add(&item.name, DeclarationKind::Interface);
                }
                for item in &source.unit.statics {
                    add(&item.name, DeclarationKind::Static);
                }
                for item in &source.unit.constants {
                    add(&item.name, DeclarationKind::Static);
                }
                for item in &source.unit.schemas {
                    add(&item.name, DeclarationKind::Schema);
                }
                for item in &source.unit.generated_records {
                    add(&item.name, DeclarationKind::Record);
                }
            }
            if diagnostics.diagnostics.is_empty() {
                let mut signatures = Vec::new();
                let only_named_tests = project
                    .sources
                    .iter()
                    .filter(|source| source.module == project.entry)
                    .any(|source| !source.unit.tests.is_empty())
                    && !project
                        .sources
                        .iter()
                        .filter(|source| source.module == project.entry)
                        .any(|source| {
                            source
                                .unit
                                .functions
                                .iter()
                                .any(|function| function.name.text == "main")
                        });
                if !project.settings.platform.is_freestanding_wasm() {
                    project.attach_all_tests();
                }
                let result = if self.module_only || only_named_tests {
                    check::analyze_module(&project, Some(&mut signatures))
                } else {
                    check::analyze(&project, Some(&mut signatures))
                };
                match result {
                    Ok(checked) => {
                        program = Some(checked);
                        for declaration in &mut declarations {
                            declaration.checked = true;
                        }
                    }
                    Err(failure) => diagnostics = failure,
                }
                for signature in signatures {
                    let token = project.source_token(signature.file, signature.offset);
                    index.lock().expect("symbol index lock poisoned").define(
                        &project,
                        signature.file,
                        &token,
                        SymbolKind::Function,
                        project.function_detail(
                            signature.file,
                            signature.offset,
                            &signature.parameters,
                            &signature.result,
                        ),
                    );
                    if let Some(declaration) = declarations.iter_mut().find(|declaration| {
                        declaration.kind == DeclarationKind::Function
                            && declaration.path == project.sources[signature.file].path
                            && declaration.byte_start == signature.offset
                    }) {
                        declaration.signature = Some(Signature {
                            parameters: signature.parameters,
                            result: signature.result,
                        });
                    }
                }
            }
        }
        let mut index = std::mem::take(&mut *index.lock().expect("symbol index lock poisoned"));
        // Dotted references can suggest an import alias before checking binds
        // the same source token to the receiver of a method call.
        let value_roots: std::collections::BTreeSet<_> = index
            .references
            .iter()
            .filter(|reference| {
                matches!(
                    index.symbols[reference.symbol].kind,
                    SymbolKind::Static | SymbolKind::Variable
                )
            })
            .map(|reference| reference.location.clone())
            .collect();
        index.references.retain(|reference| {
            index.symbols[reference.symbol].kind != SymbolKind::Module
                || !value_roots.contains(&reference.location)
        });
        Analysis {
            writable,
            index,
            diagnostics,
            declarations,
            program,
            documents: self.documents,
            aliases: self.aliases,
            completion_inputs,
            _scratch: self.scratch,
        }
    }
}

impl Analysis {
    pub(crate) fn completion_inputs(&self) -> Option<&str> {
        self.completion_inputs.as_deref()
    }

    pub(crate) fn pattern_completion(
        &self,
        path: &Path,
        text: &str,
        replacement: std::ops::Range<usize>,
    ) -> Option<(&str, &[Completion])> {
        let document = self.document(path)?;
        let site = self
            .index
            .pattern_completions
            .iter()
            .find_map(|(owner, sites)| {
                let owner = self.document(owner)?;
                std::ptr::eq(document, owner)
                    .then(|| sites.get(&replacement.start)?.as_ref())
                    .flatten()
            })?;
        // Only the identifier being replaced may differ from the checked document.
        if document.text.get(..replacement.start)? != text.get(..replacement.start)?
            || document.text.get(site.end..)? != text.get(replacement.end..)?
        {
            return None;
        }
        Some((&document.text, &site.items))
    }

    pub(crate) fn new_arm_completion(
        &self,
        path: &Path,
        text: &str,
        range: std::ops::Range<usize>,
        receiver: &str,
    ) -> Option<(&str, &[Completion])> {
        let document = self.document(path)?;
        let old = &document.text;
        // The checked text must differ by exactly one unfinished arm and
        // the whitespace directly bordering it.
        let prefix = text.get(..range.start)?.trim_ascii_end();
        let suffix = text.get(range.end..)?.trim_ascii_start();
        let start = old.len() - old.strip_prefix(prefix)?.trim_ascii_start().len();
        let end = old.strip_suffix(suffix)?.len();
        if start > end {
            return None;
        }
        let matches = self
            .index
            .match_completions
            .iter()
            .find_map(|(owner, matches)| {
                std::ptr::eq(document, self.document(owner)?).then_some(matches)
            })?;
        let candidates = matches.values().flatten().find_map(|site| {
            let items = site.receivers.get(receiver)?;
            match_arm_edit(old, &site.arms, start, end).then_some(items.as_slice())
        })?;
        Some((old, candidates))
    }

    pub fn completions(&self) -> impl Iterator<Item = &Completion> {
        self.index.completions.values()
    }
    #[must_use]
    pub fn is_editable(&self, path: &Path) -> bool {
        self.document(path).is_some_and(|document| {
            self.writable.iter().any(|candidate| {
                self.document(candidate)
                    .is_some_and(|other| std::ptr::eq(document, other))
            })
        })
    }
    pub fn documents(&self) -> impl Iterator<Item = (&Path, &Document)> {
        self.documents
            .iter()
            .map(|(path, document)| (path.as_path(), document))
    }
    #[must_use]
    pub fn symbols(&self) -> &[Symbol] {
        &self.index.symbols
    }
    #[must_use]
    pub fn references(&self) -> &[Reference] {
        &self.index.references
    }
    #[must_use]
    pub fn symbol_at(&self, path: &Path, offset: usize) -> Option<&Symbol> {
        let symbols = self.symbols_at(path, offset);
        (symbols.len() == 1).then(|| symbols[0])
    }
    #[must_use]
    pub fn symbols_at(&self, path: &Path, offset: usize) -> Vec<&Symbol> {
        let Some(document) = self.document(path) else {
            return Vec::new();
        };
        let matches = |location: &Location| {
            location.byte_start <= offset
                && offset < location.byte_end
                && self
                    .document(&location.path)
                    .is_some_and(|other| std::ptr::eq(document, other))
        };
        let targets: std::collections::BTreeSet<_> = self
            .index
            .references
            .iter()
            .filter(|reference| matches(&reference.location))
            .map(|reference| reference.symbol)
            .chain(
                self.index
                    .navigation
                    .iter()
                    .filter(|(location, _)| matches(location))
                    .map(|(_, symbol)| *symbol),
            )
            .collect();
        if !targets.is_empty() {
            return targets
                .into_iter()
                .filter_map(|symbol| self.index.symbols.get(symbol))
                .collect();
        }
        self.index
            .symbols
            .iter()
            .filter(|symbol| matches(&symbol.location))
            .collect()
    }
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.program.is_some()
    }
    #[must_use]
    pub fn document(&self, path: &Path) -> Option<&Document> {
        let key = self.aliases.get(&lexical_key(path).ok()?)?;
        self.documents.get(key)
    }
}

fn match_arm_edit(source: &str, arms: &[usize], start: usize, end: usize) -> bool {
    let at_last_boundary = match arms.binary_search(&start) {
        Ok(index) if start == end || arms.get(index + 1) == Some(&end) => return true,
        Ok(index) => index + 1 == arms.len(),
        Err(index) => index == arms.len() && start == end,
    };
    if !at_last_boundary || !source[end..].starts_with('}') {
        return false;
    }
    let Some(last) = arms.last() else {
        return false;
    };
    let Ok(tokens) = crate::syntax::lex(&source[*last..=end]) else {
        return false;
    };
    let [body @ .., close, _eof] = tokens.as_slice() else {
        return false;
    };
    if close.text != "}" || close.offset != end - last {
        return false;
    }
    // A trailing insertion needs a separator. Replacing the final arm
    // already starts at a checked boundary.
    if start == end && body.last().is_none_or(|token| token.text != ",") {
        return false;
    }
    let mut nested = 0_usize;
    for token in body {
        match token.text.as_str() {
            "{" => nested += 1,
            "}" if nested == 0 => return false,
            "}" => nested -= 1,
            _ => {}
        }
    }
    nested == 0
}

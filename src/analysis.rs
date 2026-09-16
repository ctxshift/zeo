//! Compiler analysis without native compilation or persistent build-cache writes.
use crate::{
    check,
    project::{Disk, Project, SourceProvider},
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use crate::comptime::config::Settings;
pub use crate::diagnostics::Failure;

// Normalize Windows verbatim paths without consulting the filesystem.
fn lexical_key(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = absolute.components();
        let prefix = match components.next() {
            Some(Component::Prefix(prefix)) => prefix.kind(),
            _ => return Ok(absolute),
        };
        let mut normalized = match prefix {
            Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:", char::from(letter))),
            Prefix::VerbatimUNC(server, share) => {
                let mut prefix = std::ffi::OsString::from("\\\\");
                prefix.push(server);
                prefix.push("\\");
                prefix.push(share);
                PathBuf::from(prefix)
            }
            _ => return Ok(absolute),
        };
        for component in components {
            normalized.push(component.as_os_str());
        }
        Ok(normalized)
    }
    #[cfg(not(windows))]
    Ok(absolute)
}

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

#[derive(Clone)]
pub struct Document {
    pub text: String,
    pub version: Option<i32>,
}

#[derive(Clone, Default)]
pub struct Overlays {
    documents: BTreeMap<PathBuf, Document>,
    aliases: BTreeMap<PathBuf, PathBuf>,
}

impl Overlays {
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
            .map(|path| directory.join(path.file_name().unwrap()))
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

#[derive(Default)]
pub struct Session {
    pub settings: Settings,
    pub target: Option<String>,
    pub package_cache: Option<PathBuf>,
}

pub struct Snapshot {
    project: Option<Project>,
    diagnostics: Failure,
    documents: BTreeMap<PathBuf, Document>,
    aliases: BTreeMap<PathBuf, PathBuf>,
}

pub struct Declaration {
    pub path: PathBuf,
    pub name: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub kind: DeclarationKind,
    pub checked: bool,
    pub signature: Option<Signature>,
}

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
    pub diagnostics: Failure,
    pub declarations: Vec<Declaration>,
    program: Option<check::Program>,
    documents: BTreeMap<PathBuf, Document>,
    aliases: BTreeMap<PathBuf, PathBuf>,
}

impl Session {
    fn load(
        &self,
        input: &Path,
        provider: &dyn SourceProvider,
    ) -> Result<(Project, Failure), Failure> {
        self.settings.validate()?;
        if input.extension().is_some_and(|e| e == "toml") {
            let cache = self.package_cache.clone().unwrap_or_else(|| {
                input
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(".zeo-packages")
            });
            let graph = crate::packages::Graph::load(input, &cache, false, false)?;
            let manifest = &graph.packages[&graph.root].manifest;
            let selected = manifest.target(self.target.as_deref())?;
            if graph
                .packages
                .values()
                .any(|package| !package.manifest.build_steps.is_empty())
            {
                return Err("background analysis does not execute build steps; generated dependencies are unavailable".into());
            }
            let (mut project, diagnostics) =
                Project::capture_target(&graph, &selected.root_module, provider);
            project.kind = selected.kind;
            Ok((project, diagnostics))
        } else {
            if self.target.is_some() {
                return Err("--target requires a TOML manifest".into());
            }
            Ok(Project::capture_with(input, provider))
        }
    }

    pub fn capture(&self, input: &Path, overlays: &Overlays) -> Snapshot {
        let provider = Capture {
            overlays,
            documents: RefCell::default(),
            aliases: RefCell::new(overlays.aliases.clone()),
        };
        let (project, diagnostics) = match self.load(input, &provider) {
            Ok((mut project, diagnostics)) => {
                project.settings = self.settings.clone();
                (Some(project), diagnostics)
            }
            Err(error) => (None, error),
        };
        Snapshot {
            project,
            diagnostics,
            documents: provider.documents.into_inner(),
            aliases: provider.aliases.into_inner(),
        }
    }
}

impl Snapshot {
    pub fn analyze(self) -> Analysis {
        let mut declarations = Vec::new();
        let mut diagnostics = self.diagnostics;
        let mut program = None;
        if let Some(project) = self.project {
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
                for item in &source.unit.schemas {
                    add(&item.name, DeclarationKind::Schema);
                }
                for item in &source.unit.generated_records {
                    add(&item.name, DeclarationKind::Record);
                }
            }
            if diagnostics.diagnostics.is_empty() {
                let mut signatures = Vec::new();
                match check::analyze(&project, Some(&mut signatures)) {
                    Ok(checked) => {
                        program = Some(checked);
                        for declaration in &mut declarations {
                            declaration.checked = true;
                        }
                    }
                    Err(failure) => diagnostics = failure,
                }
                for signature in signatures {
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
        Analysis {
            diagnostics,
            declarations,
            program,
            documents: self.documents,
            aliases: self.aliases,
        }
    }
}

impl Analysis {
    pub fn is_complete(&self) -> bool {
        self.program.is_some()
    }
    pub fn document(&self, path: &Path) -> Option<&Document> {
        let key = self.aliases.get(&lexical_key(path).ok()?)?;
        self.documents.get(key)
    }
}

use crate::diagnostics::{Failure, Label};
use crate::syntax::{self, Diagnostic};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(crate) trait SourceProvider {
    fn read(&self, path: &Path) -> std::io::Result<String>;
    fn files(&self, directory: &Path) -> std::io::Result<Vec<PathBuf>>;
    fn is_dir(&self, path: &Path) -> bool;
}

pub(crate) struct Disk;

impl SourceProvider for Disk {
    fn read(&self, path: &Path) -> std::io::Result<String> {
        std::fs::read_to_string(path)
    }
    fn files(&self, directory: &Path) -> std::io::Result<Vec<PathBuf>> {
        std::fs::read_dir(directory)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()
            .map(|paths| {
                paths
                    .into_iter()
                    .filter(|path| path.is_file() && path.extension().is_some_and(|e| e == "zeo"))
                    .collect()
            })
    }
    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }
}

struct Loader<'a> {
    root: &'a Path,
    graph: Option<&'a crate::packages::Graph>,
    provider: &'a dyn SourceProvider,
    include_sidecars: bool,
    cpp_cache: Option<&'a Path>,
}

#[derive(Clone, Copy)]
pub(crate) enum Input<'a> {
    Source(&'a Path),
    Target(&'a crate::packages::Graph, &'a str),
    TestModule(&'a crate::packages::Graph, &'a str),
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum InputIdentity<'a> {
    Source {
        path: PathBuf,
    },
    Target {
        root: &'a str,
        module: &'a str,
        include_sidecars: bool,
        packages: Vec<PackageIdentity<'a>>,
    },
}

#[derive(Serialize)]
struct PackageIdentity<'a> {
    id: &'a str,
    manifest: &'a str,
    directory: &'a Path,
    dependencies: &'a BTreeMap<String, String>,
    payload: &'a Option<BTreeMap<String, String>>,
    generated: &'a BTreeMap<String, PathBuf>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    entry: String,
    sources: Vec<SnapshotSource>,
    modules: BTreeMap<String, Vec<usize>>,
    proofs: Vec<ModuleProof>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotSource {
    editable: bool,
    #[serde(default)]
    wit_generated: bool,
    #[serde(default)]
    c_backends: CBackends,
    validation_path: PathBuf,
    logical: String,
    module: String,
    digest: String,
    imports: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModuleProof {
    module: String,
    directory: PathBuf,
    members: Vec<PathBuf>,
    enumerate: bool,
    include_sidecars: bool,
}

#[derive(Clone)]
pub struct Source {
    pub editable: bool,
    pub wit_generated: bool,
    pub c_backends: CBackends,
    pub path: PathBuf,
    pub logical: String,
    pub module: String,
    pub text: String,
    pub unit: syntax::Unit,
    pub imports: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct CBackends {
    host: bool,
    component: bool,
}

impl CBackends {
    pub fn available(self, platform: crate::config::Platform) -> bool {
        match platform {
            crate::config::Platform::Host => self.host,
            crate::config::Platform::Wasm32Wasip3 => self.component,
        }
    }
}

#[derive(Clone)]
pub struct Project {
    pub(crate) symbols: Option<std::sync::Arc<std::sync::Mutex<crate::analysis::symbols::Index>>>,
    pub settings: crate::comptime::config::Settings,
    pub kind: crate::config::ArtifactKind,
    pub entry: String,
    pub test_entry: Option<String>,
    pub sources: Vec<Source>,
    pub modules: BTreeMap<String, Vec<usize>>,
    pub cpp_bindings: Vec<crate::cpp_import::Binding>,
    pub(crate) cpp_origins: BTreeMap<(usize, String), crate::cpp_import::Location>,
    proofs: Vec<ModuleProof>,
}

impl Source {
    pub fn diagnostic(&self, error: Diagnostic) -> Failure {
        Failure::source(error, &self.path, &self.text)
    }
    pub fn label(&self, offset: usize, label: impl Into<String>) -> Label {
        Label::new(&self.path, &self.text, offset, None, label.into())
    }
}

impl Project {
    pub(crate) fn display_type(&self, ty: &str) -> String {
        let mut display = ty.to_owned();
        let mut previous = None;
        for (file, _) in self.cpp_origins.keys() {
            if previous == Some(*file) {
                continue;
            }
            previous = Some(*file);
            let module = &self.sources[*file].module;
            display = display.replace(&format!("{module}::"), "");
            display = display.replace(&format!("{}::", module.rsplit(':').next().unwrap()), "");
        }
        display
    }

    pub(crate) fn function_detail(
        &self,
        file: usize,
        offset: usize,
        parameters: &[String],
        result: &str,
    ) -> String {
        let name = self.source_token(file, offset);
        let function = self.sources[file]
            .unit
            .functions
            .iter()
            .find(|function| function.name.offset == offset);
        let imported_cpp = self.cpp_origins.contains_key(&(file, name.text.clone()));
        let display_name = if imported_cpp {
            self.sources[file]
                .unit
                .records
                .iter()
                .filter_map(|record| {
                    name.text
                        .strip_prefix(&format!("{}_", record.name.text))
                        .map(|operation| (record, operation))
                })
                .max_by_key(|(record, _)| record.name.text.len())
                .map(|(record, operation)| match operation {
                    "new" => record.name.text.as_str(),
                    "release" => "destroy",
                    _ => operation,
                })
                .unwrap_or(&name.text)
        } else {
            &name.text
        };
        let parameters = parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                let ty = self.display_type(ty);
                function
                    .and_then(|function| function.parameters.get(index))
                    .map_or_else(|| ty.clone(), |(name, _)| format!("{}: {ty}", name.text))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let result = self.display_type(result);
        format!("fn {display_name}({parameters}) -> {result}")
    }
    pub(crate) fn select_test(&mut self, name: &str) -> Result<(), Failure> {
        let qualified = name
            .split_once("::")
            .filter(|(filename, _)| filename.ends_with(".zeo"));
        let matches: Vec<_> = self
            .sources
            .iter()
            .enumerate()
            .filter(|(_, source)| {
                if qualified.is_some() {
                    source
                        .module
                        .split_once(':')
                        .map_or("", |(package, _)| package)
                        == self
                            .entry
                            .split_once(':')
                            .map_or("", |(package, _)| package)
                } else {
                    source.module == self.entry
                }
            })
            .flat_map(|(file, source)| {
                source
                    .unit
                    .tests
                    .iter()
                    .filter(move |test| {
                        if let Some((filename, test_name)) = qualified {
                            source.path.file_name().is_some_and(|file| file == filename)
                                && test.name == test_name
                        } else {
                            test.name == name
                        }
                    })
                    .map(move |test| (file, test.clone()))
            })
            .collect();
        if matches.len() != 1 {
            return Err(format!(
                "expected exactly one named test '{name}' in the selected target; found {}",
                matches.len()
            )
            .into());
        }
        let (file, test) = &matches[0];
        self.entry = self.sources[*file].module.clone();
        for source in &mut self.sources {
            if source.module == self.entry {
                source
                    .unit
                    .functions
                    .retain(|function| function.name.text != "main");
            }
        }
        self.sources[*file]
            .unit
            .functions
            .push(test.function.clone());
        self.test_entry = Some(name.into());
        Ok(())
    }

    pub(crate) fn load_input(input: Input<'_>, cpp_cache: Option<&Path>) -> Result<Self, Failure> {
        match input {
            Input::Source(path) => {
                let (project, failure) = Self::capture_with_cache(path, &Disk, cpp_cache);
                if failure.diagnostics.is_empty() {
                    Ok(project)
                } else {
                    Err(failure)
                }
            }
            Input::Target(graph, module) | Input::TestModule(graph, module) => {
                let (project, failure) = Self::capture_target_with_cache(
                    graph,
                    module,
                    &Disk,
                    matches!(input, Input::TestModule(..)),
                    cpp_cache,
                );
                if failure.diagnostics.is_empty() {
                    Ok(project)
                } else {
                    Err(failure)
                }
            }
        }
    }

    pub(crate) fn input_identity(input: Input<'_>) -> Result<Vec<u8>, String> {
        let identity = match input {
            Input::Source(path) => InputIdentity::Source {
                path: std::path::absolute(path).map_err(|e| e.to_string())?,
            },
            Input::Target(graph, module) | Input::TestModule(graph, module) => {
                InputIdentity::Target {
                    root: &graph.root,
                    module,
                    include_sidecars: matches!(input, Input::TestModule(..)),
                    packages: graph
                        .packages
                        .iter()
                        .map(|(id, package)| PackageIdentity {
                            id,
                            manifest: &package.manifest.fingerprint,
                            directory: &package.directory,
                            dependencies: &package.dependencies,
                            payload: &package.payload,
                            generated: &package.generated,
                        })
                        .collect(),
                }
            }
        };
        serde_json::to_vec(&identity).map_err(|e| e.to_string())
    }

    pub(crate) fn snapshot(&self) -> Result<Snapshot, String> {
        Ok(Snapshot {
            entry: self.entry.clone(),
            sources: self
                .sources
                .iter()
                .map(|source| {
                    Ok(SnapshotSource {
                        editable: source.editable,
                        wit_generated: source.wit_generated,
                        c_backends: source.c_backends,
                        validation_path: stable_path(&source.path)?,
                        logical: source.logical.clone(),
                        module: source.module.clone(),
                        digest: crate::fingerprint::bytes(source.text.as_bytes()),
                        imports: source.imports.clone(),
                    })
                })
                .collect::<Result<_, String>>()?,
            modules: self.modules.clone(),
            proofs: self
                .proofs
                .iter()
                .map(|proof| {
                    Ok(ModuleProof {
                        module: proof.module.clone(),
                        directory: stable_path(&proof.directory)?,
                        members: proof
                            .members
                            .iter()
                            .map(|path| stable_path(path))
                            .collect::<Result<_, _>>()?,
                        enumerate: proof.enumerate,
                        include_sidecars: proof.include_sidecars,
                    })
                })
                .collect::<Result<_, String>>()?,
        })
    }

    pub(crate) fn parse_cached(&mut self) -> Result<(), Failure> {
        let mut failures = Failure::default();
        for source in &mut self.sources {
            crate::metrics::count("parser_invocations", 1);
            let (unit, errors) = syntax::parse_recover(&source.text);
            crate::metrics::count("parsed_source_files", 1);
            for error in errors {
                failures.append(Failure::source(error, &source.path, &source.text));
            }
            source.unit = unit;
        }
        if failures.diagnostics.is_empty() {
            Ok(())
        } else {
            Err(failures)
        }
    }

    pub(crate) fn restore(
        snapshot: &Snapshot,
        input: Input<'_>,
        settings: crate::comptime::config::Settings,
        kind: crate::config::ArtifactKind,
    ) -> Option<Self> {
        let mut covered = BTreeSet::new();
        for proof in &snapshot.proofs {
            let members = snapshot.modules.get(&proof.module)?;
            let expected: Vec<_> = members
                .iter()
                .map(|&file| {
                    snapshot
                        .sources
                        .get(file)
                        .map(|source| source.validation_path.clone())
                })
                .collect::<Option<_>>()?;
            if expected != proof.members || !covered.insert(proof.module.clone()) {
                return None;
            }
            if proof.enumerate {
                let mut actual = Disk.files(&proof.directory).ok()?;
                if !proof.include_sidecars {
                    actual.retain(|path| !is_sidecar(path));
                }
                actual.sort();
                if actual != proof.members {
                    return None;
                }
            } else if proof.members.iter().any(|path| !path.is_file()) {
                return None;
            }
        }
        if covered.len() != snapshot.modules.len()
            || snapshot.sources.iter().enumerate().any(|(file, source)| {
                snapshot.modules.get(&source.module).is_none_or(|members| {
                    members.iter().filter(|&&member| member == file).count() != 1
                })
            })
        {
            return None;
        }
        let sources = snapshot
            .sources
            .iter()
            .map(|source| {
                let text = Disk.read(&source.validation_path).ok()?;
                if crate::fingerprint::bytes(text.as_bytes()) != source.digest {
                    return None;
                }
                Some(Source {
                    editable: source.editable,
                    wit_generated: source.wit_generated,
                    c_backends: source.c_backends,
                    path: display_path(input, &source.validation_path)?,
                    logical: source.logical.clone(),
                    module: source.module.clone(),
                    text,
                    unit: syntax::Unit::default(),
                    imports: source.imports.clone(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            symbols: None,
            settings,
            kind,
            entry: snapshot.entry.clone(),
            test_entry: None,
            sources,
            modules: snapshot.modules.clone(),
            cpp_bindings: Vec::new(),
            cpp_origins: BTreeMap::new(),
            proofs: snapshot.proofs.clone(),
        })
    }

    pub fn load(input: &Path) -> Result<Self, Failure> {
        Self::load_with(input, &Disk)
    }

    pub(crate) fn load_with(input: &Path, provider: &dyn SourceProvider) -> Result<Self, Failure> {
        let (project, failure) = Self::capture_with(input, provider);
        if failure.diagnostics.is_empty() {
            Ok(project)
        } else {
            Err(failure)
        }
    }

    pub(crate) fn capture_with(input: &Path, provider: &dyn SourceProvider) -> (Self, Failure) {
        Self::capture_with_cache(input, provider, None)
    }

    fn capture_with_cache(
        input: &Path,
        provider: &dyn SourceProvider,
        cpp_cache: Option<&Path>,
    ) -> (Self, Failure) {
        let root = if provider.is_dir(input) {
            input
        } else {
            input
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let mut project = Self {
            symbols: None,
            settings: Default::default(),
            kind: Default::default(),
            entry: String::new(),
            test_entry: None,
            sources: Vec::new(),
            modules: BTreeMap::new(),
            cpp_bindings: Vec::new(),
            cpp_origins: BTreeMap::new(),
            proofs: Vec::new(),
        };
        let result = project.load_module(
            &Loader {
                root,
                graph: None,
                provider,
                include_sidecars: false,
                cpp_cache,
            },
            "",
            "",
            if provider.is_dir(input) {
                None
            } else {
                Some(input)
            },
            None,
            &mut BTreeSet::new(),
        );
        (project, result.err().unwrap_or_default())
    }

    pub fn target(graph: &crate::packages::Graph, module: &str) -> Result<Self, Failure> {
        let (project, failure) = Self::capture_target(graph, module, &Disk);
        if failure.diagnostics.is_empty() {
            Ok(project)
        } else {
            Err(failure)
        }
    }

    pub(crate) fn test_target(
        graph: &crate::packages::Graph,
        module: &str,
    ) -> Result<Self, Failure> {
        let (project, failure) = Self::capture_target_with(graph, module, &Disk, true);
        if failure.diagnostics.is_empty() {
            Ok(project)
        } else {
            Err(failure)
        }
    }

    pub(crate) fn capture_target(
        graph: &crate::packages::Graph,
        module: &str,
        provider: &dyn SourceProvider,
    ) -> (Self, Failure) {
        Self::capture_target_with(graph, module, provider, false)
    }

    pub(crate) fn capture_target_with(
        graph: &crate::packages::Graph,
        module: &str,
        provider: &dyn SourceProvider,
        include_sidecars: bool,
    ) -> (Self, Failure) {
        Self::capture_target_with_cache(graph, module, provider, include_sidecars, None)
    }

    fn capture_target_with_cache(
        graph: &crate::packages::Graph,
        module: &str,
        provider: &dyn SourceProvider,
        include_sidecars: bool,
        cpp_cache: Option<&Path>,
    ) -> (Self, Failure) {
        let mut project = Self {
            symbols: None,
            settings: Default::default(),
            kind: Default::default(),
            entry: module_key(&graph.root, module),
            test_entry: None,
            sources: Vec::new(),
            modules: BTreeMap::new(),
            cpp_bindings: Vec::new(),
            cpp_origins: BTreeMap::new(),
            proofs: Vec::new(),
        };
        let root = &graph.packages[&graph.root].directory;
        let result = project.load_module(
            &Loader {
                root,
                graph: Some(graph),
                provider,
                include_sidecars,
                cpp_cache,
            },
            &graph.root,
            module,
            None,
            None,
            &mut BTreeSet::new(),
        );
        (project, result.err().unwrap_or_default())
    }

    fn load_module(
        &mut self,
        loader: &Loader<'_>,
        package: &str,
        module: &str,
        single: Option<&Path>,
        import_site: Option<(usize, usize, &str)>,
        visiting: &mut BTreeSet<String>,
    ) -> Result<(), Failure> {
        let Loader {
            root,
            graph,
            provider,
            include_sidecars,
            cpp_cache,
        } = *loader;
        let key = module_key(package, module);
        if visiting.contains(&key) {
            return Err(format!("module import cycle involving '{module}'").into());
        }
        if self.modules.contains_key(&key) {
            return Ok(());
        }
        visiting.insert(key.clone());
        let source_root = graph
            .map(|graph| {
                let node = &graph.packages[package];
                node.directory.join(&node.manifest.package.source_root)
            })
            .unwrap_or_else(|| root.to_owned());
        let generated = graph.and_then(|graph| graph.packages[package].generated.get(module));
        let directory = generated
            .cloned()
            .unwrap_or_else(|| source_root.join(module.replace('.', "/")));
        let mut paths = if let Some(path) = single {
            vec![path.to_owned()]
        } else if generated.is_some() {
            vec![directory.join("generated.zeo")]
        } else {
            provider.files(&directory).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound
                    && let Some((file, offset, name)) = import_site
                {
                    let source = &self.sources[file];
                    return Failure::source(
                        Diagnostic::new(offset, format!("module '{name}' not found")).code("E0204"),
                        &source.path,
                        &source.text,
                    );
                }
                format!("{}: {e}", directory.display()).into()
            })?
        };
        paths.sort();
        let include_test_sources =
            include_sidecars && graph.is_some_and(|graph| package == graph.root);
        if !include_test_sources {
            paths.retain(|path| !is_sidecar(path));
        }
        let published = graph.filter(|_| generated.is_none()).and_then(|graph| {
            let node = &graph.packages[package];
            node.payload.as_ref().map(|payload| (node, payload))
        });
        if let Some((node, payload)) = published {
            let mut expected: Vec<_> = payload
                .iter()
                .filter(|(_, digest)| digest.as_str() != "directory")
                .map(|(name, _)| node.directory.join(name))
                .filter(|path| {
                    path.parent() == Some(directory.as_path())
                        && path.extension().is_some_and(|e| e == "zeo")
                        && (include_test_sources || !is_sidecar(path))
                })
                .collect();
            expected.sort();
            if paths != expected {
                return Err(format!(
                    "{}: locked package source membership changed during resolution; retry",
                    directory.display()
                )
                .into());
            }
        }
        if paths.is_empty()
            && !graph.is_some_and(|graph| {
                module.is_empty()
                    && (package != graph.root
                        || graph.packages[package].manifest.package.namespace.is_some())
            })
        {
            if let Some((file, offset, name)) = import_site {
                let source = &self.sources[file];
                return Err(Failure::source(
                    Diagnostic::new(offset, format!("module '{name}' has no .zeo files"))
                        .code("E0204"),
                    &source.path,
                    &source.text,
                ));
            }
            return Err(format!("{}: module has no .zeo files", directory.display()).into());
        }
        self.proofs.push(ModuleProof {
            module: key.clone(),
            directory: directory.clone(),
            members: paths.clone(),
            enumerate: single.is_none() && generated.is_none(),
            include_sidecars: include_test_sources,
        });
        let mut members = Vec::new();
        let mut failures = Failure::default();
        for path in paths {
            if failures.diagnostics.len() == crate::diagnostics::LIMIT {
                break;
            }
            let text = provider
                .read(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if let Some((node, payload)) = published {
                let relative = path
                    .strip_prefix(&node.directory)
                    .unwrap()
                    .to_str()
                    .ok_or("source path must be UTF-8")?
                    .replace('\\', "/");
                if payload.get(&relative) != Some(&crate::fingerprint::bytes(text.as_bytes())) {
                    return Err(format!(
                        "{}: locked package source integrity changed during resolution; retry",
                        path.display()
                    )
                    .into());
                }
            }
            crate::metrics::count("parser_invocations", 1);
            let (mut unit, errors) = syntax::parse_recover(&text);
            crate::metrics::count("parsed_source_files", 1);
            let invalid_syntax = !errors.is_empty();
            for error in errors {
                failures.append(Failure::source(error, &path, &text));
            }
            if !invalid_syntax {
                unit.imports.extend(package_namespace_imports(
                    &unit, &text, graph, package, provider,
                ));
                let package_root = graph
                    .map(|graph| graph.packages[package].directory.as_path())
                    .unwrap_or(root);
                let include_dirs = graph
                    .and_then(|graph| graph.packages[package].manifest.cpp.as_ref())
                    .map_or(&[][..], |cpp| cpp.include_dirs.as_slice());
                for import in &unit.cpp_imports {
                    let header =
                        String::from_utf8(syntax::decode_string(&import.header).unwrap()).unwrap();
                    if let Err(error) = crate::cpp_import::resolve_header(
                        package_root,
                        &path,
                        &header,
                        include_dirs,
                    ) {
                        failures.append(Failure::source(
                            Diagnostic::new(import.header.offset, error)
                                .end(import.header.end)
                                .code("E0205"),
                            &path,
                            &text,
                        ));
                    }
                }
                let c_include_dirs = graph
                    .and_then(|graph| graph.packages[package].manifest.c.as_ref())
                    .map_or(&[][..], |c| c.include_dirs.as_slice());
                for import in &unit.c_imports {
                    let header =
                        String::from_utf8(syntax::decode_string(&import.header).unwrap()).unwrap();
                    if let Err(error) = crate::c_import::resolve_header(
                        package_root,
                        &path,
                        &header,
                        c_include_dirs,
                    ) {
                        failures.append(Failure::source(
                            Diagnostic::new(import.header.offset, error)
                                .end(import.header.end)
                                .code("E0205"),
                            &path,
                            &text,
                        ));
                    }
                }
            }
            let mut aliases = BTreeMap::new();
            for alias in unit
                .imports
                .iter()
                .map(|import| &import.alias)
                .chain(unit.cpp_imports.iter().map(|import| &import.alias))
                .chain(unit.c_imports.iter().map(|import| &import.alias))
            {
                if invalid_syntax {
                    break;
                }
                if let Some(previous) = aliases.insert(&alias.text, alias.offset) {
                    failures.append(Failure::source(
                        Diagnostic::new(alias.offset, "duplicate import alias")
                            .code("E0202")
                            .local(previous, "first import alias declared here"),
                        &path,
                        &text,
                    ));
                }
            }
            let file = self.sources.len();
            let filename = path
                .file_name()
                .unwrap()
                .to_str()
                .ok_or("source filename must be UTF-8")?;
            let logical = format!("{key}/{filename}");
            self.sources.push(Source {
                editable: published.is_none() && generated.is_none(),
                wit_generated: generated.is_some_and(|directory| {
                    graph.is_some_and(|graph| {
                        graph.packages[package].wit_generated.as_ref() == Some(directory)
                    })
                }),
                c_backends: graph.map_or(CBackends::default(), |graph| {
                    let manifest = &graph.packages[package].manifest;
                    CBackends {
                        host: manifest.has_c_backend(crate::config::Platform::Host),
                        component: manifest.has_c_backend(crate::config::Platform::Wasm32Wasip3),
                    }
                }),
                path,
                logical,
                module: key.clone(),
                text,
                unit,
                imports: BTreeMap::new(),
            });
            members.push(file);
        }
        if !failures.diagnostics.is_empty() {
            return Err(failures);
        }
        for &file in &members {
            for import in self.sources[file].unit.cpp_imports.clone() {
                self.load_cpp_import(root, graph, package, file, &import, cpp_cache)?;
            }
            for import in self.sources[file].unit.c_imports.clone() {
                self.load_c_import(root, graph, package, file, &import)?;
            }
            let imports: Vec<_> = self.sources[file]
                .unit
                .imports
                .iter()
                .map(|i| (i.path.text.clone(), i.path.offset, i.alias.text.clone()))
                .collect();
            for (name, offset, alias) in imports {
                if self.sources[file].imports.contains_key(&alias) {
                    continue;
                }
                let (first, rest) = name.split_once('.').unwrap_or((&name, ""));
                let dependency =
                    graph.and_then(|graph| graph.packages[package].dependencies.get(first));
                let self_namespace = graph.is_some_and(|graph| {
                    graph.packages[package]
                        .manifest
                        .package
                        .namespace
                        .as_deref()
                        == Some(first)
                });
                let builtin_std = first == "std" && dependency.is_none() && !self_namespace;
                let (import_package, import_module) = if let Some(dependency) = dependency {
                    (dependency.as_str(), rest)
                } else if builtin_std && rest.is_empty() {
                    self.sources[file]
                        .imports
                        .insert(alias, "builtin:std".into());
                    continue;
                } else if builtin_std || self_namespace {
                    (package, rest)
                } else {
                    (package, name.as_str())
                };
                let intrinsic_package = builtin_std
                    || graph.is_some_and(|graph| {
                        let name = &graph.packages[import_package].manifest.package.name;
                        (first == "core" && name == "zeo-core")
                            || (first == "std" && name == "zeo-std")
                    });
                if intrinsic_package
                    && crate::intrinsics::is_namespace(import_module)
                    && (graph.is_none()
                        || graph.is_some_and(|graph| {
                            let imported = &graph.packages[import_package];
                            let directory = imported
                                .directory
                                .join(&imported.manifest.package.source_root)
                                .join(import_module);
                            !loader
                                .provider
                                .files(&directory)
                                .is_ok_and(|files| !files.is_empty())
                        }))
                {
                    self.sources[file]
                        .imports
                        .insert(alias, format!("builtin:{import_module}"));
                    continue;
                }
                self.sources[file]
                    .imports
                    .insert(alias, module_key(import_package, import_module));
                if import_package == package && import_module == module {
                    continue;
                }
                self.load_module(
                    loader,
                    import_package,
                    import_module,
                    None,
                    Some((file, offset, &name)),
                    visiting,
                )
                .map_err(|mut failure| {
                    for diagnostic in &mut failure.diagnostics {
                        if !diagnostic.primary.as_ref().is_some_and(|primary| {
                            primary.path == self.sources[file].path.to_string_lossy()
                                && primary.byte_start == offset
                        }) {
                            diagnostic
                                .related
                                .push(self.sources[file].label(offset, "imported here"));
                        }
                    }
                    failure
                })?;
            }
        }
        visiting.remove(&key);
        self.modules.insert(key, members);
        Ok(())
    }

    fn load_c_import(
        &mut self,
        root: &Path,
        graph: Option<&crate::packages::Graph>,
        package: &str,
        file: usize,
        import: &syntax::CImport,
    ) -> Result<(), Failure> {
        let source = &self.sources[file];
        let package_root = graph
            .map(|graph| graph.packages[package].directory.as_path())
            .unwrap_or(root);
        let settings = graph.and_then(|graph| graph.packages[package].manifest.c.as_ref());
        let header_name =
            String::from_utf8(syntax::decode_string(&import.header).unwrap()).unwrap();
        let header = crate::c_import::resolve_header(
            package_root,
            &source.path,
            &header_name,
            settings.map_or(&[][..], |c| c.include_dirs.as_slice()),
        )
        .map_err(|error| {
            source.diagnostic(Diagnostic::new(import.header.offset, error).code("E0205"))
        })?;
        let mut args = Vec::new();
        if let Some(settings) = settings {
            args.extend(
                settings
                    .include_dirs
                    .iter()
                    .map(|directory| format!("-I{}", package_root.join(directory).display())),
            );
            args.extend(
                settings
                    .defines
                    .iter()
                    .map(|(name, value)| format!("-D{name}={value}")),
            );
        }
        let names = import
            .selections
            .iter()
            .map(|selection| (selection.name.text.clone(), selection.macro_constant))
            .collect::<Vec<_>>();
        let declarations = crate::c_import::inspect(&header, &names, &args).map_err(|error| {
            let offset = import
                .selections
                .iter()
                .find(|selection| {
                    error.starts_with(&format!("selection '{}':", selection.name.text))
                })
                .map_or(import.alias.offset, |selection| selection.name.offset);
            source.diagnostic(
                Diagnostic::new(offset, format!("C import failed: {error}")).code("E0205"),
            )
        })?;
        let mut generated = String::new();
        let mut symbols = BTreeMap::new();
        let mut origins = BTreeMap::new();
        let mut imported = BTreeSet::new();
        for (selection, declaration) in import.selections.iter().zip(declarations) {
            let name = selection
                .alias
                .as_ref()
                .map_or(selection.name.text.as_str(), |alias| alias.text.as_str());
            if !imported.insert(name.to_owned()) {
                return Err(source.diagnostic(
                    Diagnostic::new(
                        selection.name.offset,
                        format!("duplicate C import name '{name}'"),
                    )
                    .code("E0202"),
                ));
            }
            if let Some(parameters) = declaration.parameters {
                let parameters = parameters
                    .into_iter()
                    .map(|(name, ty)| format!("{name}: {ty}"))
                    .collect::<Vec<_>>();
                generated.push_str(&format!(
                    "pub extern C fn {name}({}) -> {};\n",
                    parameters.join(", "),
                    declaration.zeo_type
                ));
                symbols.insert(name.to_owned(), declaration.name);
            } else {
                generated.push_str(&format!("pub const {name}: {};\n", declaration.zeo_type));
            }
            origins.insert(name.to_owned(), declaration.location);
        }
        let (mut unit, errors) = syntax::parse_recover(&generated);
        if let Some(error) = errors.first() {
            return Err(source.diagnostic(
                Diagnostic::new(
                    import.alias.offset,
                    format!("generated C interface is invalid: {}", error.message),
                )
                .code("E0205"),
            ));
        }
        for function in &mut unit.functions {
            function.link_name = symbols.get(&function.name.text).cloned();
        }
        let key = module_key(
            package,
            &format!(
                "c_{}",
                &crate::fingerprint::bytes(
                    format!("{}\0{}", source.path.display(), import.alias.offset).as_bytes()
                )[..24]
            ),
        );
        let generated_file = self.sources.len();
        for (name, origin) in origins {
            self.cpp_origins.insert((generated_file, name), origin);
        }
        self.sources.push(Source {
            editable: false,
            wit_generated: false,
            c_backends: CBackends::default(),
            path: source.path.with_extension("c-generated.zeo"),
            logical: format!("{key}/generated.zeo"),
            module: key.clone(),
            text: generated,
            unit,
            imports: BTreeMap::new(),
        });
        self.modules.insert(key.clone(), vec![generated_file]);
        self.sources[file]
            .imports
            .insert(import.alias.text.clone(), key.clone());
        self.sources[file].unit.imports.push(syntax::Import {
            path: syntax::Token {
                text: key,
                offset: import.alias.offset,
                end: import.alias.end,
            },
            alias: import.alias.clone(),
        });
        Ok(())
    }

    fn load_cpp_import(
        &mut self,
        root: &Path,
        graph: Option<&crate::packages::Graph>,
        package: &str,
        file: usize,
        import: &syntax::CppImport,
        cpp_cache: Option<&Path>,
    ) -> Result<(), Failure> {
        let source = &self.sources[file];
        let cpp = graph.and_then(|graph| graph.packages[package].manifest.cpp.as_ref());
        let package_root = graph
            .map(|graph| graph.packages[package].directory.as_path())
            .unwrap_or(root);
        let header_name =
            String::from_utf8(syntax::decode_string(&import.header).unwrap()).unwrap();
        let header = crate::cpp_import::resolve_header(
            package_root,
            &source.path,
            &header_name,
            cpp.map_or(&[][..], |settings| settings.include_dirs.as_slice()),
        )
        .map_err(|error| {
            source.diagnostic(Diagnostic::new(import.header.offset, error).code("E0205"))
        })?;
        let mut args = vec![format!(
            "-std={}",
            cpp.map_or("c++17", |settings| settings.language_standard.as_str())
        )];
        if let Some(cpp) = cpp {
            args.extend(
                cpp.include_dirs
                    .iter()
                    .map(|directory| format!("-I{}", package_root.join(directory).display())),
            );
            args.extend(
                cpp.defines
                    .iter()
                    .map(|(name, value)| format!("-D{name}={value}")),
            );
        }
        let usages = if import.selections.is_empty() {
            let tokens = syntax::lex(&source.text).map_err(|error| source.diagnostic(error))?;
            tokens
                .windows(3)
                .filter(|tokens| tokens[0].text == import.alias.text && tokens[1].text == ".")
                .map(|tokens| tokens[2].clone())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let names = import
            .selections
            .iter()
            .map(|selection| {
                if selection.macro_constant {
                    format!("macro {}", selection.name.text)
                } else {
                    selection.name.text.clone()
                }
            })
            .collect::<Vec<_>>();
        let inferred = import.selections.is_empty();
        let names = if inferred {
            usages
                .iter()
                .map(|token| token.text.clone())
                .collect::<Vec<_>>()
        } else {
            names
        };
        let inspected = if let Some(cpp_cache) = cpp_cache {
            if inferred {
                crate::cpp_import::inspect_inferred_cached(&header, &names, &args, cpp_cache)
            } else {
                crate::cpp_import::inspect_cached(&header, &names, &args, cpp_cache)
            }
        } else if inferred {
            crate::cpp_import::inspect_inferred(&header, &names, &args)
        } else {
            crate::cpp_import::inspect(&header, &names, &args).map(|declarations| {
                crate::cpp_import::CachedDeclarations {
                    declarations,
                    names: names.clone(),
                    identity: String::new(),
                }
            })
        }
        .map_err(|error| {
            let offset = import
                .selections
                .iter()
                .find(|selection| {
                    error.starts_with(&format!(
                        "selection '{}':",
                        if selection.macro_constant {
                            format!("macro {}", selection.name.text)
                        } else {
                            selection.name.text.clone()
                        }
                    ))
                })
                .map_or(import.alias.offset, |selection| selection.name.offset);
            source.diagnostic(
                Diagnostic::new(offset, format!("C++ import failed: {error}")).code("E0205"),
            )
        })?;
        let selections = if inferred {
            inspected
                .names
                .iter()
                .map(|name| {
                    let (macro_constant, name) = name
                        .strip_prefix("macro ")
                        .map_or((false, name.as_str()), |name| (true, name));
                    let leaf = name.rsplit("::").next().unwrap_or(name);
                    let token = usages
                        .iter()
                        .find(|token| {
                            token.text == leaf || token.text.starts_with(&format!("{leaf}_"))
                        })
                        .cloned()
                        .unwrap_or_else(|| import.alias.clone());
                    syntax::CppSelection {
                        name: syntax::Token {
                            text: name.to_owned(),
                            ..token
                        },
                        alias: None,
                        macro_constant,
                    }
                })
                .collect::<Vec<_>>()
        } else {
            import.selections.clone()
        };
        let declarations = inspected.declarations;
        let import_digest = inspected.identity;
        let class_names = selections
            .iter()
            .zip(&declarations)
            .filter(|(_, declaration)| {
                matches!(declaration, crate::cpp_import::Declaration::Class(_))
            })
            .map(|(selection, _)| {
                (
                    selection.name.text.clone(),
                    selection.alias.as_ref().map_or_else(
                        || selection.name.text.rsplit("::").next().unwrap().to_owned(),
                        |alias| alias.text.clone(),
                    ),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut generated = String::new();
        let mut symbols = BTreeMap::new();
        let mut imported_names = BTreeSet::new();
        let mut unsafe_wrappers = BTreeSet::new();
        let mut has_cpp_error = false;
        let mut bindings = Vec::new();
        let mut origin_names = BTreeMap::new();
        for (selection, declaration) in selections.iter().zip(declarations) {
            if let crate::cpp_import::Declaration::Field(field) = &declaration {
                let owner = class_names.get(&field.class).ok_or_else(|| {
                    source.diagnostic(
                        Diagnostic::new(
                            selection.name.offset,
                            format!("import C++ class '{}' alongside its field", field.class),
                        )
                        .code("E0205"),
                    )
                })?;
                let field_name = selection
                    .alias
                    .as_ref()
                    .map_or(field.name.as_str(), |alias| alias.text.as_str());
                let context = crate::cpp_import::ClassContext {
                    header: &header,
                    cxx_name: &field.class,
                    zeo_name: owner,
                    include_dirs: cpp.map_or_else(Vec::new, |settings| {
                        settings
                            .include_dirs
                            .iter()
                            .map(|directory| package_root.join(directory))
                            .collect()
                    }),
                    standard: cpp.map_or("c++17", |settings| settings.language_standard.as_str()),
                    defines: cpp.map_or_else(BTreeMap::new, |settings| settings.defines.clone()),
                    import_digest: &import_digest,
                };
                let rendered = crate::cpp_import::render_field(field, &context, field_name)
                    .map_err(|error| {
                        source
                            .diagnostic(Diagnostic::new(selection.name.offset, error).code("E0205"))
                    })?;
                generated.push_str(&rendered.source);
                symbols.extend(rendered.symbols);
                unsafe_wrappers.extend(rendered.unsafe_wrappers);
                for binding in &rendered.bindings {
                    origin_names.insert(binding.function.name.clone(), field.location.clone());
                }
                bindings.extend(rendered.bindings);
                continue;
            }
            if let crate::cpp_import::Declaration::Constant(constant) = &declaration {
                let name = selection.alias.as_ref().map_or_else(
                    || selection.name.text.rsplit("::").next().unwrap().to_owned(),
                    |alias| alias.text.clone(),
                );
                if !imported_names.insert(name.clone()) {
                    return Err(source.diagnostic(
                        Diagnostic::new(
                            selection.name.offset,
                            format!("duplicate C++ import name '{name}'"),
                        )
                        .code("E0202"),
                    ));
                }
                let ty = crate::cpp_import::zeo_type(&constant.ty).map_err(|error| {
                    source.diagnostic(Diagnostic::new(selection.name.offset, error).code("E0205"))
                })?;
                generated.push_str(&format!("pub const {name}: {ty} = {};\n", constant.value));
                origin_names.insert(name, constant.location.clone());
                continue;
            }
            let crate::cpp_import::Declaration::Functions(functions) = declaration else {
                let crate::cpp_import::Declaration::Class(class) = declaration else {
                    unreachable!()
                };
                let name = selection.alias.as_ref().map_or_else(
                    || selection.name.text.rsplit("::").next().unwrap().to_owned(),
                    |alias| alias.text.clone(),
                );
                let context = crate::cpp_import::ClassContext {
                    header: &header,
                    cxx_name: &selection.name.text,
                    zeo_name: &name,
                    include_dirs: cpp.map_or_else(Vec::new, |settings| {
                        settings
                            .include_dirs
                            .iter()
                            .map(|directory| package_root.join(directory))
                            .collect()
                    }),
                    standard: cpp.map_or("c++17", |settings| settings.language_standard.as_str()),
                    defines: cpp.map_or_else(BTreeMap::new, |settings| settings.defines.clone()),
                    import_digest: &import_digest,
                };
                let rendered =
                    crate::cpp_import::render_class(&class, &context).map_err(|error| {
                        source
                            .diagnostic(Diagnostic::new(selection.name.offset, error).code("E0205"))
                    })?;
                if !imported_names.insert(name.clone()) {
                    return Err(source.diagnostic(
                        Diagnostic::new(selection.name.offset, "duplicate C++ import name")
                            .code("E0202"),
                    ));
                }
                if rendered.needs_error && !has_cpp_error {
                    generated.push_str("pub enum CppError { AllocationFailure, StandardException, UnknownException }\n");
                    has_cpp_error = true;
                }
                generated.push_str(&rendered.source);
                symbols.extend(rendered.symbols);
                unsafe_wrappers.extend(rendered.unsafe_wrappers);
                for binding in &rendered.bindings {
                    let suffix = match binding.operation.as_ref().unwrap() {
                        crate::cpp_import::ClassOperation::Constructor(_) => "new",
                        crate::cpp_import::ClassOperation::Method { name, .. } => name,
                        crate::cpp_import::ClassOperation::Release(_) => "release",
                        crate::cpp_import::ClassOperation::FieldGet { .. }
                        | crate::cpp_import::ClassOperation::FieldSet { .. } => unreachable!(),
                    };
                    origin_names.insert(
                        format!("{name}_{suffix}"),
                        binding.function.location.clone(),
                    );
                }
                bindings.extend(rendered.bindings);
                continue;
            };
            if functions.len() != 1 {
                return Err(source.diagnostic(
                    Diagnostic::new(
                        selection.name.offset,
                        "C++ overloads need explicit binding support",
                    )
                    .code("E0205"),
                ));
            }
            let function = &functions[0];
            let name = selection.alias.as_ref().map_or_else(
                || selection.name.text.rsplit("::").next().unwrap().to_owned(),
                |alias| alias.text.clone(),
            );
            let symbol = format!(
                "zcpp_{}",
                &crate::fingerprint::bytes(
                    format!("{}\0{}", header.display(), selection.name.text).as_bytes()
                )[..24]
            );
            if !imported_names.insert(name.clone()) {
                return Err(source.diagnostic(
                    Diagnostic::new(
                        selection.name.offset,
                        format!("duplicate C++ import name '{name}'"),
                    )
                    .code("E0202"),
                ));
            }
            let names = crate::cpp_import::zeo_parameter_names(function, false);
            let parameters = function
                .parameters
                .iter()
                .zip(&names)
                .map(|(ty, name)| crate::cpp_import::zeo_type(ty).map(|ty| format!("{name}: {ty}")))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| {
                    source.diagnostic(Diagnostic::new(selection.name.offset, error))
                })?;
            let result = crate::cpp_import::zeo_type(&function.result).map_err(|error| {
                source.diagnostic(Diagnostic::new(selection.name.offset, error))
            })?;
            if function.may_throw {
                if !has_cpp_error {
                    generated.push_str("pub enum CppError { AllocationFailure, StandardException, UnknownException }\n");
                    has_cpp_error = true;
                }
                let suffix = symbol.trim_start_matches("zcpp_");
                let outcome = format!("CppOutcome_{suffix}");
                let raw = format!("raw_{suffix}");
                let value_field = if result == "void" {
                    String::new()
                } else {
                    format!(", pub value: {result}")
                };
                generated.push_str(&format!(
                    "repr(C) struct {outcome} {{ pub error: i32{value_field} }}\nextern C fn {raw}({}) -> {outcome};\n",
                    parameters.join(", ")
                ));
                let arguments = names.join(", ");
                let success = if result == "void" {
                    "Result.Ok".to_owned()
                } else {
                    "Result.Ok(outcome.value)".to_owned()
                };
                generated.push_str(&format!(
                    "pub fn {name}({}) -> Result<{result}, CppError> {{ unsafe {{ const outcome = {raw}({arguments}); if outcome.error == 0 {{ return {success}; }} if outcome.error == 1 {{ return Result.Err(CppError.AllocationFailure); }} if outcome.error == 2 {{ return Result.Err(CppError.StandardException); }} return Result.Err(CppError.UnknownException); }} }}\n",
                    parameters.join(", ")
                ));
                symbols.insert(raw, symbol.clone());
                unsafe_wrappers.insert(name.clone());
            } else {
                generated.push_str(&format!(
                    "pub extern C fn {name}({}) -> {result};\n",
                    parameters.join(", ")
                ));
                symbols.insert(name.clone(), symbol.clone());
            }
            bindings.push(crate::cpp_import::Binding {
                header: header.clone(),
                cxx_name: selection.name.text.clone(),
                link_name: symbol,
                function: function.clone(),
                include_dirs: cpp.map_or_else(Vec::new, |settings| {
                    settings
                        .include_dirs
                        .iter()
                        .map(|directory| package_root.join(directory))
                        .collect()
                }),
                standard: cpp.map_or_else(
                    || "c++17".to_owned(),
                    |settings| settings.language_standard.clone(),
                ),
                defines: cpp.map_or_else(BTreeMap::new, |settings| settings.defines.clone()),
                operation: None,
                import_digest: import_digest.clone(),
            });
            origin_names.insert(name, function.location.clone());
        }
        let (mut unit, errors) = syntax::parse_recover(&generated);
        if let Some(error) = errors.first() {
            return Err(source.diagnostic(
                Diagnostic::new(
                    import.alias.offset,
                    format!("generated C++ interface is invalid: {}", error.message),
                )
                .code("E0205"),
            ));
        }
        for function in &mut unit.functions {
            function.link_name = symbols.get(&function.name.text).cloned();
            function.unsafe_call = unsafe_wrappers.contains(&function.name.text);
        }
        let key = module_key(
            package,
            &format!(
                "cpp_{}",
                &crate::fingerprint::bytes(
                    format!("{}\0{}", source.path.display(), import.alias.offset).as_bytes()
                )[..24]
            ),
        );
        let generated_file = self.sources.len();
        for (name, origin) in origin_names {
            self.cpp_origins.insert((generated_file, name), origin);
        }
        let needs_std = generated.contains("use std;");
        self.sources.push(Source {
            editable: false,
            wit_generated: false,
            c_backends: CBackends::default(),
            path: source.path.with_extension("cpp-generated.zeo"),
            logical: format!("{key}/generated.zeo"),
            module: key.clone(),
            text: generated,
            unit,
            imports: if needs_std {
                BTreeMap::from([("std".into(), "builtin:std".into())])
            } else {
                BTreeMap::new()
            },
        });
        self.modules.insert(key.clone(), vec![generated_file]);
        self.sources[file]
            .imports
            .insert(import.alias.text.clone(), key.clone());
        self.sources[file].unit.imports.push(syntax::Import {
            path: syntax::Token {
                text: key,
                offset: import.alias.offset,
                end: import.alias.end,
            },
            alias: import.alias.clone(),
        });
        self.cpp_bindings.extend(bindings);
        Ok(())
    }
}

fn package_namespace_imports(
    unit: &syntax::Unit,
    source: &str,
    graph: Option<&crate::packages::Graph>,
    package: &str,
    provider: &dyn SourceProvider,
) -> Vec<syntax::Import> {
    let Some(graph) = graph else {
        return Vec::new();
    };
    let namespaces: Vec<_> = unit
        .imports
        .iter()
        .filter(|import| {
            graph.packages[package]
                .dependencies
                .contains_key(&import.path.text)
                || graph.packages[package]
                    .manifest
                    .package
                    .namespace
                    .as_deref()
                    == Some(import.path.text.as_str())
        })
        .collect();
    if namespaces.is_empty() {
        return Vec::new();
    }
    let Ok(tokens) = syntax::lex(source) else {
        return Vec::new();
    };
    let mut imports = BTreeMap::new();
    for namespace in namespaces {
        let dependency_id = graph.packages[package]
            .dependencies
            .get(&namespace.path.text)
            .map_or(package, String::as_str);
        let dependency = &graph.packages[dependency_id];
        let source_root = dependency
            .directory
            .join(&dependency.manifest.package.source_root);
        for (index, token) in tokens.iter().enumerate() {
            if token.text != namespace.alias.text {
                continue;
            }
            let mut components = Vec::new();
            let mut cursor = index;
            while tokens.get(cursor + 1).is_some_and(|next| next.text == ".")
                && tokens
                    .get(cursor + 2)
                    .is_some_and(|next| syntax::is_identifier(&next.text))
            {
                cursor += 2;
                components.push(&tokens[cursor]);
            }
            if components.len() < 2 {
                continue;
            }
            if matches!(namespace.path.text.as_str(), "core" | "std")
                && ((namespace.path.text == "core"
                    && dependency.manifest.package.name == "zeo-core")
                    || (namespace.path.text == "std"
                        && dependency.manifest.package.name == "zeo-std"))
                && crate::intrinsics::is_builtin_path(&format!(
                    "{}.{}",
                    components[0].text, components[1].text
                ))
            {
                continue;
            }
            let module_length = (1..components.len())
                .rev()
                .find(|&length| {
                    let module = components[..length]
                        .iter()
                        .map(|part| part.text.as_str())
                        .collect::<Vec<_>>()
                        .join(".");
                    if dependency.generated.contains_key(&module) {
                        return true;
                    }
                    let directory = source_root.join(module.replace('.', "/"));
                    provider
                        .files(&directory)
                        .is_ok_and(|files| !files.is_empty())
                })
                .unwrap_or(components.len() - 1);
            let module = components[..module_length]
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>()
                .join(".");
            let alias = format!("{}.{}", namespace.alias.text, module);
            imports
                .entry(alias.clone())
                .or_insert_with(|| syntax::Import {
                    path: syntax::Token {
                        text: format!("{}.{}", namespace.path.text, module),
                        offset: token.offset,
                        end: components[module_length - 1].end,
                    },
                    alias: syntax::Token {
                        text: alias,
                        offset: token.offset,
                        end: components[module_length - 1].end,
                    },
                });
        }
    }
    imports.into_values().collect()
}

pub fn symbol(identity: &str) -> String {
    crate::identity::generated_symbol(identity)
}

fn module_key(package: &str, module: &str) -> String {
    if package.is_empty() {
        module.into()
    } else {
        format!("{package}:{module}")
    }
}

fn is_sidecar(path: &Path) -> bool {
    path.file_stem()
        .is_some_and(|stem| stem.to_string_lossy().ends_with("_test"))
}

fn stable_path(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| error.to_string())
}

fn display_path(input: Input<'_>, validation_path: &Path) -> Option<PathBuf> {
    let Input::Source(input) = input else {
        return Some(validation_path.to_owned());
    };
    let input_is_directory = Disk.is_dir(input);
    if !input_is_directory && stable_path(input).ok()?.as_path() == validation_path {
        return Some(input.to_owned());
    }
    let root = if input_is_directory {
        input
    } else {
        input
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    };
    let relative = validation_path.strip_prefix(stable_path(root).ok()?).ok()?;
    Some(root.join(relative))
}

pub fn visible(
    project: &Project,
    caller: usize,
    owner: usize,
    name: &syntax::Token,
    visibility: syntax::Visibility,
    requested: &str,
) -> bool {
    let source = &project.sources[caller];
    let target = &project.sources[owner];
    if let Some((alias, item)) = requested.rsplit_once('.') {
        visibility == syntax::Visibility::Public
            && item == name.text
            && source.imports.get(alias) == Some(&target.module)
    } else {
        requested == name.text
            && source.module == target.module
            && (visibility != syntax::Visibility::Private
                || caller == owner
                || paired_unit_test(project, caller, owner))
    }
}

pub(crate) fn paired_unit_test(project: &Project, caller: usize, owner: usize) -> bool {
    let test = &project.sources[caller];
    let implementation = &project.sources[owner];
    test.module == implementation.module
        && test.path.parent() == implementation.path.parent()
        && test
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_suffix("_test"))
            .filter(|stem| !stem.is_empty() && !stem.ends_with("_test"))
            .is_some_and(|stem| {
                implementation
                    .path
                    .file_name()
                    .is_some_and(|name| name == std::ffi::OsStr::new(&format!("{stem}.zeo")))
            })
}

use super::snapshot::{Input, ModuleProof};
use super::source::{Disk, SourceProvider, is_sidecar, module_key};
use super::{CBackends, Project, Source};
use crate::diagnostics::Failure;
use crate::syntax::{self, Diagnostic};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const PARSED_AST_SCHEMA: &str = "zeo-parsed-ast-v1";

#[derive(Clone)]
pub(crate) struct ParseCache {
    pub(crate) root: std::path::PathBuf,
    pub(crate) compiler: String,
    pub(crate) pinned:
        Option<std::sync::Arc<std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>>>,
}

impl ParseCache {
    fn pin(&self, path: &Path) {
        if let Some(pinned) = &self.pinned
            && let Ok(mut guard) = pinned.lock()
        {
            guard.insert(path.to_path_buf());
        }
    }

    fn key(&self, text: &str) -> String {
        let mut hasher = crate::codec::Hasher::new();
        hasher.update(PARSED_AST_SCHEMA.as_bytes());
        hasher.update(&[0]);
        hasher.update(self.compiler.as_bytes());
        hasher.update(&[0]);
        hasher.update(text.as_bytes());
        hasher.finish()
    }

    fn load(&self, text: &str) -> Option<syntax::Unit> {
        let path = self.root.join(format!("{}.bin", self.key(text)));
        let bytes = std::fs::read(&path).ok()?;
        let Some((schema, digest, payload)) = crate::cache::decode_envelope(&bytes) else {
            let _ = std::fs::remove_file(&path);
            return None;
        };
        if schema != PARSED_AST_SCHEMA || crate::fingerprint::bytes(payload) != digest {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        if let Ok(unit) = crate::codec::from_slice(payload) {
            self.pin(&path);
            Some(unit)
        } else {
            let _ = std::fs::remove_file(&path);
            None
        }
    }

    fn store(&self, text: &str, unit: &syntax::Unit) {
        let Ok(payload) = crate::codec::to_vec(unit) else {
            return;
        };
        let path = self.root.join(format!("{}.bin", self.key(text)));
        let envelope = crate::cache::encode_envelope(PARSED_AST_SCHEMA, &payload);
        if crate::cache::publish_cached(&path, &envelope).is_ok() {
            self.pin(&path);
        }
    }
}

fn parse_unit(text: &str, parse_cache: Option<&ParseCache>) -> (syntax::Unit, Vec<Diagnostic>) {
    if let Some(cache) = parse_cache
        && let Some(unit) = cache.load(text)
    {
        crate::metrics::count("parsed_ast_hits", 1);
        return (unit, Vec::new());
    }
    crate::metrics::count("parser_invocations", 1);
    let (unit, errors) = syntax::parse_recover(text);
    crate::metrics::count("parsed_source_files", 1);
    if errors.is_empty()
        && let Some(cache) = parse_cache
    {
        cache.store(text, &unit);
    }
    (unit, errors)
}

struct Loader<'a> {
    root: &'a Path,
    graph: Option<&'a crate::packages::Graph>,
    provider: &'a dyn SourceProvider,
    include_sidecars: bool,
    skip_foreign_imports: bool,
    cpp_cache: Option<&'a Path>,
    parse_cache: Option<&'a ParseCache>,
}

impl Project {
    pub(crate) fn load_input(
        input: Input<'_>,
        cpp_cache: Option<&Path>,
        parse_cache: Option<&ParseCache>,
    ) -> Result<Self, Failure> {
        match input {
            Input::Source(path) => {
                let (project, failure) =
                    Self::capture_with_cache(path, &Disk, cpp_cache, parse_cache);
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
                    (cpp_cache, parse_cache),
                    false,
                );
                if failure.diagnostics.is_empty() {
                    Ok(project)
                } else {
                    Err(failure)
                }
            }
        }
    }

    pub(crate) fn parse_cached(&mut self, parse_cache: Option<&ParseCache>) -> Result<(), Failure> {
        let mut failures = Failure::default();
        for source in &mut self.sources {
            let (unit, errors) = parse_unit(&source.text, parse_cache);
            for error in errors {
                failures.append(source.diagnostic(error));
            }
            source.unit = unit;
        }
        if failures.diagnostics.is_empty() {
            Ok(())
        } else {
            Err(failures)
        }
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
        Self::capture_with_cache(input, provider, None, None)
    }

    fn capture_with_cache(
        input: &Path,
        provider: &dyn SourceProvider,
        cpp_cache: Option<&Path>,
        parse_cache: Option<&ParseCache>,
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
            settings: crate::comptime::config::Settings::default(),
            kind: crate::config::ArtifactKind::default(),
            entry: String::new(),
            test_entry: None,
            test_harness: Vec::new(),
            sources: Vec::new(),
            modules: BTreeMap::new(),
            cpp_bindings: Vec::new(),
            cpp_method_errors: BTreeMap::new(),
            cpp_selections: BTreeMap::new(),
            cpp_exception_origins: BTreeMap::new(),
            cpp_origins: BTreeMap::new(),
            proofs: Vec::new(),
        };
        let result = project.load_module(
            &Loader {
                root,
                graph: None,
                provider,
                include_sidecars: false,
                skip_foreign_imports: false,
                cpp_cache,
                parse_cache,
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
        let mut failure = result.err().unwrap_or_default();
        if failure.diagnostics.is_empty()
            && !project.cpp_bindings.is_empty()
            && let Err(error) = crate::cpp_import::group_adapters(&project.cpp_bindings)
        {
            failure.append(Failure::from(error));
        }
        (project, failure)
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
        Self::capture_target_with_cache(
            graph,
            module,
            provider,
            include_sidecars,
            (None, None),
            false,
        )
    }

    pub(crate) fn capture_target_sources_only(
        graph: &crate::packages::Graph,
        module: &str,
        provider: &dyn SourceProvider,
        include_sidecars: bool,
    ) -> (Self, Failure) {
        Self::capture_target_with_cache(
            graph,
            module,
            provider,
            include_sidecars,
            (None, None),
            true,
        )
    }

    fn capture_target_with_cache(
        graph: &crate::packages::Graph,
        module: &str,
        provider: &dyn SourceProvider,
        include_sidecars: bool,
        caches: (Option<&Path>, Option<&ParseCache>),
        skip_foreign_imports: bool,
    ) -> (Self, Failure) {
        let (cpp_cache, parse_cache) = caches;
        let mut project = Self {
            symbols: None,
            settings: crate::comptime::config::Settings::default(),
            kind: crate::config::ArtifactKind::default(),
            entry: module_key(&graph.root, module),
            test_entry: None,
            test_harness: Vec::new(),
            sources: Vec::new(),
            modules: BTreeMap::new(),
            cpp_bindings: Vec::new(),
            cpp_method_errors: BTreeMap::new(),
            cpp_selections: BTreeMap::new(),
            cpp_exception_origins: BTreeMap::new(),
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
                skip_foreign_imports,
                cpp_cache,
                parse_cache,
            },
            &graph.root,
            module,
            None,
            None,
            &mut BTreeSet::new(),
        );
        let mut failure = result.err().unwrap_or_default();
        if !skip_foreign_imports
            && failure.diagnostics.is_empty()
            && !project.cpp_bindings.is_empty()
            && let Err(error) = crate::cpp_import::group_adapters(&project.cpp_bindings)
        {
            failure.append(Failure::from(error));
        }
        (project, failure)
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
            skip_foreign_imports,
            cpp_cache,
            parse_cache: _,
        } = *loader;
        let key = module_key(package, module);
        if visiting.contains(&key) {
            return Err(format!("module import cycle involving '{module}'").into());
        }
        if self.modules.contains_key(&key) {
            return Ok(());
        }
        visiting.insert(key.clone());
        let source_root = graph.map_or_else(
            || root.to_owned(),
            |graph| {
                let node = &graph.packages[package];
                node.directory.join(&node.manifest.package.source_root)
            },
        );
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
                    .map_err(|_| {
                        format!(
                            "{}: source outside package directory {}",
                            path.display(),
                            node.directory.display()
                        )
                    })?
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
            let (mut unit, errors) = parse_unit(&text, loader.parse_cache);
            let invalid_syntax = !errors.is_empty();
            for error in errors {
                failures.append(Failure::source(error, &path, &text));
            }
            if !invalid_syntax {
                unit.imports
                    .extend(super::source::package_namespace_imports(
                        &unit, &text, graph, package, provider,
                    ));
            }
            if !invalid_syntax && !skip_foreign_imports {
                let package_root =
                    graph.map_or(root, |graph| graph.packages[package].directory.as_path());
                let include_dirs = graph
                    .and_then(|graph| graph.packages[package].manifest.cpp.as_ref())
                    .map_or(&[][..], |cpp| cpp.include_dirs.as_slice());
                for import in &unit.cpp_imports {
                    let header = match syntax::decode_utf8_string(&import.header, "C++ header") {
                        Ok(header) => header,
                        Err(error) => {
                            failures.append(Failure::source(error.code("E0205"), &path, &text));
                            continue;
                        }
                    };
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
                let c_options = graph
                    .and_then(|graph| graph.packages[package].manifest.c_options(package_root));
                let c_include_dirs = c_options
                    .as_ref()
                    .map_or(&[][..], |c| c.include_dirs.as_slice());
                for import in &unit.c_imports {
                    let header = match syntax::decode_utf8_string(&import.header, "C header") {
                        Ok(header) => header,
                        Err(error) => {
                            failures.append(Failure::source(error.code("E0205"), &path, &text));
                            continue;
                        }
                    };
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
                cpp_generated: false,
                c_import_labels: BTreeMap::new(),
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
            if !skip_foreign_imports {
                for import in self.sources[file].unit.cpp_imports.clone() {
                    self.load_cpp_import(root, graph, package, file, &import, cpp_cache)?;
                }
                for import in self.sources[file].unit.c_imports.clone() {
                    self.load_c_import(root, graph, package, file, &import)?;
                }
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
                let (import_package, import_module) = if let Some(dependency) = dependency {
                    (dependency.as_str(), rest)
                } else if self_namespace {
                    (package, rest)
                } else if first == "intrinsic" {
                    let namespace = if rest.is_empty() {
                        "intrinsic"
                    } else if crate::intrinsics::is_namespace(rest) {
                        rest
                    } else {
                        return Err(self.sources[file].diagnostic(
                            Diagnostic::new(
                                offset,
                                format!("unknown compiler intrinsic family '{rest}'"),
                            )
                            .code("E0204"),
                        ));
                    };
                    self.sources[file]
                        .imports
                        .insert(alias, format!("builtin:{namespace}"));
                    continue;
                } else if first == "std" {
                    return Err(self.sources[file].diagnostic(
                        Diagnostic::new(offset, "missing 'std' dependency: declare 'zeo-std' as 'std' in package.toml and run 'zeo fetch'; for portable APIs, declare 'zeo-core' as 'core' and import 'core'")
                            .code("E0204"),
                    ));
                } else {
                    (package, name.as_str())
                };
                if (dependency.is_some() || self_namespace)
                    && crate::intrinsics::is_namespace(import_module)
                    && graph.is_some_and(|graph| {
                        let imported = &graph.packages[import_package];
                        let directory = imported
                            .directory
                            .join(&imported.manifest.package.source_root)
                            .join(import_module);
                        crate::intrinsics::is_library(&imported.manifest.package.name)
                            && !loader
                                .provider
                                .files(&directory)
                                .is_ok_and(|files| !files.is_empty())
                    })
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
}

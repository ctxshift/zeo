use super::snapshot::{Input, ModuleProof};
use super::source::{
    Disk, SourceProvider, is_sidecar, library_intrinsic_namespace, module_key, namespace_package,
};
use super::{CBackends, Project, Source};
use crate::comptime::config::Settings;
use crate::diagnostics::Failure;
use crate::syntax::{self, Diagnostic};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const PARSED_AST_SCHEMA: &str = "zeo-parsed-ast-v3";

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

#[derive(Clone, Copy)]
enum LoadMode {
    Build,
    SourcesOnly,
    InlineLaws,
}

pub(super) struct Loader<'a> {
    root: &'a Path,
    pub(super) graph: Option<&'a crate::packages::Graph>,
    pub(super) provider: &'a dyn SourceProvider,
    pub(super) include_sidecars: bool,
    mode: LoadMode,
    cpp_cache: Option<&'a Path>,
    parse_cache: Option<&'a ParseCache>,
}

impl Loader<'_> {
    pub(super) fn includes_laws(&self, package: &str) -> bool {
        matches!(self.mode, LoadMode::InlineLaws)
            && self.graph.is_none_or(|graph| graph.root == package)
    }
}

impl Project {
    pub(crate) fn load_input(
        input: Input<'_>,
        settings: Settings,
        cpp_cache: Option<&Path>,
        parse_cache: Option<&ParseCache>,
    ) -> Result<Self, Failure> {
        let (project, failure) = match input {
            Input::Source(path) => Self::capture_with_cache(
                path,
                &Disk,
                settings,
                cpp_cache,
                parse_cache,
                LoadMode::Build,
            ),
            Input::Target(graph, module) | Input::TestModule(graph, module) => {
                Self::capture_target_with_cache(
                    graph,
                    module,
                    &Disk,
                    settings,
                    matches!(input, Input::TestModule(..)),
                    (cpp_cache, parse_cache),
                    LoadMode::Build,
                )
            }
        };
        if failure.diagnostics.is_empty() {
            Ok(project)
        } else {
            Err(failure)
        }
    }

    pub(crate) fn load_verification_input(
        input: Input<'_>,
        settings: Settings,
        inline_laws: bool,
    ) -> Result<Self, Failure> {
        let mode = if inline_laws {
            LoadMode::InlineLaws
        } else {
            LoadMode::SourcesOnly
        };
        let (project, failure) = match input {
            Input::Source(path) => {
                Self::capture_with_cache(path, &Disk, settings, None, None, mode)
            }
            Input::Target(graph, module) => Self::capture_target_with_cache(
                graph,
                module,
                &Disk,
                settings,
                false,
                (None, None),
                mode,
            ),
            Input::TestModule(..) => return Err("verification requires a build target".into()),
        };
        if !failure.diagnostics.is_empty() {
            return Err(failure);
        }
        for source in &project.sources {
            let import = source
                .unit
                .c_imports
                .first()
                .map(|import| import.alias.offset)
                .or_else(|| {
                    source
                        .unit
                        .cpp_imports
                        .first()
                        .map(|import| import.alias.offset)
                });
            if let Some(offset) = import {
                return Err(source.diagnostic(syntax::Diagnostic::new(
                    offset,
                    "Lean verification cannot snapshot C or C++ header imports",
                )));
            }
        }
        Ok(project)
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

    #[cfg(test)]
    pub(crate) fn load(input: &Path) -> Result<Self, Failure> {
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
        Self::capture_with_cache(
            input,
            provider,
            Settings::default(),
            None,
            None,
            LoadMode::Build,
        )
    }

    fn capture_with_cache(
        input: &Path,
        provider: &dyn SourceProvider,
        settings: Settings,
        cpp_cache: Option<&Path>,
        parse_cache: Option<&ParseCache>,
        mode: LoadMode,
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
            settings,
            ..Self::default()
        };
        let result = project.load_module(
            &Loader {
                root,
                graph: None,
                provider,
                include_sidecars: false,
                mode,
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
            Settings::default(),
            include_sidecars,
            (None, None),
            LoadMode::Build,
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
            Settings::default(),
            include_sidecars,
            (None, None),
            LoadMode::SourcesOnly,
        )
    }

    fn capture_target_with_cache(
        graph: &crate::packages::Graph,
        module: &str,
        provider: &dyn SourceProvider,
        settings: Settings,
        include_sidecars: bool,
        caches: (Option<&Path>, Option<&ParseCache>),
        mode: LoadMode,
    ) -> (Self, Failure) {
        let (cpp_cache, parse_cache) = caches;
        let mut project = Self {
            symbols: None,
            call_targets: None,
            settings,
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
            missing_modules: BTreeSet::new(),
        };
        let root = &graph.packages[&graph.root].directory;
        let result = project.load_module(
            &Loader {
                root,
                graph: Some(graph),
                provider,
                include_sidecars,
                mode,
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
        if matches!(mode, LoadMode::Build)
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
            mode,
            cpp_cache,
            parse_cache: _,
        } = *loader;
        let skip_foreign_imports = !matches!(mode, LoadMode::Build);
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
            if loader.includes_laws(package) {
                unit.functions.extend(unit.laws.iter().flat_map(|law| {
                    law.requires
                        .iter()
                        .chain([&law.ensures])
                        .map(|clause| law.predicate_function(clause))
                }));
            }
            let invalid_syntax = !errors.is_empty();
            for error in errors {
                failures.append(Failure::source(error, &path, &text));
            }
            if !invalid_syntax && !skip_foreign_imports {
                if let Some((arch, os)) = self.settings.cross_native_target()
                    && let Some(header) = unit
                        .c_imports
                        .first()
                        .map(|import| &import.header)
                        .or_else(|| unit.cpp_imports.first().map(|import| &import.header))
                {
                    failures.append(Failure::source(
                        Diagnostic::new(
                            header.offset,
                            format!("C and C++ header imports are unsupported for cross native target {arch}-{os}"),
                        )
                        .end(header.end)
                        .code("E0205"),
                        &path,
                        &text,
                    ));
                    continue;
                }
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
            if !invalid_syntax {
                for error in super::source::duplicate_import_aliases(&unit) {
                    failures.append(Failure::source(error, &path, &text));
                }
            }
            let file = self.sources.len();
            let filename = path
                .file_name()
                .unwrap()
                .to_str()
                .ok_or("source filename must be UTF-8")?;
            let logical = format!("{key}/{filename}");
            let line_mapping_path = graph
                .filter(|_| published.is_none() && generated.is_none())
                .and_then(|graph| {
                    if let Ok(relative) = path.strip_prefix(&graph.packages[&graph.root].directory)
                    {
                        return Some(Path::new("workspace").join(relative));
                    }
                    let relative = path.strip_prefix(&graph.packages[package].directory).ok()?;
                    let (_, digest) = package.rsplit_once(':')?;
                    Some(Path::new("packages").join(digest).join(relative))
                });
            self.sources.push(Source {
                editable: published.is_none() && generated.is_none(),
                cpp_generated: false,
                import_labels: BTreeMap::new(),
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
                line_mapping_path,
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
        let module_statics = members
            .iter()
            .flat_map(|&file| &self.sources[file].unit.statics)
            .filter(|s| s.visibility != syntax::Visibility::Private)
            .map(|s| s.name.text.clone())
            .collect();
        for &file in &members {
            if !skip_foreign_imports {
                for import in self.sources[file].unit.cpp_imports.clone() {
                    self.load_cpp_import(root, graph, package, file, &import, cpp_cache)?;
                }
                for import in self.sources[file].unit.c_imports.clone() {
                    self.load_c_import(root, graph, package, file, &import)?;
                }
            }
            let explicit = self.sources[file].unit.imports.clone();
            self.load_imports(loader, package, module, file, &explicit, visiting)?;
            let inferred = super::source::package_namespace_imports(
                &self.sources[file],
                loader,
                package,
                &module_statics,
                &mut self.missing_modules,
            );
            self.sources[file].unit.imports.extend_from_slice(&inferred);
            if !inferred.is_empty() {
                let source = &self.sources[file];
                for error in super::source::duplicate_import_aliases(&source.unit) {
                    failures.append(source.diagnostic(error));
                }
                if !failures.diagnostics.is_empty() {
                    return Err(failures);
                }
                self.load_imports(loader, package, module, file, &inferred, visiting)?;
            }
        }
        visiting.remove(&key);
        self.modules.insert(key, members);
        Ok(())
    }

    fn load_imports(
        &mut self,
        loader: &Loader<'_>,
        package: &str,
        module: &str,
        file: usize,
        imports: &[syntax::Import],
        visiting: &mut BTreeSet<String>,
    ) -> Result<(), Failure> {
        let graph = loader.graph;
        for import in imports {
            let name = import.path.text.as_str();
            let offset = import.path.offset;
            let alias = &import.alias.text;
            if self.sources[file].imports.contains_key(alias) {
                continue;
            }
            let (first, rest) = name.split_once('.').unwrap_or((name, ""));
            let dependency = graph.and_then(|graph| namespace_package(graph, package, first));
            let (import_package, import_module) = if let Some(dependency) = dependency {
                (dependency, rest)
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
                    .insert(alias.clone(), format!("builtin:{namespace}"));
                continue;
            } else if first == "std" {
                return Err(self.sources[file].diagnostic(
                        Diagnostic::new(offset, "missing 'std' dependency: declare 'zeo-std' as 'std' in package.toml and run 'zeo fetch'; for portable APIs, declare 'zeo-core' as 'core' and import 'core'")
                            .code("E0204"),
                    ));
            } else {
                (package, name)
            };
            if dependency.is_some()
                && graph.is_some_and(|graph| {
                    library_intrinsic_namespace(
                        &graph.packages[import_package],
                        import_module,
                        loader.provider,
                        &mut self.missing_modules,
                    )
                })
            {
                self.sources[file]
                    .imports
                    .insert(alias.clone(), format!("builtin:{import_module}"));
                continue;
            }
            self.sources[file]
                .imports
                .insert(alias.clone(), module_key(import_package, import_module));
            if import_package == package && import_module == module {
                continue;
            }
            self.load_module(
                loader,
                import_package,
                import_module,
                None,
                Some((file, offset, name)),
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
        Ok(())
    }
}

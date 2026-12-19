use crate::diagnostics::{Failure, Label};
use crate::syntax::{self, Diagnostic};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[cfg(feature = "host")]
use std::collections::BTreeSet;
#[cfg(feature = "host")]
use std::path::Path;
use std::path::PathBuf;

pub(super) fn duplicate_import_aliases(unit: &syntax::Unit) -> impl Iterator<Item = Diagnostic> {
    let mut aliases = BTreeMap::new();
    unit.imports
        .iter()
        .map(|import| &import.alias)
        .chain(unit.cpp_imports.iter().map(|import| &import.alias))
        .chain(unit.c_imports.iter().map(|import| &import.alias))
        .filter_map(move |alias| {
            let previous = aliases.insert(&alias.text, alias.offset)?;
            Some(
                Diagnostic::new(alias.offset, "duplicate import alias")
                    .code("E0202")
                    .local(previous, "first import alias declared here"),
            )
        })
}

#[cfg(feature = "host")]
pub(crate) trait SourceProvider {
    fn read(&self, path: &Path) -> std::io::Result<String>;
    fn files(&self, directory: &Path) -> std::io::Result<Vec<PathBuf>>;
    fn is_dir(&self, path: &Path) -> bool;
    fn resolve_standalone(&self, path: &Path) -> std::io::Result<PathBuf> {
        Ok(path.to_owned())
    }
}

#[cfg(feature = "host")]
pub(crate) struct Disk;

#[cfg(feature = "host")]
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
    fn resolve_standalone(&self, path: &Path) -> std::io::Result<PathBuf> {
        path.canonicalize()
    }
}

#[derive(Clone)]
pub struct Source {
    pub editable: bool,
    pub wit_generated: bool,
    pub(crate) cpp_generated: bool,
    pub(super) import_labels: BTreeMap<usize, Label>,
    pub c_backends: CBackends,
    pub path: PathBuf,
    pub(crate) line_mapping_path: Option<PathBuf>,
    pub logical: String,
    pub module: String,
    pub text: String,
    pub unit: syntax::Unit,
    pub imports: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct CBackends {
    pub(super) host: bool,
    pub(super) component: bool,
}

impl CBackends {
    pub fn available(self, platform: crate::config::Platform) -> bool {
        match platform {
            crate::config::Platform::Host => self.host,
            crate::config::Platform::Wasm32Wasip3
            | crate::config::Platform::Wasm32Freestanding
            | crate::config::Platform::Wasm64Freestanding => self.component,
        }
    }
}

#[derive(Clone, Default)]
pub struct Project {
    pub(crate) symbols: Option<std::sync::Arc<std::sync::Mutex<crate::symbols::Index>>>,
    #[cfg(feature = "host")]
    pub(crate) call_targets: Option<std::sync::Arc<std::sync::Mutex<crate::check::CallTargets>>>,
    pub settings: crate::comptime::config::Settings,
    pub kind: crate::config::ArtifactKind,
    pub entry: String,
    pub test_entry: Option<String>,
    pub test_harness: Vec<String>,
    pub sources: Vec<Source>,
    pub modules: BTreeMap<String, Vec<usize>>,
    #[cfg(feature = "host")]
    pub cpp_bindings: Vec<crate::cpp_import::Binding>,
    pub(crate) cpp_method_errors: BTreeMap<(usize, String, String), String>,
    pub(crate) cpp_selections: BTreeMap<(usize, usize), Vec<(usize, String)>>,
    pub(crate) cpp_exception_origins: BTreeMap<(usize, usize), crate::foreign::Location>,
    pub(crate) cpp_origins: BTreeMap<(usize, String), crate::foreign::Location>,
    #[cfg(feature = "host")]
    pub(super) proofs: Vec<super::snapshot::ModuleProof>,
    #[cfg(feature = "host")]
    pub(super) missing_modules: BTreeSet<super::snapshot::MissingModule>,
}

impl Source {
    #[cfg(feature = "host")]
    pub(super) fn is_law_offset(&self, byte: usize) -> bool {
        let laws = &self.unit.laws;
        let next = laws.partition_point(|law| law.end <= byte);
        laws.get(next).is_some_and(|law| law.start <= byte)
    }

    pub fn diagnostic(&self, error: Diagnostic) -> Failure {
        let mut failure = Failure::source(error, &self.path, &self.text);
        if !self.import_labels.is_empty() {
            for report in &mut failure.diagnostics {
                for label in report.primary.iter_mut().chain(&mut report.related) {
                    if label.path == self.path.to_string_lossy()
                        && let Some(origin) = self.import_label(label.byte_start)
                    {
                        let message = std::mem::take(&mut label.label);
                        *label = origin.clone();
                        label.label = message;
                    }
                }
                report.suggestions.clear();
            }
        }
        failure
    }

    pub fn label(&self, offset: usize, label: impl Into<String>) -> Label {
        let label = label.into();
        if let Some(origin) = self.import_label(offset) {
            let mut origin = origin.clone();
            origin.label = label;
            return origin;
        }
        Label::new(&self.path, &self.text, offset, None, label)
    }

    fn import_label(&self, offset: usize) -> Option<&Label> {
        self.import_labels
            .range(..=offset)
            .next_back()
            .map(|(_, label)| label)
    }
}

impl Project {
    pub(crate) fn has_visible_static(&self, file: usize, name: &str) -> bool {
        self.sources.iter().enumerate().any(|(owner, source)| {
            source.module == self.sources[file].module
                && source.unit.statics.iter().any(|s| {
                    s.name.text == name
                        && (owner == file || s.visibility != syntax::Visibility::Private)
                })
        })
    }

    fn resolve_test(&self, name: &str) -> Result<(usize, syntax::Function), Failure> {
        let qualified = name.split_once("::").filter(|(filename, _)| {
            std::path::Path::new(filename)
                .extension()
                .is_some_and(|ext| ext == "zeo")
        });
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
                    .map(move |test| (file, test.function.clone()))
            })
            .collect();
        if matches.len() != 1 {
            return Err(format!(
                "expected exactly one named test '{name}' in the selected target; found {}",
                matches.len()
            )
            .into());
        }
        Ok(matches.into_iter().next().unwrap())
    }

    pub(crate) fn select_test(&mut self, name: &str) -> Result<(), Failure> {
        let (file, function) = self.resolve_test(name)?;
        self.entry = self.sources[file].module.clone();
        for source in &mut self.sources {
            if source.module == self.entry {
                source
                    .unit
                    .functions
                    .retain(|function| function.name.text != "main");
            }
        }
        self.sources[file].unit.functions.push(function);
        self.test_harness.clear();
        self.test_entry = Some(name.into());
        Ok(())
    }

    pub(crate) fn select_test_harness(&mut self, names: &[String]) -> Result<(), Failure> {
        if names.is_empty() {
            return Err("expected at least one named test for --test-harness".into());
        }
        let resolved: Vec<_> = names
            .iter()
            .map(|name| self.resolve_test(name))
            .collect::<Result<_, _>>()?;
        let entry = self.sources[resolved[0].0].module.clone();
        if resolved
            .iter()
            .any(|(file, _)| self.sources[*file].module != entry)
        {
            return Err("all --test-harness tests must belong to the same module".into());
        }
        self.entry = entry;
        for source in &mut self.sources {
            if source.module == self.entry {
                source
                    .unit
                    .functions
                    .retain(|function| function.name.text != "main");
            }
        }
        for (index, (file, mut function)) in resolved.into_iter().enumerate() {
            function.name.text = format!("__zeo_test_case_{index}");
            self.sources[file].unit.functions.push(function);
        }
        self.test_entry = None;
        self.test_harness = names.to_vec();
        Ok(())
    }

    pub(crate) fn attach_all_tests(&mut self) -> usize {
        let package = self
            .entry
            .split_once(':')
            .map_or("", |(package, _)| package)
            .to_owned();
        let mut count = 0;
        for source in &mut self.sources {
            let source_package = source
                .module
                .split_once(':')
                .map_or("", |(package, _)| package);
            if source_package != package || source.unit.tests.is_empty() {
                continue;
            }
            for test in source.unit.tests.clone() {
                let mut function = test.function;
                function.name.text = format!("$test_case_{count}");
                function.visibility = crate::syntax::Visibility::Private;
                source.unit.functions.push(function);
                count += 1;
            }
        }
        count
    }
}

pub fn symbol(identity: &str) -> String {
    crate::identity::generated_symbol(identity)
}

#[cfg(feature = "host")]
pub(super) fn module_key(package: &str, module: &str) -> String {
    if package.is_empty() {
        module.into()
    } else {
        format!("{package}:{module}")
    }
}

#[cfg(feature = "host")]
pub(super) fn is_sidecar(path: &Path) -> bool {
    path.file_stem()
        .is_some_and(|stem| stem.to_string_lossy().ends_with("_test"))
}

pub(crate) fn is_law_sidecar(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| ext == "zeo")
        && path
            .file_stem()
            .is_some_and(|stem| stem.to_string_lossy().ends_with("_law"))
}

pub(super) fn law_implementation_name(path: &std::path::Path) -> Option<String> {
    if !is_law_sidecar(path) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?.strip_suffix("_law")?;
    Some(format!("{stem}.zeo"))
}

#[cfg(feature = "host")]
pub(crate) fn is_ordinary_source(path: &Path, include_test_sources: bool) -> bool {
    !is_law_sidecar(path) && (include_test_sources || !is_sidecar(path))
}

#[cfg(feature = "host")]
pub(super) fn stable_path(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| error.to_string())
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
                || paired_private_access(project, caller, owner))
    }
}

pub(crate) fn paired_private_access(project: &Project, caller: usize, owner: usize) -> bool {
    let test = &project.sources[caller];
    let implementation = &project.sources[owner];
    if test.module != implementation.module || test.path.parent() != implementation.path.parent() {
        return false;
    }
    let expected = if is_law_sidecar(&test.path) {
        law_implementation_name(&test.path)
    } else {
        test.path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_suffix("_test"))
            .filter(|stem| !stem.is_empty() && !stem.ends_with("_test"))
            .map(|stem| format!("{stem}.zeo"))
    };
    expected.is_some_and(|expected| {
        implementation.path.file_name() == Some(std::ffi::OsStr::new(&expected))
    })
}

#[cfg(feature = "host")]
pub(super) fn namespace_package<'a>(
    graph: &'a crate::packages::Graph,
    owner: &'a str,
    name: &str,
) -> Option<&'a str> {
    let package = &graph.packages[owner];
    package
        .dependencies
        .get(name)
        .map(String::as_str)
        .or_else(|| (package.manifest.package.namespace.as_deref() == Some(name)).then_some(owner))
}

#[cfg(feature = "host")]
pub(super) fn library_intrinsic_namespace(
    package: &crate::packages::Package,
    module: &str,
    provider: &dyn SourceProvider,
    missing_modules: &mut BTreeSet<super::snapshot::MissingModule>,
) -> bool {
    if !crate::intrinsics::is_namespace(module)
        || !crate::intrinsics::is_library(&package.manifest.package.name)
    {
        return false;
    }
    let probe = super::snapshot::MissingModule {
        directory: package
            .directory
            .join(&package.manifest.package.source_root)
            .join(module),
        include_sidecars: true,
    };
    if probe.is_missing(provider).unwrap_or(false) {
        missing_modules.insert(probe);
        return true;
    }
    false
}

#[cfg(feature = "host")]
pub(super) fn package_namespace_imports(
    source: &Source,
    loader: &super::loader::Loader<'_>,
    package: &str,
    module_statics: &BTreeSet<String>,
    missing_modules: &mut BTreeSet<super::snapshot::MissingModule>,
) -> Vec<syntax::Import> {
    let Some(graph) = loader.graph else {
        return Vec::new();
    };
    let namespaces: Vec<_> = source
        .unit
        .imports
        .iter()
        .filter_map(|import| {
            namespace_package(graph, package, &import.path.text).map(|id| (import, id))
        })
        .collect();
    if namespaces.is_empty() {
        return Vec::new();
    }
    let Ok(tokens) = syntax::lex(&source.text) else {
        return Vec::new();
    };
    let local_values = super::local_value_paths::local_value_offsets(source, module_statics);
    let include_laws = loader.includes_laws(package);
    let mut imports = BTreeMap::new();
    for (namespace, dependency_id) in namespaces {
        let dependency = &graph.packages[dependency_id];
        let source_root = dependency
            .directory
            .join(&dependency.manifest.package.source_root);
        for (index, token) in tokens.iter().enumerate() {
            if token.text != namespace.alias.text
                || (index > 0 && matches!(tokens[index - 1].text.as_str(), "." | "use"))
                || local_values.contains(&token.offset)
                || (!include_laws && source.is_law_offset(token.offset))
            {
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
            if crate::intrinsics::is_library(&dependency.manifest.package.name)
                && crate::intrinsics::is_builtin_path(&format!(
                    "{}.{}",
                    components[0].text, components[1].text
                ))
            {
                continue;
            }
            // A dotted spelling can also be a value path. Discover available
            // modules here and let semantic resolution decide what the path denotes.
            let Some((module, module_length)) = (1..components.len()).rev().find_map(|length| {
                let module = components[..length]
                    .iter()
                    .map(|part| part.text.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                if dependency.generated.contains_key(&module) {
                    return Some((module, length));
                }
                let probe = super::snapshot::MissingModule {
                    directory: source_root.join(module.replace('.', "/")),
                    include_sidecars: loader.include_sidecars && dependency_id == graph.root,
                };
                if matches!(probe.is_missing(loader.provider), Ok(false)) {
                    Some((module, length))
                } else {
                    missing_modules.insert(probe);
                    None
                }
            }) else {
                continue;
            };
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

#[cfg(feature = "host")]
pub(crate) use zeo_build::lexical_key;

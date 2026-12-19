use super::source::{Disk, SourceProvider, is_law_sidecar, is_ordinary_source, stable_path};
use super::{CBackends, Project, Source};
use crate::syntax;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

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
    missing_modules: BTreeSet<MissingModule>,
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
    line_mapping_path: Option<PathBuf>,
    logical: String,
    module: String,
    digest: String,
    imports: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ModuleProof {
    pub(super) module: String,
    pub(super) directory: PathBuf,
    pub(super) members: Vec<PathBuf>,
    pub(super) enumerate: bool,
    pub(super) include_sidecars: bool,
}

// A candidate can become available without any edit to the loaded sources.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MissingModule {
    pub(super) directory: PathBuf,
    pub(super) include_sidecars: bool,
}

impl MissingModule {
    pub(super) fn is_missing(&self, provider: &dyn SourceProvider) -> std::io::Result<bool> {
        use std::io::ErrorKind;
        match provider.files(&self.directory) {
            Ok(files) => Ok(!files
                .iter()
                .any(|path| is_ordinary_source(path, self.include_sidecars))),
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                Ok(true)
            }
            Err(error) => Err(error),
        }
    }
}

impl Project {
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
                        line_mapping_path: source.line_mapping_path.clone(),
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
            missing_modules: self
                .missing_modules
                .iter()
                .map(|probe| {
                    Ok(MissingModule {
                        directory: stable_path(&probe.directory)?,
                        include_sidecars: probe.include_sidecars,
                    })
                })
                .collect::<Result<_, String>>()?,
        })
    }

    pub(crate) fn restore(
        snapshot: &Snapshot,
        input: Input<'_>,
        settings: crate::comptime::config::Settings,
        kind: crate::config::ArtifactKind,
    ) -> Option<Self> {
        if let Input::Source(path) = input
            && !Disk.is_dir(path)
            && is_law_sidecar(&Disk.resolve_standalone(path).ok()?)
        {
            return None;
        }
        if snapshot
            .sources
            .iter()
            .any(|source| is_law_sidecar(&source.validation_path))
        {
            return None;
        }
        for probe in &snapshot.missing_modules {
            if !probe.is_missing(&Disk).ok()? {
                return None;
            }
        }
        let mut law_roots = BTreeMap::new();
        if let Input::Target(graph, _) | Input::TestModule(graph, _) = input {
            for (id, package) in &graph.packages {
                if !package.manifest.law_targets.is_empty() {
                    let source_root = package
                        .directory
                        .join(&package.manifest.package.source_root);
                    law_roots.insert(id.as_str(), package.manifest.law_directories(&source_root));
                }
            }
        }
        let mut seen = vec![false; snapshot.sources.len()];
        let mut covered = BTreeSet::new();
        for proof in &snapshot.proofs {
            // Filesystem aliases can enter a law root without changing any
            // cached path, module membership or source bytes.
            if let Some(roots) = proof
                .module
                .rsplit_once(':')
                .and_then(|(id, _)| law_roots.get(id))
                && (super::in_law_directory(&proof.directory, roots)
                    || proof
                        .members
                        .iter()
                        .any(|path| super::in_law_directory(path, roots)))
            {
                return None;
            }
            let members = snapshot.modules.get(&proof.module)?;
            if !covered.insert(&proof.module) || members.len() != proof.members.len() {
                return None;
            }
            for (&file, path) in members.iter().zip(&proof.members) {
                let source = snapshot.sources.get(file)?;
                if seen[file] || source.module != proof.module || source.validation_path != *path {
                    return None;
                }
                seen[file] = true;
            }
            if proof.enumerate {
                let mut actual = Disk.files(&proof.directory).ok()?;
                actual.retain(|path| is_ordinary_source(path, proof.include_sidecars));
                actual.sort();
                if actual != proof.members {
                    return None;
                }
            } else if proof.members.iter().any(|path| !path.is_file()) {
                return None;
            }
        }
        if covered.len() != snapshot.modules.len() || seen.contains(&false) {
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
                    cpp_generated: false,
                    import_labels: BTreeMap::new(),
                    c_backends: source.c_backends,
                    path: display_path(input, &source.validation_path)?,
                    line_mapping_path: source.line_mapping_path.clone(),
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
            call_targets: None,
            settings,
            kind,
            entry: snapshot.entry.clone(),
            test_entry: None,
            test_harness: Vec::new(),
            sources,
            modules: snapshot.modules.clone(),
            cpp_bindings: Vec::new(),
            cpp_method_errors: BTreeMap::new(),
            cpp_selections: BTreeMap::new(),
            cpp_exception_origins: BTreeMap::new(),
            cpp_origins: BTreeMap::new(),
            proofs: snapshot.proofs.clone(),
            missing_modules: snapshot.missing_modules.clone(),
        })
    }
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

use super::source::{Disk, SourceProvider, is_sidecar, stable_path};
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
pub(super) struct ModuleProof {
    pub(super) module: String,
    pub(super) directory: PathBuf,
    pub(super) members: Vec<PathBuf>,
    pub(super) enumerate: bool,
    pub(super) include_sidecars: bool,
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
            test_harness: Vec::new(),
            sources,
            modules: snapshot.modules.clone(),
            cpp_bindings: Vec::new(),
            cpp_origins: BTreeMap::new(),
            proofs: snapshot.proofs.clone(),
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

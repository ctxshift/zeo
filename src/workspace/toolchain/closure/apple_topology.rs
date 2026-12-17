use super::include_scan::{FileStaticAnalysis, StaticAnalysisData, analyze_dependency_file};
use super::{FileDependency, PathIdentity, exec};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// All literal lookups from the opened source and headers, including probes in
/// inactive branches. Watching every candidate also covers `include_next` without
/// guessing which root supplied the including file.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
struct Lookups {
    relative: BTreeSet<PathBuf>,
    quoted: BTreeSet<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct AppleTopology {
    lookups: Lookups,
    digest: String,
    source_file: FileId,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
struct FileId(u64, u64, u32);

#[derive(Serialize)]
enum Entry {
    Missing,
    Directory,
    File { target: PathBuf, id: FileId },
}

#[derive(Default)]
pub(super) struct TopologySnapshot {
    paths: HashMap<PathBuf, Option<Entry>>,
    lookups: HashMap<Lookups, Option<String>>,
}

pub(super) fn capture(
    source: &FileDependency,
    files: &[FileDependency],
    sdk_settings: Option<&FileDependency>,
    roots: &[PathIdentity],
    scans: &mut BTreeMap<PathBuf, FileStaticAnalysis>,
    snapshot: &mut TopologySnapshot,
) -> Result<Option<AppleTopology>, String> {
    let mut lookups = Lookups::default();
    let mut inputs = BTreeSet::new();
    let mut analyses = Vec::with_capacity(files.len() + 1);
    for file in std::iter::once(source).chain(files) {
        if sdk_settings.is_some_and(|settings| file.path == settings.path) {
            continue;
        }
        if [&file.path, &file.target].into_iter().any(|path| {
            path.iter().any(|part| {
                Path::new(part)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("framework"))
            })
        }) {
            return Ok(None);
        }
        if !scans.contains_key(&file.target) {
            scans.insert(
                file.target.clone(),
                analyze_dependency_file(&file.path, true)?,
            );
        }
        let analysis = &scans[&file.target];
        let FileStaticAnalysis::Static(data) = analysis else {
            return Ok(None);
        };
        add_lookups(&mut lookups, data, file);
        if file.path != source.path {
            inputs.insert(file.target.as_path());
        }
    }
    for file in std::iter::once(source).chain(files) {
        if sdk_settings.is_none_or(|settings| file.path != settings.path) {
            analyses.push(&scans[&file.target]);
        }
    }
    if super::include_scan::apple_closure_has_tainted_uses(&analyses) {
        return Ok(None);
    }
    let Some(Entry::File { id, .. }) = snapshot.entry(&source.path) else {
        return Ok(None);
    };
    let source_file = *id;
    let sdk_file = if let Some(settings) = sdk_settings {
        let Some(Entry::File { id, .. }) = snapshot.entry(&settings.path) else {
            return Ok(None);
        };
        Some(*id)
    } else {
        None
    };
    // Static proof applies to regular lookups only. A matching framework
    // bundle could provide a header using a different path, so replay instead.
    let Some(digest) = snapshot.digest(roots, &lookups) else {
        return Ok(None);
    };
    let mut found = BTreeSet::new();
    for path in lookups.candidates(roots) {
        if let Some(Entry::File { target, id }) = snapshot.entry(&path) {
            if *id == source_file || Some(*id) == sdk_file {
                return Ok(None);
            }
            found.insert(target.clone());
        }
    }
    if !inputs.into_iter().all(|path| found.contains(path)) {
        return Ok(None);
    }
    Ok(Some(AppleTopology {
        lookups,
        digest,
        source_file,
    }))
}

fn add_lookups(lookups: &mut Lookups, data: &StaticAnalysisData, file: &FileDependency) {
    lookups
        .relative
        .extend(data.include_next_queries().iter().cloned());
    for include in data.includes_and_queries() {
        lookups.relative.insert(include.path.clone());
        if include.quoted {
            for origin in [&file.path, &file.target] {
                if let Some(parent) = origin.parent() {
                    lookups.quoted.insert(parent.join(&include.path));
                }
            }
        }
    }
}

impl Lookups {
    fn candidates<'a>(&'a self, roots: &'a [PathIdentity]) -> impl Iterator<Item = PathBuf> + 'a {
        self.relative
            .iter()
            .flat_map(move |relative| roots.iter().map(move |root| root.path.join(relative)))
            .chain(self.quoted.iter().cloned())
    }

    fn frameworks<'a>(&'a self, roots: &'a [PathIdentity]) -> impl Iterator<Item = PathBuf> + 'a {
        self.relative
            .iter()
            .filter_map(|name| name.to_str()?.split_once('/').map(|(bundle, _)| bundle))
            .flat_map(move |bundle| {
                roots
                    .iter()
                    .map(move |root| root.path.join(format!("{bundle}.framework")))
            })
    }
}

impl TopologySnapshot {
    fn entry(&mut self, path: &Path) -> Option<&Entry> {
        if !self.paths.contains_key(path) {
            self.paths.insert(path.to_owned(), read_entry(path));
        }
        self.paths.get(path)?.as_ref()
    }

    fn digest(&mut self, roots: &[PathIdentity], lookups: &Lookups) -> Option<String> {
        if let Some(result) = self.lookups.get(lookups) {
            return result.clone();
        }
        let result = self.measure(roots, lookups);
        self.lookups.insert(lookups.clone(), result.clone());
        result
    }

    fn measure(&mut self, roots: &[PathIdentity], lookups: &Lookups) -> Option<String> {
        for bundle in lookups.frameworks(roots) {
            if !matches!(self.entry(&bundle)?, Entry::Missing) {
                return None;
            }
        }
        let mut bytes = Vec::new();
        let mut directories = BTreeMap::new();
        for path in lookups.candidates(roots) {
            let entry = self.entry(&path)?;
            if let Entry::File { target, id } = entry {
                // Clang can omit later aliases of an opened file from a depfile.
                // A different parent would introduce quoted lookups we didn't scan.
                let parent = target.parent()?;
                if directories
                    .insert(*id, parent.to_path_buf())
                    .is_some_and(|previous| previous != parent)
                {
                    return None;
                }
            }
            serde_json::to_writer(&mut bytes, &(path.as_path(), entry)).ok()?;
        }
        Some(crate::fingerprint::bytes(&bytes))
    }

    pub(super) fn validates(
        &mut self,
        roots: &[PathIdentity],
        source: &FileDependency,
        proof: &AppleTopology,
    ) -> bool {
        matches!(
            self.entry(&source.path),
            Some(Entry::File { id, .. }) if *id == proof.source_file
        ) && self.digest(roots, &proof.lookups).as_ref() == Some(&proof.digest)
    }
}

fn read_entry(path: &Path) -> Option<Entry> {
    crate::metrics::count("native_dependency_search_paths", 1);
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => Some(Entry::Directory),
        Ok(metadata) if metadata.is_file() => {
            let target = exec::canonical(path).ok()?;
            let parent = path.parent()?;
            if target.parent()? != parent && target.parent()? != exec::canonical(parent).ok()? {
                return None;
            }
            Some(Entry::File {
                target,
                id: file_id(&metadata)?,
            })
        }
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Some(Entry::Missing)
        }
        _ => None,
    }
}

#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "other hosts lack a Unix file identity"
)]
fn file_id(metadata: &std::fs::Metadata) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    Some(FileId(metadata.dev(), metadata.ino(), metadata.mode()))
}

#[cfg(not(unix))]
fn file_id(_: &std::fs::Metadata) -> Option<FileId> {
    None
}

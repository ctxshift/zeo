use super::{
    CLOSURE_SCHEMA, DependencyClosure, FileDependency, PathIdentity, PreprocessorWitness,
    SearchResolution, ToolchainContext, validate,
};
use crate::toolchain::Toolchain;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(in crate::workspace::toolchain) fn compile(
    context: &ToolchainContext,
    report: &Path,
    preprocessed: &Path,
    source: &Path,
) -> Result<DependencyClosure, String> {
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    let paths = source_dependency_paths(&bytes, source)?;
    make_compile_closure(&context.compile_recipe, paths, preprocessed, source)
}

pub(in crate::workspace::toolchain) fn verify_compile(
    context: &ToolchainContext,
    report: &Path,
    source: &Path,
    baseline: &DependencyClosure,
) -> Result<bool, String> {
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    verify_source_dependencies(context, &bytes, source, baseline)
}

pub(in crate::workspace::toolchain) fn compile_many(
    context: &ToolchainContext,
    directory: &Path,
    preprocessed: &[PathBuf],
    inputs: &[(PathBuf, PathBuf)],
) -> Result<Vec<DependencyClosure>, String> {
    if preprocessed.len() != inputs.len() {
        return Err("MSVC preprocessor output count does not match inputs".into());
    }
    let mut reports = BTreeMap::new();
    for entry in std::fs::read_dir(directory).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if !path.is_file() {
            return Err("MSVC dependency output contains a non-file entry".into());
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let report: SourceDependencies = serde_json::from_slice(&bytes)
            .map_err(|e| format!("invalid MSVC dependency report {}: {e}", path.display()))?;
        let source = canonical(&report.data.source)?;
        if reports.insert(source, bytes).is_some() {
            return Err("MSVC emitted duplicate source dependency reports".into());
        }
    }
    if reports.len() != inputs.len() {
        return Err(format!(
            "MSVC emitted {} source dependency reports for {} inputs",
            reports.len(),
            inputs.len()
        ));
    }
    inputs
        .iter()
        .zip(preprocessed)
        .map(|((source, _), preprocessed)| {
            let source_key = canonical(source)?;
            let bytes = reports
                .remove(&source_key)
                .ok_or_else(|| format!("MSVC omitted dependencies for {}", source.display()))?;
            let paths = source_dependency_paths(&bytes, source)?;
            make_compile_closure(&context.compile_recipe, paths, preprocessed, source)
        })
        .collect()
}

pub(in crate::workspace::toolchain) fn verify_compile_many(
    context: &ToolchainContext,
    directory: &Path,
    inputs: &[(PathBuf, PathBuf)],
    baselines: &[DependencyClosure],
) -> Result<bool, String> {
    if inputs.len() != baselines.len() {
        return Ok(false);
    }
    let mut reports = BTreeMap::new();
    for entry in std::fs::read_dir(directory).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if !path.is_file() {
            return Ok(false);
        }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let report: SourceDependencies = serde_json::from_slice(&bytes)
            .map_err(|e| format!("invalid MSVC dependency report {}: {e}", path.display()))?;
        let source = canonical(&report.data.source)?;
        if reports.insert(source, bytes).is_some() {
            return Ok(false);
        }
    }
    if reports.len() != inputs.len() {
        return Ok(false);
    }
    for ((source, _), baseline) in inputs.iter().zip(baselines) {
        let source_key = canonical(source)?;
        let Some(bytes) = reports.remove(&source_key) else {
            return Ok(false);
        };
        if !verify_source_dependencies(context, &bytes, source, baseline)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(in crate::workspace::toolchain) fn link(
    context: &ToolchainContext,
    report: &Path,
    explicit: &[PathBuf],
    verbose: &[u8],
) -> Result<DependencyClosure, String> {
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    let text = decode_response(&bytes)?;
    let explicit = explicit
        .iter()
        .map(|path| canonical(path))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut reported = BTreeSet::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let value = line
            .strip_prefix('"')
            .and_then(|line| line.strip_suffix('"'))
            .unwrap_or(line);
        let path = PathBuf::from(value);
        if !path.is_absolute() || !path.is_file() {
            return Err(format!(
                "MSVC linker dependency capture contains an invalid input: {value}"
            ));
        }
        reported.insert(canonical(&path)?);
    }
    if !explicit.is_subset(&reported) {
        return Err("MSVC linker dependency capture omitted an explicit input".into());
    }
    // Object and explicit library bytes are already in NativeLinkIdentity.
    // Their temporary copies disappear after the build.
    reported.retain(|path| !explicit.contains(path));
    // LINKREPROFULLPATHRSP records objects and command-line inputs, while
    // VERBOSE:LIB records libraries selected by default and object directives.
    // Require complete search sections before trusting the combined report.
    let verbose = std::str::from_utf8(verbose)
        .map_err(|_| "MSVC verbose linker report is not UTF-8".to_owned())?;
    let mut sections = 0;
    let mut finished = 0;
    let mut libraries = BTreeSet::new();
    for line in verbose.lines() {
        let line = line.trim();
        if line == "Searching libraries" {
            sections += 1;
        } else if line == "Finished searching libraries" {
            finished += 1;
        } else if let Some(path) = line.strip_prefix("Searching ") {
            let path = path.trim_end_matches(':');
            let path = PathBuf::from(path);
            if !path.is_absolute()
                || !path.is_file()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lib"))
            {
                return Err("MSVC verbose linker report contains an invalid library".into());
            }
            let path = canonical(&path)?;
            if !explicit.contains(&path) {
                libraries.insert(path);
            }
        }
    }
    if sections == 0 || sections != finished || libraries.is_empty() {
        return Err("MSVC verbose linker report is incomplete".into());
    }
    reported.extend(libraries);
    let files = snapshot_files(reported)?;
    let mut searches = Vec::new();
    for selected in &files {
        if !selected
            .path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lib"))
        {
            continue;
        }
        for root in &context.library_roots {
            if let Ok(relative) = selected
                .path
                .strip_prefix(&root.path)
                .or_else(|_| selected.target.strip_prefix(&root.target))
            {
                if let Some(resolved) = resolve(&context.library_roots, relative)?
                    && resolved.target == selected.target
                {
                    searches.push(SearchResolution {
                        roots: context.library_roots.clone(),
                        relative: relative.to_owned(),
                        selected: resolved,
                    });
                }
                break;
            }
        }
    }
    Ok(DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.link_recipe.clone(),
        files,
        searches,
        absent: Vec::new(),
        preprocessor: None,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SourceDependencies {
    version: String,
    data: SourceDependencyData,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SourceDependencyData {
    source: PathBuf,
    includes: Vec<PathBuf>,
    #[serde(default)]
    imported_modules: Vec<serde_json::Value>,
    #[serde(default)]
    imported_header_units: Vec<serde_json::Value>,
}

fn verify_source_dependencies(
    context: &ToolchainContext,
    bytes: &[u8],
    expected_source: &Path,
    baseline: &DependencyClosure,
) -> Result<bool, String> {
    let paths = source_dependency_paths(bytes, expected_source)?;
    let observed = paths
        .iter()
        .map(|path| identity(path))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let expected = baseline
        .files
        .iter()
        .map(FileDependency::identity)
        .collect::<BTreeSet<_>>();
    Ok(observed == expected && validate(context, baseline)?.is_some())
}

pub(super) fn source_dependency_paths(
    bytes: &[u8],
    expected_source: &Path,
) -> Result<BTreeSet<PathBuf>, String> {
    let report: SourceDependencies = serde_json::from_slice(bytes)
        .map_err(|e| format!("invalid MSVC source dependency JSON: {e}"))?;
    if !matches!(report.version.as_str(), "1.1" | "1.2")
        || !report.data.imported_modules.is_empty()
        || !report.data.imported_header_units.is_empty()
        || canonical(&report.data.source)? != canonical(expected_source)?
    {
        return Err("unsupported or incomplete MSVC source dependency report".into());
    }
    if report.data.includes.is_empty() {
        return Err("MSVC source dependency report did not contain any includes".into());
    }
    Ok(report.data.includes.into_iter().collect())
}

fn preprocessor_witness(preprocessed: &Path, source: &Path) -> Result<PreprocessorWitness, String> {
    let bytes = std::fs::read(preprocessed)
        .map_err(|error| format!("{}: {error}", preprocessed.display()))?;
    Ok(PreprocessorWitness {
        source: snapshot_files([source.to_owned()])?.pop().unwrap(),
        digest: crate::fingerprint::bytes(&bytes),
    })
}

fn make_compile_closure(
    recipe: &str,
    paths: BTreeSet<PathBuf>,
    preprocessed: &Path,
    source: &Path,
) -> Result<DependencyClosure, String> {
    Ok(DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: recipe.into(),
        files: snapshot_files(paths)?,
        searches: Vec::new(),
        absent: Vec::new(),
        preprocessor: Some(preprocessor_witness(preprocessed, source)?),
    })
}

pub(in crate::workspace::toolchain) fn preprocessor_witness_data(
    dependency: &DependencyClosure,
) -> Option<(&Path, &str)> {
    dependency
        .preprocessor
        .as_ref()
        .map(|witness| (witness.source.path.as_path(), witness.digest.as_str()))
}

#[cfg(test)]
pub(in crate::workspace::toolchain) fn add_context_component_for_test(
    context: &mut ToolchainContext,
    path: PathBuf,
) -> Result<(), String> {
    context.components.extend(snapshot_files([path])?);
    context
        .components
        .sort_by(|left, right| left.path.cmp(&right.path));
    Ok(())
}

pub(super) fn roots(toolchain: &Toolchain, name: &str) -> Result<Vec<PathIdentity>, String> {
    let value = toolchain.environment_value(name);
    if value.is_empty() {
        return Err(format!("{name} is required for validated MSVC reuse"));
    }
    std::env::split_paths(&value)
        .map(|path| {
            if path.is_dir() {
                identity(&path)
            } else {
                Err(format!(
                    "{name} directory does not exist: {}",
                    path.display()
                ))
            }
        })
        .collect()
}

pub(super) fn environment_value(toolchain: &Toolchain, name: &str) -> Vec<u16> {
    let value = toolchain.environment_value(name);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        value.encode_wide().collect()
    }
    #[cfg(not(windows))]
    {
        value.to_string_lossy().encode_utf16().collect()
    }
}

#[derive(Clone, Copy, Default)]
struct FingerprintSample {
    paths: u64,
    files: u64,
    bytes: u64,
}

impl FingerprintSample {
    fn record(&self) {
        if self.paths == 0 && self.files == 0 && self.bytes == 0 {
            return;
        }
        crate::metrics::count("fingerprint_paths", self.paths);
        if self.files > 0 {
            crate::metrics::count("fingerprint_files", self.files);
            crate::metrics::count("fingerprint_bytes", self.bytes);
        }
    }

    fn merge(&mut self, other: Self) {
        self.paths += other.paths;
        self.files += other.files;
        self.bytes += other.bytes;
    }
}

fn closure_workers(item_count: usize) -> usize {
    if item_count <= 1 {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(8)
        .min(item_count)
}

fn measure_dependency_path(
    path: &Path,
    sample: &mut FingerprintSample,
) -> Result<FileDependency, String> {
    let PathIdentity { path, target } = identity(path)?;
    sample.paths += 1;
    let (digest, bytes) = crate::fingerprint::file_with_bytes(&path)?;
    sample.files += 1;
    sample.bytes += bytes;
    Ok(FileDependency {
        path,
        target,
        digest,
    })
}

fn measure_file_for_validation(
    path: &Path,
    sample: &mut FingerprintSample,
) -> Option<FileDependency> {
    let PathIdentity {
        path: resolved,
        target,
    } = identity(path).ok()?;
    sample.paths += 1;
    let (digest, bytes) = crate::fingerprint::file_with_bytes(path).ok()?;
    sample.files += 1;
    sample.bytes += bytes;
    Some(FileDependency {
        path: resolved,
        target,
        digest,
    })
}

pub(super) fn snapshot_files(
    paths: impl IntoIterator<Item = PathBuf>,
) -> Result<Vec<FileDependency>, String> {
    let paths = paths.into_iter().collect::<Vec<_>>();
    let workers = closure_workers(paths.len());
    let mut files = if workers <= 1 {
        paths
            .into_iter()
            .map(|path| {
                let PathIdentity { path, target } = identity(&path)?;
                let digest = measured_file(&path)?.0;
                Ok(FileDependency {
                    path,
                    target,
                    digest,
                })
            })
            .collect::<Result<Vec<_>, String>>()?
    } else {
        let _phase = crate::metrics::phase("fingerprint_hash");
        let chunk_size = paths.len().div_ceil(workers);
        let (files, total) = std::thread::scope(|scope| {
            let handles = paths
                .chunks(chunk_size)
                .map(|chunk| {
                    scope.spawn(move || {
                        let mut sample = FingerprintSample::default();
                        let mut part = Vec::with_capacity(chunk.len());
                        for path in chunk {
                            part.push(measure_dependency_path(path, &mut sample)?);
                        }
                        Ok::<_, String>((part, sample))
                    })
                })
                .collect::<Vec<_>>();
            let mut merged = Vec::with_capacity(paths.len());
            let mut total = FingerprintSample::default();
            for handle in handles {
                let (part, sample) = handle
                    .join()
                    .map_err(|_| String::from("snapshot worker panicked"))??;
                merged.extend(part);
                total.merge(sample);
            }
            Ok::<_, String>((merged, total))
        })?;
        total.record();
        files
    };
    files.sort_by(|left, right| left.path.cmp(&right.path));
    files.dedup_by(|left, right| left.path == right.path);
    Ok(files)
}

pub(super) fn snapshot_unique_paths(
    paths: &[PathBuf],
) -> std::collections::BTreeMap<PathBuf, Option<FileDependency>> {
    let workers = closure_workers(paths.len());
    if workers <= 1 {
        return paths
            .iter()
            .map(|path| {
                let dep = (|| {
                    let PathIdentity {
                        path: resolved,
                        target,
                    } = identity(path).ok()?;
                    let (digest, _) = measured_file(path).ok()?;
                    Some(FileDependency {
                        path: resolved,
                        target,
                        digest,
                    })
                })();
                (path.clone(), dep)
            })
            .collect();
    }

    let _phase = crate::metrics::phase("fingerprint_hash");
    let chunk_size = paths.len().div_ceil(workers);
    let (map, total) = std::thread::scope(|scope| {
        let handles = paths
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    let mut sample = FingerprintSample::default();
                    let entries = chunk
                        .iter()
                        .map(|path| (path.clone(), measure_file_for_validation(path, &mut sample)))
                        .collect::<Vec<_>>();
                    (entries, sample)
                })
            })
            .collect::<Vec<_>>();
        let mut map = std::collections::BTreeMap::new();
        let mut total = FingerprintSample::default();
        for handle in handles {
            if let Ok((entries, sample)) = handle.join() {
                map.extend(entries);
                total.merge(sample);
            }
        }
        (map, total)
    });
    total.record();
    map
}

pub(super) fn validate_files(files: &[FileDependency]) -> bool {
    let workers = closure_workers(files.len());
    if workers <= 1 {
        for file in files {
            if identity(&file.path).map(|path| path.target) != Ok(file.target.clone()) {
                return false;
            }
            let Ok((digest, _)) = measured_file(&file.path) else {
                return false;
            };
            if digest != file.digest {
                return false;
            }
        }
        return true;
    }

    let _phase = crate::metrics::phase("fingerprint_hash");
    let failed = &std::sync::atomic::AtomicBool::new(false);
    let chunk_size = files.len().div_ceil(workers);
    let total = std::thread::scope(|scope| {
        let handles = files
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    let mut sample = FingerprintSample::default();
                    for file in chunk {
                        if failed.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        if identity(&file.path).map(|path| path.target) != Ok(file.target.clone()) {
                            failed.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                        sample.paths += 1;
                        let Ok((digest, bytes)) = crate::fingerprint::file_with_bytes(&file.path)
                        else {
                            failed.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        };
                        sample.files += 1;
                        sample.bytes += bytes;
                        if digest != file.digest {
                            failed.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                    }
                    sample
                })
            })
            .collect::<Vec<_>>();
        let mut total = FingerprintSample::default();
        for handle in handles {
            if let Ok(sample) = handle.join() {
                total.merge(sample);
            } else {
                failed.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        total
    });
    total.record();
    !failed.load(std::sync::atomic::Ordering::Relaxed)
}

pub(super) fn validate_paths(paths: &[PathIdentity]) -> bool {
    for path in paths {
        if identity(&path.path).map(|current| current.target) != Ok(path.target.clone()) {
            return false;
        }
    }
    true
}

pub(super) fn validate_absent(paths: &[PathBuf]) -> Result<bool, String> {
    for path in paths {
        crate::metrics::count("fingerprint_paths", 1);
        match std::fs::metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(metadata) if !metadata.is_file() => {}
            Ok(_) => return Ok(false),
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    Ok(true)
}

fn measured_file(path: &Path) -> Result<(String, u64), String> {
    let _phase = crate::metrics::phase("fingerprint_hash");
    crate::metrics::count("fingerprint_paths", 1);
    crate::fingerprint::file_with_bytes(path).map(|(digest, bytes)| {
        crate::metrics::count("fingerprint_files", 1);
        crate::metrics::count("fingerprint_bytes", bytes);
        (digest, bytes)
    })
}

pub(super) fn resolve(
    roots: &[PathIdentity],
    relative: &Path,
) -> Result<Option<PathIdentity>, String> {
    for root in roots {
        let candidate = root.path.join(relative);
        match std::fs::metadata(&candidate) {
            Ok(metadata) if metadata.is_file() => return identity(&candidate).map(Some),
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", candidate.display())),
        }
    }
    Ok(None)
}

pub(super) fn identity(path: &Path) -> Result<PathIdentity, String> {
    let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let target = canonical(&path)?;
    Ok(PathIdentity { path, target })
}

impl FileDependency {
    pub(super) fn identity(&self) -> PathIdentity {
        PathIdentity {
            path: self.path.clone(),
            target: self.target.clone(),
        }
    }
}

pub(super) fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn is_sorted_unique<'a>(mut paths: impl Iterator<Item = &'a PathBuf>) -> bool {
    let Some(mut previous) = paths.next() else {
        return true;
    };
    for path in paths {
        if path <= previous {
            return false;
        }
        previous = path;
    }
    true
}

fn decode_response(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&[0xff, 0xfe]) {
        let words = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        String::from_utf16(&words).map_err(|e| e.to_string())
    } else {
        String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())
    }
}

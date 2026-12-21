use super::{
    CLOSURE_SCHEMA, CompileProof, DependencyClosure, FileDependency, PathIdentity,
    PreprocessorWitness, SearchResolution, ToolchainContext, validate, validate_batch,
};
use crate::toolchain::Toolchain;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(in crate::workspace::toolchain) struct StaticFallback {
    pub(in crate::workspace::toolchain) index: usize,
    files: Vec<FileDependency>,
    source: FileDependency,
}

pub(in crate::workspace::toolchain) struct StaticCompileBatch {
    pub(in crate::workspace::toolchain) closures: Vec<Option<DependencyClosure>>,
    pub(in crate::workspace::toolchain) fallback_inputs: Vec<StaticFallback>,
}

fn collect_snapshot_subset(
    paths: &BTreeSet<PathBuf>,
    snapshots: &BTreeMap<PathBuf, Option<FileDependency>>,
) -> Result<Vec<FileDependency>, String> {
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let entry = snapshots
            .get(path)
            .and_then(Clone::clone)
            .ok_or_else(|| format!("unable to snapshot {}", path.display()))?;
        files.push(entry);
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    files.dedup_by(|left, right| left.path == right.path);
    Ok(files)
}

pub(in crate::workspace::toolchain) fn compile(
    context: &ToolchainContext,
    report: &Path,
    preprocessed: &Path,
    source: &Path,
    allow_empty: bool,
) -> Result<DependencyClosure, String> {
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    let paths = source_dependency_paths_with_options(&bytes, source, allow_empty)?;
    let files = snapshot_files(paths)?;
    let source_file = snapshot_single_file(source)?;
    make_preprocessor_closure(
        context,
        StaticFallback {
            index: 0,
            files,
            source: source_file,
        },
        preprocessed,
    )
}

pub(in crate::workspace::toolchain) fn compile_static(
    context: &ToolchainContext,
    report: &Path,
    source: &Path,
    allow_empty: bool,
    predefined: Option<&super::MacroOperands<'_>>,
) -> Result<Option<DependencyClosure>, String> {
    // The scanner models source directives. Command-line macros can expand
    // to directives such as _Pragma, so require compiler transcript replay.
    if context.command_line_defines {
        return Ok(None);
    }
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    let paths = source_dependency_paths_with_options(&bytes, source, allow_empty)?;
    let source_dir = identity(
        source
            .parent()
            .ok_or("C source requires a parent directory")?,
    )?;
    let mut unique = paths.clone();
    unique.insert(source.to_path_buf());
    let unique_list = unique.into_iter().collect::<Vec<_>>();
    let snapshots = snapshot_unique_paths(&unique_list);
    let source_file = snapshots
        .get(source)
        .and_then(Clone::clone)
        .ok_or_else(|| format!("unable to snapshot {}", source.display()))?;
    let files = collect_snapshot_subset(&paths, &snapshots)?;
    let mut scan_cache = BTreeMap::new();
    let mut search_cache = BTreeMap::new();
    let mut file_exists_cache = BTreeMap::new();
    let Some((searches, absent, present)) = super::include_scan::prove_static_closure(
        &source_file,
        &files,
        &context.include_roots,
        &mut scan_cache,
        &mut search_cache,
        &mut file_exists_cache,
        predefined,
    )?
    else {
        return Ok(None);
    };
    crate::metrics::count("static_dependency_captures", 1);
    Ok(Some(DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files,
        searches,
        absent,
        present,
        compile_proof: Some(CompileProof::Static {
            source: source_file,
            source_dir,
        }),
    }))
}

pub(in crate::workspace::toolchain) fn verify_compile(
    context: &ToolchainContext,
    report: &Path,
    source: &Path,
    baseline: &DependencyClosure,
    allow_empty: bool,
) -> Result<bool, String> {
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    verify_source_dependencies(context, &bytes, source, baseline, allow_empty)
}

fn collect_source_dependency_reports(
    directory: &Path,
    input_count: usize,
) -> Result<BTreeMap<PathBuf, Vec<u8>>, String> {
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
    if reports.len() != input_count {
        return Err(format!(
            "MSVC emitted {} source dependency reports for {} inputs",
            reports.len(),
            input_count
        ));
    }
    Ok(reports)
}

pub(in crate::workspace::toolchain) fn compile_many_static(
    context: &ToolchainContext,
    directory: &Path,
    inputs: &[(PathBuf, PathBuf)],
    allow_empty: bool,
    predefined: Option<&super::MacroOperands<'_>>,
) -> Result<StaticCompileBatch, String> {
    let mut reports = collect_source_dependency_reports(directory, inputs.len())?;
    let mut per_input_paths = Vec::with_capacity(inputs.len());
    for (source, _) in inputs {
        let source_key = canonical(source)?;
        let bytes = reports
            .remove(&source_key)
            .ok_or_else(|| format!("MSVC omitted dependencies for {}", source.display()))?;
        per_input_paths.push(source_dependency_paths_with_options(
            &bytes,
            source,
            allow_empty,
        )?);
    }
    prove_compile_batch(context, inputs, &per_input_paths, false, predefined)
}

pub(in crate::workspace::toolchain) fn compile_depfile(
    context: &ToolchainContext,
    source: &Path,
    depfile: &Path,
    predefined: Option<&super::MacroOperands<'_>>,
) -> Result<StaticCompileBatch, String> {
    let paths = parse_depfile_headers(depfile, source)?;
    let single = [(source.to_path_buf(), depfile.to_path_buf())];
    prove_compile_batch(context, &single, &[paths], true, predefined)
}

pub(in crate::workspace::toolchain) fn compile_static_pairs(
    context: &ToolchainContext,
    discovery_pairs: &[(PathBuf, PathBuf)],
    allow_empty: bool,
    predefined: Option<&super::MacroOperands<'_>>,
) -> Result<StaticCompileBatch, String> {
    let mut per_input_paths = Vec::with_capacity(discovery_pairs.len());
    for (source, report) in discovery_pairs {
        let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
        per_input_paths.push(source_dependency_paths_with_options(
            &bytes,
            source,
            allow_empty,
        )?);
    }
    prove_compile_batch(
        context,
        discovery_pairs,
        &per_input_paths,
        false,
        predefined,
    )
}

pub(in crate::workspace::toolchain) fn compile_many_depfile(
    context: &ToolchainContext,
    discovery_pairs: &[(PathBuf, PathBuf)],
    predefined: Option<&super::MacroOperands<'_>>,
) -> Result<StaticCompileBatch, String> {
    let mut per_input_paths = Vec::with_capacity(discovery_pairs.len());
    for (source, depfile) in discovery_pairs {
        per_input_paths.push(parse_depfile_headers(depfile, source)?);
    }
    prove_compile_batch(context, discovery_pairs, &per_input_paths, true, predefined)
}

fn prove_compile_batch(
    context: &ToolchainContext,
    inputs: &[(PathBuf, PathBuf)],
    per_input_paths: &[BTreeSet<PathBuf>],
    depfile_mode: bool,
    predefined: Option<&super::MacroOperands<'_>>,
) -> Result<StaticCompileBatch, String> {
    let mut unique = BTreeSet::new();
    for ((source, _), paths) in inputs.iter().zip(per_input_paths) {
        unique.extend(paths.iter().cloned());
        unique.insert(source.clone());
    }

    let unique_list = unique.into_iter().collect::<Vec<_>>();
    let snapshots = snapshot_unique_paths(&unique_list);
    let implicit_sdk_settings = context
        .apple_sdk_settings
        .as_ref()
        .and_then(|settings| snapshots.get(&settings.path)?.as_ref())
        .filter(|file| {
            std::fs::read(&file.path).is_ok_and(|bytes| {
                crate::fingerprint::bytes(&bytes) == file.digest
                    && context.is_apple_sdk_settings(file, &bytes)
            })
        });
    let mut scan_cache = BTreeMap::new();
    let mut apple_scans = BTreeMap::new();
    let mut apple_topology = super::apple_topology::TopologySnapshot::default();
    let mut search_cache = BTreeMap::new();
    let mut file_exists_cache = BTreeMap::new();
    let mut dir_cache: BTreeMap<PathBuf, PathIdentity> = BTreeMap::new();
    let mut closures = Vec::with_capacity(inputs.len());
    let mut fallback_inputs = Vec::new();
    let mut static_captures = 0u64;

    for (index, ((source, _), paths)) in inputs.iter().zip(per_input_paths.iter()).enumerate() {
        let source_file = snapshots
            .get(source)
            .and_then(Clone::clone)
            .ok_or_else(|| format!("unable to snapshot {}", source.display()))?;
        let files = collect_snapshot_subset(paths, &snapshots)?;
        let parent = source
            .parent()
            .ok_or("C source requires a parent directory")?;
        let source_dir = if let Some(cached) = dir_cache.get(parent) {
            cached.clone()
        } else {
            let resolved = identity(parent)?;
            dir_cache.insert(parent.to_path_buf(), resolved.clone());
            resolved
        };
        // Generated units require the Apple lookup proof. For native sources,
        // try the narrower depfile proof before watching all Apple lookups.
        // Implicit Darwin frameworks can shadow flat includes. Require the
        // framework-bundle checks or a transcript before reusing these objects.
        let witness = if context.command_line_defines
            || context.implicit_darwin_frameworks
            || context.apple_topology == super::AppleTopologyMode::Required
        {
            None
        } else if depfile_mode {
            let msvc_extensions = cfg!(windows)
                || matches!(
                    context.driver(),
                    super::ToolchainDriver::Depfile(zeo_build::native::DriverKind::ClangCl)
                );
            super::include_scan::prove_depfile_closure(
                &source_file,
                &files,
                &context.include_roots,
                super::include_scan::DepfilePreprocessor {
                    msvc_extensions,
                    predefined,
                },
                &mut scan_cache,
                &mut file_exists_cache,
                implicit_sdk_settings,
            )?
        } else {
            super::include_scan::prove_static_closure(
                &source_file,
                &files,
                &context.include_roots,
                &mut scan_cache,
                &mut search_cache,
                &mut file_exists_cache,
                predefined,
            )?
        };
        if witness.is_none()
            && context.apple_topology != super::AppleTopologyMode::Disabled
            && !context.command_line_defines
            && let Some(topology) = super::apple_topology::capture(
                &source_file,
                &files,
                implicit_sdk_settings,
                &context.include_roots,
                &mut apple_scans,
                &mut apple_topology,
                predefined,
            )?
        {
            static_captures += 1;
            closures.push(Some(DependencyClosure {
                schema: CLOSURE_SCHEMA.into(),
                recipe: context.compile_recipe.clone(),
                files,
                searches: Vec::new(),
                absent: Vec::new(),
                present: Vec::new(),
                compile_proof: Some(CompileProof::Apple {
                    source: source_file,
                    source_dir,
                    topology,
                }),
            }));
            continue;
        }
        if let Some((searches, absent, present)) = witness {
            static_captures += 1;
            let compile_proof = if depfile_mode {
                CompileProof::Depfile {
                    source: source_file,
                    source_dir,
                }
            } else {
                CompileProof::Static {
                    source: source_file,
                    source_dir,
                }
            };
            closures.push(Some(DependencyClosure {
                schema: CLOSURE_SCHEMA.into(),
                recipe: context.compile_recipe.clone(),
                files,
                searches,
                absent,
                present,
                compile_proof: Some(compile_proof),
            }));
        } else {
            closures.push(None);
            fallback_inputs.push(StaticFallback {
                index,
                files,
                source: source_file,
            });
        }
    }
    if static_captures > 0 {
        crate::metrics::count("static_dependency_captures", static_captures);
    }
    Ok(StaticCompileBatch {
        closures,
        fallback_inputs,
    })
}

pub(in crate::workspace::toolchain) fn verify_compile_many(
    context: &ToolchainContext,
    directory: &Path,
    inputs: &[(PathBuf, PathBuf)],
    baselines: &[DependencyClosure],
    allow_empty: bool,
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
    let baseline_refs = baselines.iter().collect::<Vec<_>>();
    if validate_batch(context, &baseline_refs)?
        .into_iter()
        .any(|id| id.is_none())
    {
        return Ok(false);
    }
    for ((source, _), baseline) in inputs.iter().zip(baselines) {
        let source_key = canonical(source)?;
        let Some(bytes) = reports.remove(&source_key) else {
            return Ok(false);
        };
        if !observed_dependencies_match(&bytes, source, baseline, allow_empty)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(in crate::workspace::toolchain) fn verify_compile_depfile(
    context: &ToolchainContext,
    depfile: &Path,
    source: &Path,
    baseline: &DependencyClosure,
) -> Result<bool, String> {
    let observed_paths = parse_depfile_headers(depfile, source)?;
    Ok(observed_header_paths_match(&observed_paths, baseline)?
        && validate(context, baseline)?.is_some())
}

pub(in crate::workspace::toolchain) fn verify_compile_many_depfile(
    context: &ToolchainContext,
    dependency_pairs: &[(PathBuf, PathBuf)],
    baselines: &[DependencyClosure],
) -> Result<bool, String> {
    if dependency_pairs.len() != baselines.len() {
        return Ok(false);
    }
    let baseline_refs = baselines.iter().collect::<Vec<_>>();
    if validate_batch(context, &baseline_refs)?
        .into_iter()
        .any(|id| id.is_none())
    {
        return Ok(false);
    }
    for ((source, depfile), baseline) in dependency_pairs.iter().zip(baselines) {
        let observed_paths = parse_depfile_headers(depfile, source)?;
        if !observed_header_paths_match(&observed_paths, baseline)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn parse_depfile_headers(
    depfile: &Path,
    expected_source: &Path,
) -> Result<BTreeSet<PathBuf>, String> {
    let bytes =
        std::fs::read(depfile).map_err(|error| format!("{}: {error}", depfile.display()))?;
    let base_dir = expected_source
        .parent()
        .ok_or("C source requires a parent directory")?;
    let resolved = zeo_build::native::resolve_depfile_paths(&bytes, base_dir)?;
    let expected_canon = canonical(expected_source)?;
    let mut found_source = false;
    let mut headers = BTreeSet::new();
    for path in resolved {
        if canonical(&path)? == expected_canon {
            found_source = true;
        } else {
            headers.insert(path);
        }
    }
    if !found_source {
        return Err("C compiler depfile omitted its translation unit".into());
    }
    Ok(headers)
}

fn observed_header_paths_match(
    paths: &BTreeSet<PathBuf>,
    baseline: &DependencyClosure,
) -> Result<bool, String> {
    let observed = paths
        .iter()
        .map(|path| identity(path))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let expected = baseline
        .files
        .iter()
        .map(FileDependency::identity)
        .collect::<BTreeSet<_>>();
    Ok(observed == expected)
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
        present: Vec::new(),
        compile_proof: None,
    })
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(in crate::workspace::toolchain) fn apple_link(
    context: &ToolchainContext,
    probe: &super::super::apple::AppleProbe,
    report: &Path,
    output: &Path,
    explicit: &[PathBuf],
    started: std::time::SystemTime,
) -> Result<Option<DependencyClosure>, String> {
    use super::super::apple::{path_missing, stable_since};
    let Some(mut dependencies) = std::fs::read(report)
        .ok()
        .and_then(|bytes| zeo_build::native::parse_apple_link_dependencies(&bytes, output))
    else {
        return Ok(None);
    };
    let explicit_paths = explicit.iter().cloned().collect::<BTreeSet<_>>();
    let explicit = explicit
        .iter()
        .map(|path| canonical(path))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut reported_explicit = BTreeSet::new();
    for path in &dependencies.inputs {
        if let Ok(resolved) = canonical(path)
            && explicit.contains(&resolved)
        {
            reported_explicit.insert(resolved);
        }
    }
    // Zeo already binds the explicit input bytes to the image key.
    if explicit != reported_explicit
        || !probe.covers_link_inputs(dependencies.inputs.iter().map(PathBuf::as_path))
    {
        return Ok(None);
    }
    dependencies
        .inputs
        .retain(|path| !explicit_paths.contains(path) && !reported_explicit.contains(path));
    let changed = || "native link dependencies changed during the build; retry".to_owned();
    if dependencies
        .inputs
        .iter()
        .chain(&dependencies.missing)
        .any(|path| !stable_since(path, started, true))
    {
        return Err(changed());
    }
    if dependencies.inputs.iter().any(|path| !path.is_file())
        || !dependencies.missing.iter().all(|path| path_missing(path))
    {
        return Ok(None);
    }
    let paths = dependencies.inputs.iter().cloned().collect::<Vec<_>>();
    let mut snapshots = snapshot_apple_paths(&paths, probe);
    let files = paths
        .iter()
        .map(|path| snapshots.remove(path).flatten().ok_or_else(changed))
        .collect::<Result<Vec<_>, String>>()?;
    if dependencies
        .inputs
        .iter()
        .chain(&dependencies.missing)
        .any(|path| !stable_since(path, started, true))
        || !dependencies.missing.iter().all(|path| path_missing(path))
    {
        return Err(changed());
    }
    Ok(Some(DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.link_recipe.clone(),
        files,
        searches: Vec::new(),
        absent: dependencies.missing.into_iter().collect(),
        present: Vec::new(),
        compile_proof: None,
    }))
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn snapshot_apple_paths(
    paths: &[PathBuf],
    probe: &super::super::apple::AppleProbe,
) -> BTreeMap<PathBuf, Option<FileDependency>> {
    let _phase = crate::metrics::phase("fingerprint_hash");
    paths
        .iter()
        .map(|path| {
            let file = (|| {
                let PathIdentity { path, target } = identity(path).ok()?;
                crate::metrics::count("fingerprint_paths", 1);
                let digest = probe.digest(&target)?;
                Some(FileDependency {
                    path,
                    target,
                    digest,
                })
            })();
            (path.clone(), file)
        })
        .collect()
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

fn observed_dependencies_match(
    bytes: &[u8],
    expected_source: &Path,
    baseline: &DependencyClosure,
    allow_empty: bool,
) -> Result<bool, String> {
    let paths = source_dependency_paths_with_options(bytes, expected_source, allow_empty)?;
    let observed = paths
        .iter()
        .map(|path| identity(path))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let expected = baseline
        .files
        .iter()
        .map(FileDependency::identity)
        .collect::<BTreeSet<_>>();
    Ok(observed == expected)
}

fn verify_source_dependencies(
    context: &ToolchainContext,
    bytes: &[u8],
    expected_source: &Path,
    baseline: &DependencyClosure,
    allow_empty: bool,
) -> Result<bool, String> {
    Ok(
        observed_dependencies_match(bytes, expected_source, baseline, allow_empty)?
            && validate(context, baseline)?.is_some(),
    )
}

#[cfg(test)]
pub(super) fn source_dependency_paths(
    bytes: &[u8],
    expected_source: &Path,
) -> Result<BTreeSet<PathBuf>, String> {
    source_dependency_paths_with_options(bytes, expected_source, false)
}

fn source_dependency_paths_with_options(
    bytes: &[u8],
    expected_source: &Path,
    allow_empty: bool,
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
    if !allow_empty && report.data.includes.is_empty() {
        return Err("MSVC source dependency report did not contain any includes".into());
    }
    Ok(report.data.includes.into_iter().collect())
}

fn snapshot_single_file(path: &Path) -> Result<FileDependency, String> {
    let PathIdentity { path, target } = identity(path)?;
    let digest = measured_file(&path)?.0;
    Ok(FileDependency {
        path,
        target,
        digest,
    })
}

pub(in crate::workspace::toolchain) fn make_preprocessor_closure(
    context: &ToolchainContext,
    fallback: StaticFallback,
    preprocessed: &Path,
) -> Result<DependencyClosure, String> {
    let bytes = std::fs::read(preprocessed)
        .map_err(|error| format!("{}: {error}", preprocessed.display()))?;
    let digest = crate::fingerprint::bytes(&bytes);
    crate::metrics::count("transcript_dependency_captures", 1);
    Ok(DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files: fallback.files,
        searches: Vec::new(),
        absent: Vec::new(),
        present: Vec::new(),
        compile_proof: Some(CompileProof::Preprocessor(PreprocessorWitness {
            source: fallback.source,
            digest,
        })),
    })
}

pub(in crate::workspace::toolchain) fn preprocessor_witness_data(
    dependency: &DependencyClosure,
) -> Option<(&Path, &str)> {
    match &dependency.compile_proof {
        Some(CompileProof::Preprocessor(witness)) => {
            Some((witness.source.path.as_path(), witness.digest.as_str()))
        }
        _ => None,
    }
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

fn path_is_file(path: &Path) -> Result<bool, String> {
    crate::metrics::count("fingerprint_paths", 1);
    match std::fs::metadata(path) {
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Ok(metadata) if !metadata.is_file() => Ok(false),
        Ok(_) => Ok(true),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

pub(super) fn validate_existence(paths: &[PathBuf], expected: bool) -> Result<bool, String> {
    for path in paths {
        if path_is_file(path)? != expected {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn validate_existence_cached(
    paths: &[PathBuf],
    expected: bool,
    cache: &mut BTreeMap<PathBuf, bool>,
) -> Result<bool, String> {
    for path in paths {
        let exists = if let Some(&cached) = cache.get(path) {
            cached
        } else {
            let exists = path_is_file(path)?;
            cache.insert(path.clone(), exists);
            exists
        };
        if exists != expected {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
pub(super) fn validate_absent(paths: &[PathBuf]) -> Result<bool, String> {
    validate_existence(paths, false)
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
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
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

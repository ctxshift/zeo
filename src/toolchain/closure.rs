use super::Toolchain;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const CONTEXT_SCHEMA: &str = "zeo-msvc-context-v3";
const CLOSURE_SCHEMA: &str = "zeo-msvc-dependency-closure-v4";
const COMPILE: u8 = 1;
const LINK: u8 = 2;
const ARCHIVE: u8 = 4;
const ALL_ROLES: u8 = COMPILE | LINK | ARCHIVE;

#[derive(Clone, Copy)]
enum ComponentRoot {
    ToolBin,
    System32,
}

struct ComponentSpec {
    name: &'static str,
    root: ComponentRoot,
    roles: u8,
}

const COMPONENT_SPECS: &[ComponentSpec] = &[
    ComponentSpec {
        name: "cl.exe",
        root: ComponentRoot::ToolBin,
        roles: COMPILE | LINK,
    },
    ComponentSpec {
        name: "cl.exe.config",
        root: ComponentRoot::ToolBin,
        roles: COMPILE,
    },
    ComponentSpec {
        name: "c1.dll",
        root: ComponentRoot::ToolBin,
        roles: COMPILE,
    },
    ComponentSpec {
        name: "c2.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "link.exe",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "link.exe.config",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "lib.exe",
        root: ComponentRoot::ToolBin,
        roles: ARCHIVE,
    },
    ComponentSpec {
        name: "mspdb140.dll",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "mspdbcore.dll",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "mspdbsrv.exe",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "mspdbst.dll",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "mspft140.dll",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "msobj140.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "msvcdis140.dll",
        root: ComponentRoot::ToolBin,
        roles: LINK | ARCHIVE,
    },
    ComponentSpec {
        name: "msvcp140.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "msvcp140_1.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "msvcp140_2.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "msvcp140_atomic_wait.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "vcruntime140.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "vcruntime140_1.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "vcruntime140_threads.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "pgodb140.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "tbbmalloc.dll",
        root: ComponentRoot::ToolBin,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "advapi32.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "dbghelp.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "imagehlp.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "kernel32.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "kernelbase.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "mscoree.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "ntdll.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "ole32.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "oleaut32.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "psapi.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "shlwapi.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "ucrtbase.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "user32.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "version.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
    ComponentSpec {
        name: "xmllite.dll",
        root: ComponentRoot::System32,
        roles: ALL_ROLES,
    },
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ToolchainContext {
    schema: String,
    compile_recipe: String,
    link_recipe: String,
    archive_recipe: String,
    components: Vec<FileDependency>,
    include_roots: Vec<PathIdentity>,
    library_roots: Vec<PathIdentity>,
    environment: BTreeMap<String, Vec<u16>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct DependencyClosure {
    schema: String,
    recipe: String,
    files: Vec<FileDependency>,
    searches: Vec<SearchResolution>,
    absent: Vec<PathBuf>,
    preprocessor: Option<PreprocessorWitness>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PreprocessorWitness {
    source: FileDependency,
    digest: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
struct PathIdentity {
    path: PathBuf,
    target: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct FileDependency {
    path: PathBuf,
    target: PathBuf,
    digest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SearchResolution {
    roots: Vec<PathIdentity>,
    relative: PathBuf,
    selected: PathIdentity,
}

impl ToolchainContext {
    pub(crate) fn compile_identity(&self) -> &str {
        &self.compile_recipe
    }

    pub(crate) fn link_identity(&self, archive: bool) -> &str {
        if archive {
            &self.archive_recipe
        } else {
            &self.link_recipe
        }
    }
}

pub(super) fn context(toolchain: &Toolchain, bin: &Path) -> Result<ToolchainContext, String> {
    let include_roots = roots(toolchain, "INCLUDE")?;
    let library_roots = roots(toolchain, "LIB")?;
    let environment = ["INCLUDE", "LIB", "PATH", "TMP", "TEMP", "SystemRoot"]
        .into_iter()
        .map(|name| (name.to_owned(), environment_value(toolchain, name)))
        .collect::<BTreeMap<_, _>>();

    // This is an explicit description of the components used by the supported
    // x64 MSVC C pipeline. PDB/runtime components are part of the supported
    // layout because link.exe loads them for /DEBUG:FULL and the tools import
    // their adjacent runtimes. Other layouts conservatively disable reuse.
    let system_root = std::env::var_os("SystemRoot")
        .filter(|value| !value.is_empty())
        .ok_or("SystemRoot is required for validated MSVC reuse")?;
    let system = PathBuf::from(system_root).join("System32");
    let mut component_paths = Vec::new();
    for spec in COMPONENT_SPECS {
        let path = match spec.root {
            ComponentRoot::ToolBin => bin.join(spec.name),
            ComponentRoot::System32 => system.join(spec.name),
        };
        if !path.is_file() {
            return Err(format!(
                "supported MSVC layout is incomplete: {} is missing",
                path.display()
            ));
        }
        component_paths.push(path);
    }
    component_paths.sort();
    let components = snapshot_files(component_paths)?;
    let component = |role: u8| {
        components
            .iter()
            .filter(|file| {
                file.path.file_name().is_some_and(|name| {
                    COMPONENT_SPECS
                        .iter()
                        .any(|spec| spec.roles & role != 0 && name.eq_ignore_ascii_case(spec.name))
                })
            })
            .collect::<Vec<_>>()
    };
    let compile_components = component(COMPILE);
    let link_components = component(LINK);
    // lib.exe is a linker stub in supported MSVC installations and can execute
    // link.exe /LIB. Archive identity therefore includes the complete linker
    // component set as well as the stub itself.
    let archive_components = component(ARCHIVE);
    let mut compile_flags = vec![
        "/nologo",
        "/std:c11",
        "/TC",
        "/c",
        "controlled current directory = generated C directory",
        "/Zs discovery",
        "/sourceDependencies discovery and production",
        "/P preprocessor transcript discovery and validation",
    ];
    if toolchain.profile.name == "iteration" && toolchain.aggressive_inlining {
        compile_flags.push("/Ob3");
    }
    let compile_recipe = recipe(
        toolchain,
        &environment,
        "compile",
        &compile_components,
        &include_roots,
        &["INCLUDE", "PATH", "TMP", "TEMP", "SystemRoot"],
        &compile_flags,
    );
    let link_recipe = recipe(
        toolchain,
        &environment,
        "link",
        &link_components,
        &library_roots,
        &["LIB", "PATH", "TMP", "TEMP", "SystemRoot"],
        &[
            "/nologo",
            "/INCREMENTAL:NO",
            "/LINKREPROFULLPATHRSP",
            "/VERBOSE:LIB",
        ],
    );
    let archive_recipe = recipe(
        toolchain,
        &environment,
        "archive",
        &archive_components,
        &[],
        &["PATH", "TMP", "TEMP", "SystemRoot"],
        &["/NOLOGO"],
    );
    Ok(ToolchainContext {
        schema: CONTEXT_SCHEMA.into(),
        compile_recipe,
        link_recipe,
        archive_recipe,
        components,
        include_roots,
        library_roots,
        environment,
    })
}

fn recipe(
    toolchain: &Toolchain,
    environment: &BTreeMap<String, Vec<u16>>,
    role: &str,
    files: &[&FileDependency],
    roots: &[PathIdentity],
    variables: &[&str],
    flags: &[&str],
) -> String {
    crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            CONTEXT_SCHEMA,
            role,
            files,
            roots,
            variables
                .iter()
                .map(|name| (*name, environment.get(*name).unwrap()))
                .collect::<Vec<_>>(),
            flags,
            toolchain.floating,
            toolchain.threads,
        ))
        .unwrap(),
    )
}

pub(super) fn validate_context(
    toolchain: &Toolchain,
    context: &ToolchainContext,
) -> Result<bool, String> {
    if context.schema != CONTEXT_SCHEMA
        || context.environment.iter().any(|(name, expected)| {
            environment_value(toolchain, name).as_slice() != expected.as_slice()
        })
    {
        return Ok(false);
    }
    Ok(validate_paths(&context.include_roots)?
        && validate_paths(&context.library_roots)?
        && validate_files(&context.components)?)
}

pub(super) fn validate(
    context: &ToolchainContext,
    dependency: &DependencyClosure,
) -> Result<Option<String>, String> {
    let source_valid = match &dependency.preprocessor {
        Some(witness) => validate_files(std::slice::from_ref(&witness.source))?,
        None => true,
    };
    if dependency.schema != CLOSURE_SCHEMA
        || !matches!(
            dependency.recipe.as_str(),
            recipe if recipe == context.compile_recipe || recipe == context.link_recipe
        )
        || !is_sorted_unique(dependency.files.iter().map(|file| &file.path))
        || !validate_files(&dependency.files)?
        || !validate_absent(&dependency.absent)?
        || (dependency.recipe == context.compile_recipe && dependency.preprocessor.is_none())
        || (dependency.recipe != context.compile_recipe && dependency.preprocessor.is_some())
        || !source_valid
    {
        return Ok(None);
    }
    let expected_roots = if dependency.recipe == context.compile_recipe {
        &context.include_roots
    } else {
        &context.library_roots
    };
    for search in &dependency.searches {
        if search.roots.is_empty()
            || &search.roots != expected_roots
            || !dependency
                .files
                .iter()
                .any(|file| file.target == search.selected.target)
            || resolve(&search.roots, &search.relative)? != Some(search.selected.clone())
        {
            return Ok(None);
        }
    }
    let bytes = serde_json::to_vec(dependency).map_err(|e| e.to_string())?;
    Ok(Some(crate::fingerprint::bytes(&bytes)))
}

pub(super) fn compile(
    context: &ToolchainContext,
    report: &Path,
    preprocessed: &Path,
    source: &Path,
) -> Result<DependencyClosure, String> {
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    let paths = source_dependency_paths(&bytes, source)?;
    make_compile_closure(&context.compile_recipe, paths, preprocessed, source)
}

pub(super) fn verify_compile(
    context: &ToolchainContext,
    report: &Path,
    source: &Path,
    baseline: &DependencyClosure,
) -> Result<bool, String> {
    let bytes = std::fs::read(report).map_err(|e| format!("{}: {e}", report.display()))?;
    verify_source_dependencies(context, &bytes, source, baseline)
}

pub(super) fn compile_many(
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

pub(super) fn verify_compile_many(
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

pub(super) fn link(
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

#[cfg(test)]
fn parse_source_dependencies(
    context: &ToolchainContext,
    bytes: &[u8],
    expected_source: &Path,
) -> Result<DependencyClosure, String> {
    let files = source_dependency_paths(bytes, expected_source)?;
    make_closure_with_trace(
        &context.compile_recipe,
        files,
        &context.include_roots,
        Some(expected_source),
        false,
        None,
    )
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

fn source_dependency_paths(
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

#[cfg(test)]
#[derive(Default)]
struct IncludeTrace {
    includes: BTreeSet<LiteralInclude>,
    bindings: BTreeMap<(String, usize), IncludeBinding>,
}

#[derive(Clone, Eq, PartialEq)]
#[cfg(test)]
struct IncludeBinding {
    selected: PathBuf,
    selected_marker: String,
    quoted_directories: Vec<PathBuf>,
}

#[cfg(test)]
struct TraceFrame {
    path: PathBuf,
    marker: String,
}

#[cfg(test)]
fn marker_key(value: &str) -> String {
    if cfg!(windows) {
        let value = value.replace('/', "\\").to_ascii_lowercase();
        if let Some(value) = value.strip_prefix("\\\\?\\unc\\") {
            format!("\\\\{value}")
        } else {
            value.strip_prefix("\\\\?\\").unwrap_or(&value).to_owned()
        }
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
fn path_marker_key(path: &Path) -> Result<String, String> {
    let path = canonical(path)?;
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not Unicode", path.display()))?;
    Ok(marker_key(text))
}

#[cfg(test)]
fn lexical_marker_key(path: &Path) -> Result<String, String> {
    let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not Unicode", path.display()))?;
    Ok(marker_key(text))
}

#[cfg(test)]
fn parse_output_marker(line: &str) -> Result<Option<(usize, String)>, String> {
    let line = line.trim_start();
    let Some(marker) = line.strip_prefix("#line") else {
        return Ok(None);
    };
    if !marker.starts_with(char::is_whitespace) {
        return Ok(None);
    }
    let marker = marker.trim_start();
    let digits = marker.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return Err("MSVC preprocessor emitted a malformed line marker".into());
    }
    let next_line = marker[..digits]
        .parse::<usize>()
        .map_err(|_| "MSVC preprocessor emitted an invalid line number")?;
    let encoded = marker[digits..].trim_start();
    let value = serde_json::from_str::<String>(encoded)
        .map_err(|_| "MSVC preprocessor emitted an invalid marker path")?;
    Ok(Some((next_line, marker_key(&value))))
}

#[cfg(test)]
fn include_trace(
    path: &Path,
    source: &Path,
    dependencies: &BTreeSet<PathBuf>,
) -> Result<IncludeTrace, String> {
    let source_input = source.to_owned();
    let source = canonical(&source_input)?;
    let dependency_inputs = dependencies
        .iter()
        .map(|path| Ok((path.clone(), canonical(path)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let dependencies = dependency_inputs
        .iter()
        .map(|(_, target)| target.clone())
        .collect::<BTreeSet<_>>();
    let mut owners = BTreeMap::<String, PathBuf>::new();
    let mut trace = IncludeTrace::default();
    for (input, physical) in std::iter::once((&source_input, &source)).chain(
        dependency_inputs
            .iter()
            .map(|(input, target)| (input, target)),
    ) {
        let scan = scan_includes(input)?;
        let lexical = lexical_marker_key(input)?;
        if owners
            .insert(lexical, physical.clone())
            .is_some_and(|old| old != *physical)
        {
            return Err("MSVC line-marker name refers to multiple inputs".into());
        }
        for name in scan.marker_names {
            if owners
                .insert(name, physical.clone())
                .is_some_and(|old| old != *physical)
            {
                return Err("MSVC line-marker name refers to multiple inputs".into());
            }
        }
        trace.includes.extend(scan.includes);
    }
    let sites = trace
        .includes
        .iter()
        .map(|include| {
            (
                (include.marker_origin.clone(), include.marker_line),
                include,
            )
        })
        .collect::<BTreeMap<_, _>>();
    if sites.len() != trace.includes.len() {
        return Err("multiple literal includes share one MSVC line-marker coordinate".into());
    }

    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut stack = Vec::<TraceFrame>::new();
    let mut seen = BTreeSet::new();
    let mut markers = 0;
    for line in text.lines() {
        let Some((next_line, name)) = parse_output_marker(line)? else {
            if stack.is_empty() && !line.trim().is_empty() {
                return Err("MSVC preprocessor emitted content before its source marker".into());
            }
            continue;
        };
        markers += 1;
        let owner = owners
            .get(&name)
            .ok_or_else(|| format!("MSVC emitted an unrecognized line-marker path {name:?}"))?;
        if stack.is_empty() {
            if owner != &source {
                return Err("MSVC preprocessor trace did not start in the source file".into());
            }
            stack.push(TraceFrame {
                path: owner.clone(),
                marker: name,
            });
            continue;
        }
        if stack.last().is_some_and(|frame| frame.path == *owner) {
            continue;
        }
        if stack.len() >= 2
            && stack
                .get(stack.len() - 2)
                .is_some_and(|frame| frame.path == *owner)
        {
            let selected = stack.pop().unwrap();
            if next_line == 0 {
                return Err("MSVC preprocessor emitted a zero return line".into());
            }
            let coordinate = (name.clone(), next_line - 1);
            let include = sites.get(&coordinate).ok_or_else(|| {
                "MSVC include return could not be bound to a literal include site".to_owned()
            })?;
            if include.origin != *owner {
                return Err("MSVC include return was bound to the wrong physical input".into());
            }
            let quoted_directories = stack
                .iter()
                .rev()
                .filter_map(|frame| frame.path.parent().map(Path::to_path_buf))
                .collect();
            let binding = IncludeBinding {
                selected: selected.path,
                selected_marker: selected.marker,
                quoted_directories,
            };
            if trace
                .bindings
                .insert(coordinate, binding.clone())
                .is_some_and(|old| old != binding)
            {
                return Err("one literal include site selected multiple inputs".into());
            }
            continue;
        }
        if stack.iter().any(|frame| frame.path == *owner) || !dependencies.contains(owner) {
            return Err("MSVC preprocessor trace has an unsupported file transition".into());
        }
        seen.insert(owner.clone());
        stack.push(TraceFrame {
            path: owner.clone(),
            marker: name,
        });
    }
    if markers == 0 || stack.len() != 1 || stack[0].path != source || seen != dependencies {
        return Err("MSVC preprocessor trace is partial or incomplete".into());
    }
    Ok(trace)
}

#[cfg(test)]
fn make_closure(
    recipe: &str,
    paths: BTreeSet<PathBuf>,
    roots: &[PathIdentity],
    source: Option<&Path>,
    libraries_only: bool,
) -> Result<DependencyClosure, String> {
    make_closure_with_trace(recipe, paths, roots, source, libraries_only, None)
}

#[cfg(test)]
fn make_closure_with_trace(
    recipe: &str,
    paths: BTreeSet<PathBuf>,
    roots: &[PathIdentity],
    source: Option<&Path>,
    libraries_only: bool,
    trace: Option<&IncludeTrace>,
) -> Result<DependencyClosure, String> {
    let files = snapshot_files(paths)?;
    let mut searches = Vec::new();
    for selected in &files {
        if libraries_only
            && !selected
                .path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("lib"))
        {
            continue;
        }
        let candidates = roots
            .iter()
            .filter_map(|root| {
                selected
                    .path
                    .strip_prefix(&root.path)
                    .or_else(|_| selected.target.strip_prefix(&root.target))
                    .ok()
                    .map(Path::to_owned)
            })
            .collect::<Vec<_>>();
        // A dependency reached through an absolute include/input legitimately
        // need not match search-root precedence. Record a shadowing witness only
        // where the captured result can be re-derived from the ordered roots.
        if let Some((relative, resolved)) = candidates.into_iter().find_map(|relative| {
            resolve(roots, &relative)
                .ok()
                .flatten()
                .and_then(|resolved| {
                    (resolved.target == selected.target).then_some((relative, resolved))
                })
        }) {
            searches.push(SearchResolution {
                roots: roots.to_vec(),
                relative,
                selected: resolved,
            });
        }
    }
    let absent = if libraries_only {
        Vec::new()
    } else {
        include_absence_witnesses(
            &files,
            roots,
            source.ok_or("compile closure requires source")?,
            trace,
        )?
    };
    Ok(DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: recipe.into(),
        files,
        searches,
        absent,
        preprocessor: if libraries_only {
            None
        } else {
            Some(PreprocessorWitness {
                source: snapshot_files([source
                    .ok_or("compile closure requires source")?
                    .to_owned()])?
                .pop()
                .unwrap(),
                digest: String::new(),
            })
        },
    })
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

pub(super) fn preprocessor_witness_data(dependency: &DependencyClosure) -> Option<(&Path, &str)> {
    dependency
        .preprocessor
        .as_ref()
        .map(|witness| (witness.source.path.as_path(), witness.digest.as_str()))
}

#[cfg(test)]
pub(super) fn add_context_component_for_test(
    context: &mut ToolchainContext,
    path: PathBuf,
) -> Result<(), String> {
    context.components.extend(snapshot_files([path])?);
    context
        .components
        .sort_by(|left, right| left.path.cmp(&right.path));
    Ok(())
}

fn roots(toolchain: &Toolchain, name: &str) -> Result<Vec<PathIdentity>, String> {
    let value = toolchain.environment_value(name);
    if value.is_empty() {
        return Err(format!("{name} is required for validated MSVC reuse"));
    }
    std::env::split_paths(&value)
        .map(|path| {
            if !path.is_dir() {
                Err(format!(
                    "{name} directory does not exist: {}",
                    path.display()
                ))
            } else {
                identity(&path)
            }
        })
        .collect()
}

fn environment_value(toolchain: &Toolchain, name: &str) -> Vec<u16> {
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

fn snapshot_files(paths: impl IntoIterator<Item = PathBuf>) -> Result<Vec<FileDependency>, String> {
    let mut files = paths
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
        .collect::<Result<Vec<_>, String>>()?;
    files.sort_by(|left, right| left.path.cmp(&right.path));
    files.dedup_by(|left, right| left.path == right.path);
    Ok(files)
}

fn validate_files(files: &[FileDependency]) -> Result<bool, String> {
    for file in files {
        if identity(&file.path).map(|path| path.target) != Ok(file.target.clone()) {
            return Ok(false);
        }
        let Ok((digest, _)) = measured_file(&file.path) else {
            return Ok(false);
        };
        if digest != file.digest {
            return Ok(false);
        }
    }
    Ok(true)
}

fn validate_paths(paths: &[PathIdentity]) -> Result<bool, String> {
    for path in paths {
        if identity(&path.path).map(|current| current.target) != Ok(path.target.clone()) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn validate_absent(paths: &[PathBuf]) -> Result<bool, String> {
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

fn resolve(roots: &[PathIdentity], relative: &Path) -> Result<Option<PathIdentity>, String> {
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

fn identity(path: &Path) -> Result<PathIdentity, String> {
    let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let target = canonical(&path)?;
    Ok(PathIdentity { path, target })
}

impl FileDependency {
    fn identity(&self) -> PathIdentity {
        PathIdentity {
            path: self.path.clone(),
            target: self.target.clone(),
        }
    }
}

#[cfg(test)]
fn include_absence_witnesses(
    files: &[FileDependency],
    roots: &[PathIdentity],
    source: &Path,
    trace: Option<&IncludeTrace>,
) -> Result<Vec<PathBuf>, String> {
    let mut directories = BTreeSet::new();
    let source = identity(source)?;
    if let Some(parent) = source.path.parent() {
        directories.insert(parent.to_owned());
    }
    for file in files {
        if let Some(parent) = file.path.parent() {
            directories.insert(parent.to_owned());
        }
    }

    let includes = if let Some(trace) = trace {
        trace.includes.clone()
    } else {
        let mut includes = literal_includes(&source.path)?;
        for file in files {
            includes.extend(literal_includes(&file.path)?);
        }
        includes
    };

    let selected = files
        .iter()
        .map(|file| file.identity())
        .collect::<BTreeSet<_>>();
    let mut absent = BTreeSet::<PathBuf>::new();
    for include in &includes {
        let relative = &include.path;
        let binding = trace.and_then(|trace| {
            trace
                .bindings
                .get(&(include.marker_origin.clone(), include.marker_line))
        });
        let local_candidates = if relative.is_absolute() {
            vec![normalize_path(relative)?]
        } else if include.quoted {
            let candidate_directories = binding
                .map(|binding| binding.quoted_directories.iter().collect::<Vec<_>>())
                .unwrap_or_else(|| directories.iter().collect());
            candidate_directories
                .into_iter()
                .map(|directory| normalize_path(&directory.join(relative)))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            Vec::new()
        };
        let root_candidates = if relative.is_absolute() {
            Vec::new()
        } else {
            roots
                .iter()
                .map(|root| normalize_path(&root.path.join(relative)))
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut first_candidate = None;
        for candidate in local_candidates.iter().chain(&root_candidates) {
            match std::fs::metadata(candidate) {
                Ok(metadata) if metadata.is_file() => {
                    let candidate = identity(candidate)?;
                    first_candidate.get_or_insert(candidate);
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("{}: {error}", candidate.display())),
            }
        }
        if let Some(binding) = binding {
            let binding_identity = identity(&binding.selected)?;
            let binding_matches_candidate = first_candidate.as_ref().is_some_and(|candidate| {
                binding_identity.target == candidate.target
                    && lexical_marker_key(&candidate.path)
                        .is_ok_and(|marker| marker == binding.selected_marker)
            });
            if !selected
                .iter()
                .any(|selected| selected.target == binding_identity.target)
                || !binding_matches_candidate
            {
                return Err(format!(
                    "literal include {} at {}:{} selected {} outside its proven search candidates",
                    relative.display(),
                    include.origin.display(),
                    include.marker_line,
                    binding_identity.path.display(),
                ));
            }
        } else {
            // A site can be active without a transition when include guards or
            // pragma once suppress a file that was already read. The spelling
            // can also have been rewritten by include_alias. Do not infer that
            // an unbound site is inactive: witness every possible earlier
            // resolution of every reported input below.
            if let Some(trace) = trace {
                let bases = unbound_include_bases(include, trace, files, roots, &source)?;
                absent.extend(alias_target_absence_witnesses(files, &bases)?);
            }
        }
        for candidate in local_candidates {
            match std::fs::metadata(&candidate) {
                Ok(metadata) if metadata.is_file() => {
                    if binding.is_none() {
                        continue;
                    }
                    if let Ok(found) = identity(&candidate)
                        && (binding.is_some_and(|binding| {
                            identity(&binding.selected)
                                .is_ok_and(|binding| binding.target == found.target)
                        }) || (trace.is_none() && selected.contains(&found)))
                    {
                        continue;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    absent.insert(candidate);
                }
                Ok(_) => {
                    // A directory, broken alias, or other non-file at an earlier
                    // candidate can later become a regular file and shadow the
                    // captured selection just as a currently absent path can.
                    absent.insert(candidate);
                }
                Err(error) => return Err(format!("{}: {error}", candidate.display())),
            }
        }
    }
    Ok(absent.into_iter().collect())
}

#[cfg(test)]
fn unbound_include_bases(
    include: &LiteralInclude,
    trace: &IncludeTrace,
    files: &[FileDependency],
    roots: &[PathIdentity],
    source: &PathIdentity,
) -> Result<BTreeSet<PathBuf>, String> {
    let mut physical = BTreeSet::new();
    if include.quoted {
        if let Some(parent) = include.origin.parent() {
            physical.insert(parent.to_owned());
        }
        for binding in trace.bindings.values() {
            if canonical(&binding.selected)? == include.origin {
                physical.extend(binding.quoted_directories.iter().cloned());
            }
        }
    }
    physical.extend(
        roots
            .iter()
            .flat_map(|root| [root.path.clone(), root.target.clone()]),
    );

    // Line markers identify physical files. Preserve every lexical directory
    // spelling reported for those files as well, so a junction/root alias is
    // validated at the path that MSVC actually searched.
    let mut aliases = BTreeMap::<PathBuf, BTreeSet<PathBuf>>::new();
    for identity in
        std::iter::once(source.clone()).chain(files.iter().map(FileDependency::identity))
    {
        let Some(target_parent) = identity.target.parent() else {
            continue;
        };
        let paths = aliases.entry(target_parent.to_owned()).or_default();
        paths.insert(target_parent.to_owned());
        if let Some(path_parent) = identity.path.parent() {
            paths.insert(path_parent.to_owned());
        }
    }
    let mut bases = BTreeSet::new();
    for directory in physical {
        let target = canonical(&directory).unwrap_or_else(|_| directory.clone());
        bases.insert(directory);
        bases.insert(target.clone());
        if let Some(paths) = aliases.get(&target) {
            bases.extend(paths.iter().cloned());
        }
    }
    Ok(bases)
}

#[cfg(test)]
fn alias_target_absence_witnesses(
    files: &[FileDependency],
    bases: &BTreeSet<PathBuf>,
) -> Result<BTreeSet<PathBuf>, String> {
    let mut relatives = BTreeSet::new();
    for file in files {
        for selected in [&file.path, &file.target] {
            for base in bases {
                if let Some(relative) = relative_path(base, selected)?
                    && !relative.as_os_str().is_empty()
                {
                    relatives.insert(relative);
                }
            }
        }
    }

    let mut absent = BTreeSet::new();
    for base in bases {
        for relative in &relatives {
            let candidate = normalize_search_candidate(&base.join(relative))?;
            match std::fs::metadata(&candidate) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => {
                    absent.insert(candidate);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    absent.insert(candidate);
                }
                Err(error) => return Err(format!("{}: {error}", candidate.display())),
            }
        }
    }
    Ok(absent)
}

#[cfg(test)]
fn normalize_search_candidate(path: &Path) -> Result<PathBuf, String> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if normalized.file_name().is_some() {
                    normalized.pop();
                } else if !normalized.has_root() {
                    return Err(format!(
                        "{} has unanchored parent traversal; resolution is unproven",
                        path.display()
                    ));
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    Ok(normalized)
}

#[cfg(test)]
fn relative_path(base: &Path, selected: &Path) -> Result<Option<PathBuf>, String> {
    let base = std::path::absolute(base).map_err(|e| format!("{}: {e}", base.display()))?;
    let selected =
        std::path::absolute(selected).map_err(|e| format!("{}: {e}", selected.display()))?;
    let base = base.components().collect::<Vec<_>>();
    let selected = selected.components().collect::<Vec<_>>();
    let same = |left: &std::path::Component<'_>, right: &std::path::Component<'_>| {
        if cfg!(windows) {
            left.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
        } else {
            left == right
        }
    };
    let common = base
        .iter()
        .zip(&selected)
        .take_while(|(left, right)| same(left, right))
        .count();
    if common == 0
        || base[common..].iter().any(|component| {
            !matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
        || selected[common..].iter().any(|component| {
            matches!(
                component,
                std::path::Component::Prefix(_) | std::path::Component::RootDir
            )
        })
    {
        return Ok(None);
    }
    let mut relative = PathBuf::new();
    for component in &base[common..] {
        if matches!(component, std::path::Component::Normal(_)) {
            relative.push("..");
        }
    }
    for component in &selected[common..] {
        relative.push(component.as_os_str());
    }
    Ok(Some(relative))
}

#[cfg(test)]
fn normalize_path(path: &Path) -> Result<PathBuf, String> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if normalized.file_name().is_none() || !normalized.pop() {
                    return Err(format!(
                        "{} escapes the include search root; resolution is unproven",
                        path.display()
                    ));
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    Ok(normalized)
}

#[cfg(test)]
fn preprocess_directives(text: &str) -> Result<(String, Vec<usize>), String> {
    let input = text.as_bytes();
    let mut spliced = Vec::with_capacity(input.len());
    let mut physical_lines = Vec::new();
    let mut physical_line = 1;
    let mut index = 0;
    while index < input.len() {
        if input[index..].starts_with(b"\\\r\n") {
            physical_line += 1;
            index += 3;
            continue;
        }
        if input[index..].starts_with(b"\\\n") {
            physical_line += 1;
            index += 2;
            continue;
        }
        spliced.push(input[index]);
        if input[index] == b'\n' {
            physical_lines.push(physical_line);
            physical_line += 1;
        }
        index += 1;
    }
    physical_lines.push(physical_line);
    let bytes = spliced.as_slice();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    let mut quote = None;
    while index < bytes.len() {
        if let Some(delimiter) = quote {
            output.push(bytes[index]);
            if bytes[index] == b'\\' && index + 1 < bytes.len() {
                index += 1;
                output.push(bytes[index]);
            } else if bytes[index] == delimiter {
                quote = None;
            }
            index += 1;
            continue;
        }
        if matches!(bytes[index], b'"' | b'\'') {
            quote = Some(bytes[index]);
            output.push(bytes[index]);
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(b"//") {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            output.push(b' ');
            continue;
        }
        if bytes[index..].starts_with(b"/*") {
            index += 2;
            let Some(end) = bytes[index..].windows(2).position(|window| window == b"*/") else {
                return Err("unterminated block comment".into());
            };
            output.push(b' ');
            output.extend(
                bytes[index..index + end]
                    .iter()
                    .copied()
                    .filter(|byte| matches!(byte, b'\r' | b'\n')),
            );
            index += end + 2;
            continue;
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(output)
        .map(|text| (text, physical_lines))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct LiteralInclude {
    origin: PathBuf,
    marker_origin: String,
    marker_line: usize,
    path: PathBuf,
    quoted: bool,
}

#[cfg(test)]
struct IncludeScan {
    includes: BTreeSet<LiteralInclude>,
    marker_names: BTreeSet<String>,
}

#[cfg(test)]
fn scan_includes(path: &Path) -> Result<IncludeScan, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        format!(
            "{} is not UTF-8; include resolution is unproven",
            path.display()
        )
    })?;
    let (text, physical_lines) =
        preprocess_directives(text).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.contains("__has_include") {
        return Err(format!(
            "{} uses conditional include probing; include resolution is unproven",
            path.display()
        ));
    }
    let origin = canonical(path)?;
    let mut marker_origin = path_marker_key(&origin)?;
    let mut marker_names = BTreeSet::from([marker_origin.clone()]);
    let mut mapping_physical_line = 1usize;
    let mut mapping_logical_line = 1usize;
    let mut includes = BTreeSet::new();
    for (line_index, line) in text.lines().enumerate() {
        let physical_line = physical_lines[line_index];
        let marker_line = mapping_logical_line
            .checked_add(physical_line.saturating_sub(mapping_physical_line))
            .ok_or("MSVC line mapping overflow")?;
        let line = line.trim_start();
        let after_hash = if let Some(value) = line.strip_prefix('#') {
            value
        } else if let Some(value) = line.strip_prefix("%:") {
            value
        } else {
            if line.starts_with("??=") {
                return Err(format!(
                    "{} uses an unsupported trigraph directive",
                    path.display()
                ));
            }
            continue;
        };
        let after_hash = after_hash.trim_start();
        let directive_len = after_hash
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        let directive = &after_hash[..directive_len];
        let argument = after_hash[directive_len..].trim_start();
        if directive == "line" {
            let argument = argument.trim_start();
            let digits = argument.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return Err(format!(
                    "{} uses a nonliteral line directive; marker mapping is unproven",
                    path.display()
                ));
            }
            let next_line = argument[..digits]
                .parse::<usize>()
                .map_err(|_| format!("{} has an invalid line directive", path.display()))?;
            if next_line == 0 {
                return Err(format!("{} has a zero line directive", path.display()));
            }
            let encoded = argument[digits..].trim_start();
            if !encoded.is_empty() {
                let value = serde_json::from_str::<String>(encoded).map_err(|_| {
                    format!(
                        "{} has an unsupported line-directive filename",
                        path.display()
                    )
                })?;
                marker_origin = marker_key(&value);
                marker_names.insert(marker_origin.clone());
            }
            mapping_physical_line = physical_line + 1;
            mapping_logical_line = next_line;
            continue;
        }
        if directive != "include" {
            continue;
        }
        let (relative, quoted) = if let Some(argument) = argument.strip_prefix('"') {
            let Some((relative, _)) = argument.split_once('"') else {
                return Err(format!(
                    "{} has an incomplete include directive",
                    path.display()
                ));
            };
            (relative, true)
        } else if let Some(argument) = argument.strip_prefix('<') {
            let Some((relative, _)) = argument.split_once('>') else {
                return Err(format!(
                    "{} has an incomplete include directive",
                    path.display()
                ));
            };
            (relative, false)
        } else {
            return Err(format!(
                "{} uses a nonliteral include; include resolution is unproven",
                path.display()
            ));
        };
        let relative = Path::new(relative);
        if relative
            .components()
            .any(|component| component == std::path::Component::ParentDir)
        {
            return Err(format!(
                "{} uses parent traversal in a literal include; ordered include resolution is unproven",
                path.display()
            ));
        }
        if relative.as_os_str().is_empty() {
            continue;
        }
        if !relative.is_absolute()
            && relative.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::Prefix(_) | std::path::Component::RootDir
                )
            })
        {
            return Err(format!(
                "{} uses a drive-relative include; resolution is unproven",
                path.display()
            ));
        }
        includes.insert(LiteralInclude {
            origin: origin.clone(),
            marker_origin: marker_origin.clone(),
            marker_line,
            path: relative.to_owned(),
            quoted,
        });
    }
    Ok(IncludeScan {
        includes,
        marker_names,
    })
}

#[cfg(test)]
fn literal_includes(path: &Path) -> Result<BTreeSet<LiteralInclude>, String> {
    Ok(scan_includes(path)?.includes)
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn is_sorted_unique<'a>(mut paths: impl Iterator<Item = &'a PathBuf>) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "zeo closure {name} {} {:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn write(&self, relative: &str, contents: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn fake_context(component: &Path, include_roots: Vec<PathBuf>) -> ToolchainContext {
        ToolchainContext {
            schema: CONTEXT_SCHEMA.into(),
            compile_recipe: "compile".into(),
            link_recipe: "link".into(),
            archive_recipe: "archive".into(),
            components: snapshot_files([component.to_owned()]).unwrap(),
            include_roots: include_roots
                .into_iter()
                .map(|root| identity(&root).unwrap())
                .collect(),
            library_roots: Vec::new(),
            environment: BTreeMap::new(),
        }
    }

    #[test]
    fn closure_tracks_used_content_but_not_unused_files() {
        let tree = Tree::new("used");
        let component = tree.write("cl.exe", "compiler");
        let root = canonical(&tree.0.join("include")).unwrap_or_else(|_| {
            std::fs::create_dir(tree.0.join("include")).unwrap();
            canonical(&tree.0.join("include")).unwrap()
        });
        let used = canonical(&tree.write("include/used.h", "used-one")).unwrap();
        let unused = tree.write("include/unused.h", "unused-one");
        let context = fake_context(&component, vec![root.clone()]);
        let closure = make_closure(
            context.compile_identity(),
            BTreeSet::from([used]),
            &context.include_roots,
            Some(&component),
            false,
        )
        .unwrap();
        let identity = validate(&context, &closure).unwrap().unwrap();
        std::fs::write(unused, "unused-two").unwrap();
        assert_eq!(validate(&context, &closure).unwrap().unwrap(), identity);
        tree.write("include/new-unused-sdk-file.h", "unrelated");
        assert_eq!(validate(&context, &closure).unwrap().unwrap(), identity);
    }

    #[test]
    fn angle_include_does_not_probe_the_includer_directory() {
        let tree = Tree::new("angle include");
        let component = tree.write("cl.exe", "compiler");
        std::fs::create_dir(tree.0.join("include")).unwrap();
        let root = canonical(&tree.0.join("include")).unwrap();
        let header = canonical(&tree.write("include/value.h", "#define VALUE 1\n")).unwrap();
        let source = tree.write("main.c", "#include <value.h>\n");
        let context = fake_context(&component, vec![root]);
        let closure = make_closure(
            context.compile_identity(),
            BTreeSet::from([header]),
            &context.include_roots,
            Some(&source),
            false,
        )
        .unwrap();
        let before = validate(&context, &closure).unwrap().unwrap();
        tree.write("value.h", "unused for an angle include");
        assert_eq!(validate(&context, &closure).unwrap().unwrap(), before);
    }

    #[test]
    fn inactive_unresolved_literal_does_not_disable_capture() {
        let tree = Tree::new("inactive literal");
        let component = tree.write("cl.exe", "compiler");
        std::fs::create_dir(tree.0.join("include")).unwrap();
        let root = canonical(&tree.0.join("include")).unwrap();
        let header = canonical(&tree.write("include/value.h", "#define VALUE 1\n")).unwrap();
        let source = tree.write(
            "main.c",
            "#if 0\n#include \"missing.h\"\n#endif\n#include <value.h>\n",
        );
        let context = fake_context(&component, vec![root]);
        let includes = literal_includes(&source).unwrap();
        let active = includes
            .iter()
            .find(|include| include.path == Path::new("value.h"))
            .unwrap();
        let trace = IncludeTrace {
            bindings: BTreeMap::from([(
                (active.marker_origin.clone(), active.marker_line),
                IncludeBinding {
                    selected: header.clone(),
                    selected_marker: lexical_marker_key(&header).unwrap(),
                    quoted_directories: Vec::new(),
                },
            )]),
            includes,
        };
        assert!(
            make_closure_with_trace(
                context.compile_identity(),
                BTreeSet::from([header]),
                &context.include_roots,
                Some(&source),
                false,
                Some(&trace),
            )
            .is_ok()
        );
    }

    #[test]
    fn include_trace_requires_complete_parseable_escaped_markers() {
        let tree = Tree::new("escaped marker path");
        let source = tree.write("source with spaces.c", "#include \"header.h\"\n");
        let header = canonical(&tree.write("header.h", "/* empty */\n")).unwrap();
        let source_name =
            serde_json::to_string(canonical(&source).unwrap().to_str().unwrap()).unwrap();
        let header_name = serde_json::to_string(header.to_str().unwrap()).unwrap();
        let complete = tree.write(
            "complete.i",
            &format!("#line 1 {source_name}\n#line 1 {header_name}\n#line 2 {source_name}\n"),
        );
        let dependencies = BTreeSet::from([header.clone()]);
        let trace = include_trace(&complete, &source, &dependencies).unwrap();
        assert_eq!(trace.bindings.len(), 1);

        let malformed = tree.write("malformed.i", "#line nope \"broken\"\n");
        assert!(include_trace(&malformed, &source, &dependencies).is_err());
        let partial = tree.write(
            "partial.i",
            &format!("#line 1 {source_name}\n#line 1 {header_name}\n"),
        );
        assert!(include_trace(&partial, &source, &dependencies).is_err());
        let unknown = tree.write(
            "unknown.i",
            &format!("#line 1 {source_name}\n#line 1 \"virtual\\\\header.h\"\n"),
        );
        assert!(include_trace(&unknown, &source, &dependencies).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn msvc_parent_traversal_through_include_roots_disables_capture() {
        for (name, directive) in [
            ("quoted", "#include \"../value.h\"\n"),
            ("angled", "#include <../value.h>\n"),
        ] {
            let tree = Tree::new(&format!("root parent {name}"));
            let component = tree.write("cl.exe", "compiler");
            let first = tree.0.join("first/include");
            let second = tree.0.join("second/include");
            std::fs::create_dir_all(&first).unwrap();
            std::fs::create_dir_all(&second).unwrap();
            let selected = tree.write("second/value.h", "#define VALUE 2\n");
            let source = tree.write("source/main.c", directive);
            let report = tree.0.join("dependencies.json");
            let include = std::env::join_paths([&first, &second]).unwrap();
            let output = std::process::Command::new("cl")
                .arg("/nologo")
                .arg("/Zs")
                .arg("/sourceDependencies")
                .arg(&report)
                .arg(&source)
                .env("INCLUDE", include)
                .env_remove("CL")
                .env_remove("_CL_")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
            let selected = canonical(&selected).unwrap();
            assert!(
                paths
                    .iter()
                    .any(|path| canonical(path).unwrap() == selected)
            );
            let context = fake_context(&component, vec![first, second]);
            assert!(
                make_closure(
                    context.compile_identity(),
                    paths,
                    &context.include_roots,
                    Some(&source),
                    false,
                )
                .is_err(),
                "{name}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn msvc_include_alias_disables_capture() {
        for (name, alias, ordinary_alias) in [
            (
                "macro argument",
                "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
                false,
            ),
            (
                "pasted operator",
                "#define CAT(a, b) a##b\n#define UNUSED \\\n1\nCAT(__pra, gma)(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
                false,
            ),
            (
                "stringized pragma",
                "#define CAT(a, b) a##b\n#define STRINGIZE_INNER(x) #x\n#define STRINGIZE(x) STRINGIZE_INNER(x)\n#define APPLY(x) _Pragma(STRINGIZE(x))\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
                false,
            ),
            (
                "alias already in dependency set",
                "#include \"alias.h\"\n#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
                true,
            ),
        ] {
            let tree = Tree::new(&format!("include alias {name}"));
            let component = tree.write("cl.exe", "compiler");
            let source = tree.write("main.c", "#include \"nested/wrapper.h\"\n");
            let wrapper = tree.write(
                "nested/wrapper.h",
                &format!("{alias}#include \"alias.h\"\n"),
            );
            let selected = tree.write("value.h", "#define VALUE 1\n");
            if ordinary_alias {
                tree.write("alias.h", "/* ordinary first include */\n");
            }
            let report = tree.0.join("dependencies.json");
            let output = std::process::Command::new("cl")
                .arg("/nologo")
                .arg("/Zs")
                .arg("/sourceDependencies")
                .arg(&report)
                .arg(&source)
                .env_remove("CL")
                .env_remove("_CL_")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
            let selected = canonical(&selected).unwrap();
            assert!(
                paths
                    .iter()
                    .any(|path| canonical(path).unwrap() == selected),
                "{name}"
            );
            let preprocessed = tree.0.join("preprocessed.i");
            let mut output_argument = std::ffi::OsString::from("/Fi");
            output_argument.push(&preprocessed);
            let output = std::process::Command::new("cl")
                .arg("/nologo")
                .arg("/P")
                .arg(output_argument)
                .arg(&source)
                .env_remove("CL")
                .env_remove("_CL_")
                .output()
                .unwrap();
            if !output.status.success() {
                assert_eq!(name, "stringized pragma");
                continue;
            }
            let trace = include_trace(&preprocessed, &source, &paths).unwrap();
            let expected = scan_includes(&wrapper)
                .unwrap()
                .includes
                .into_iter()
                .find(|include| include.marker_line == alias.lines().count() + 1)
                .unwrap();
            assert!(
                trace
                    .bindings
                    .contains_key(&(expected.marker_origin.clone(), expected.marker_line))
            );
            let context = fake_context(&component, Vec::new());
            assert!(
                make_closure_with_trace(
                    context.compile_identity(),
                    paths,
                    &context.include_roots,
                    Some(&source),
                    false,
                    Some(&trace),
                )
                .is_err(),
                "{name}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn msvc_once_suppressed_alias_cannot_hide_a_new_target() {
        let tree = Tree::new("once suppressed alias");
        let component = tree.write("cl.exe", "compiler");
        let source = tree.write(
            "main.c",
            "#include \"value.h\"\n#include \"nested/wrapper.h\"\nint value = VALUE;\n",
        );
        let value = canonical(&tree.write("value.h", "#pragma once\n#define VALUE 1\n")).unwrap();
        let wrapper = canonical(&tree.write(
            "nested/wrapper.h",
            "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n#include \"alias.h\"\n",
        ))
        .unwrap();
        let report = tree.0.join("dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
        assert!(paths.iter().any(|path| canonical(path).unwrap() == value));
        assert!(paths.iter().any(|path| canonical(path).unwrap() == wrapper));

        let preprocessed = tree.0.join("preprocessed.i");
        let mut output_argument = std::ffi::OsString::from("/Fi");
        output_argument.push(&preprocessed);
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/P")
            .arg(output_argument)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let trace = include_trace(&preprocessed, &source, &paths).unwrap();
        let context = fake_context(&component, Vec::new());
        let closure = make_closure_with_trace(
            context.compile_identity(),
            paths,
            &context.include_roots,
            Some(&source),
            false,
            Some(&trace),
        )
        .unwrap();

        let shadow =
            canonical(&tree.write("nested/value.h", "#pragma once\n#define VALUE 2\n")).unwrap();
        let changed_report = tree.0.join("changed-dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&changed_report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let changed =
            source_dependency_paths(&std::fs::read(changed_report).unwrap(), &source).unwrap();
        assert!(
            changed
                .iter()
                .any(|path| canonical(path).unwrap() == shadow)
        );
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn msvc_once_suppressed_parent_alias_cannot_hide_a_new_target() {
        let tree = Tree::new("once suppressed parent alias");
        let component = tree.write("cl.exe", "compiler");
        let value_path = tree.write("value.h", "#pragma once\n#define VALUE 1\n");
        let value = canonical(&value_path).unwrap();
        let absolute = std::path::absolute(&value_path)
            .unwrap()
            .display()
            .to_string()
            .replace('\\', "/");
        let source = tree.write(
            "work/main.c",
            &format!("#include \"{absolute}\"\n#include \"a/b/wrapper.h\"\nint value = VALUE;\n"),
        );
        tree.write(
            "work/a/b/wrapper.h",
            "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"../value.h\"))\n#include \"alias.h\"\n",
        );
        let report = tree.0.join("dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
        assert!(paths.iter().any(|path| canonical(path).unwrap() == value));

        let preprocessed = tree.0.join("preprocessed.i");
        let mut output_argument = std::ffi::OsString::from("/Fi");
        output_argument.push(&preprocessed);
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/P")
            .arg(output_argument)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let trace = include_trace(&preprocessed, &source, &paths).unwrap();
        let context = fake_context(&component, Vec::new());
        let closure = make_closure_with_trace(
            context.compile_identity(),
            paths,
            &context.include_roots,
            Some(&source),
            false,
            Some(&trace),
        )
        .unwrap();

        let shadow =
            canonical(&tree.write("work/a/value.h", "#pragma once\n#define VALUE 2\n")).unwrap();
        let changed_report = tree.0.join("changed-dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&changed_report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let changed =
            source_dependency_paths(&std::fs::read(changed_report).unwrap(), &source).unwrap();
        assert!(
            changed
                .iter()
                .any(|path| canonical(path).unwrap() == shadow)
        );
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn msvc_once_suppressed_junction_alias_is_reported_lexically() {
        fn junction(target: &Path, link: &Path) {
            let output = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let tree = Tree::new("once suppressed junction alias");
        let component = tree.write("cl.exe", "compiler");
        let real = tree.0.join("real");
        std::fs::create_dir(&real).unwrap();
        let original =
            canonical(&tree.write("real/value.h", "#pragma once\n#define VALUE 1\n")).unwrap();
        let shortcut = tree.0.join("shortcut");
        junction(&real, &shortcut);
        let shortcut_value = shortcut.join("value.h");
        let source = tree.write(
            "main.c",
            "#include \"real/value.h\"\n#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"shortcut/value.h\"))\n#include \"alias.h\"\n",
        );
        let report = tree.0.join("dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
        assert!(
            paths
                .iter()
                .any(|path| canonical(path).unwrap() == original)
        );
        let shortcut_marker = lexical_marker_key(&shortcut_value).unwrap();
        assert!(
            paths
                .iter()
                .any(|path| lexical_marker_key(path).unwrap() == shortcut_marker)
        );

        let preprocessed = tree.0.join("preprocessed.i");
        let mut output_argument = std::ffi::OsString::from("/Fi");
        output_argument.push(&preprocessed);
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/P")
            .arg(output_argument)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let trace = include_trace(&preprocessed, &source, &paths).unwrap();
        let context = fake_context(&component, Vec::new());
        assert!(
            make_closure_with_trace(
                context.compile_identity(),
                paths,
                &context.include_roots,
                Some(&source),
                false,
                Some(&trace),
            )
            .is_err()
        );
    }

    #[cfg(windows)]
    #[test]
    fn msvc_alias_selection_requires_the_lexical_target() {
        fn junction(target: &Path, link: &Path) {
            let output = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let tree = Tree::new("lexical alias target");
        let component = tree.write("cl.exe", "compiler");
        let source = tree.write(
            "main.c",
            "#include \"nested/wrapper.h\"\nint value = VALUE;\n",
        );
        let real = tree.0.join("real");
        std::fs::create_dir(&real).unwrap();
        let selected = canonical(&tree.write("real/value.h", "#define VALUE 1\n")).unwrap();
        junction(&real, &tree.0.join("alias"));
        tree.write(
            "nested/wrapper.h",
            "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias/value.h\", \"real/value.h\"))\n#include \"alias/value.h\"\n",
        );
        let report = tree.0.join("dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
        assert!(
            paths
                .iter()
                .any(|path| canonical(path).unwrap() == selected)
        );

        let preprocessed = tree.0.join("preprocessed.i");
        let mut output_argument = std::ffi::OsString::from("/Fi");
        output_argument.push(&preprocessed);
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/P")
            .arg(output_argument)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let trace = include_trace(&preprocessed, &source, &paths).unwrap();
        let context = fake_context(&component, Vec::new());
        assert!(
            make_closure_with_trace(
                context.compile_identity(),
                paths,
                &context.include_roots,
                Some(&source),
                false,
                Some(&trace),
            )
            .is_err()
        );

        let shadow = canonical(&tree.write("nested/real/value.h", "#define VALUE 2\n")).unwrap();
        let changed_report = tree.0.join("changed-dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&changed_report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success());
        let changed =
            source_dependency_paths(&std::fs::read(changed_report).unwrap(), &source).unwrap();
        assert!(
            changed
                .iter()
                .any(|path| canonical(path).unwrap() == shadow)
        );
    }

    #[cfg(windows)]
    #[test]
    fn msvc_line_remapping_cannot_hide_active_aliases() {
        for (name, remap) in [
            ("filename", "#line 100 \"virtual.h\"\n"),
            ("number only", "#line 100\n"),
        ] {
            let tree = Tree::new(&format!("line remapped alias {name}"));
            let component = tree.write("cl.exe", "compiler");
            let source = tree.write("main.c", "#include \"nested/wrapper.h\"\n");
            tree.write(
                "nested/wrapper.h",
                &format!(
                    "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\n{remap}APPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n#include \"alias.h\"\n"
                ),
            );
            let selected = canonical(&tree.write("value.h", "#define VALUE 1\n")).unwrap();
            let report = tree.0.join("dependencies.json");
            let output = std::process::Command::new("cl")
                .arg("/nologo")
                .arg("/Zs")
                .arg("/sourceDependencies")
                .arg(&report)
                .arg(&source)
                .env_remove("CL")
                .env_remove("_CL_")
                .output()
                .unwrap();
            assert!(output.status.success(), "{name}");
            let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
            assert!(
                paths
                    .iter()
                    .any(|path| canonical(path).unwrap() == selected)
            );

            let preprocessed = tree.0.join("preprocessed.i");
            let mut output_argument = std::ffi::OsString::from("/Fi");
            output_argument.push(&preprocessed);
            let output = std::process::Command::new("cl")
                .arg("/nologo")
                .arg("/P")
                .arg(output_argument)
                .arg(&source)
                .env_remove("CL")
                .env_remove("_CL_")
                .output()
                .unwrap();
            assert!(output.status.success(), "{name}");
            let trace = include_trace(&preprocessed, &source, &paths).unwrap();
            let context = fake_context(&component, Vec::new());
            assert!(
                make_closure_with_trace(
                    context.compile_identity(),
                    paths,
                    &context.include_roots,
                    Some(&source),
                    false,
                    Some(&trace),
                )
                .is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn unsupported_include_probes_disable_closure_capture() {
        let tree = Tree::new("unsupported include probe");
        let macro_include = tree.write("macro.c", "#include HEADER\n");
        let conditional = tree.write(
            "conditional.c",
            "#if __has_include(\"optional.h\")\n#endif\n",
        );
        assert!(literal_includes(&macro_include).is_err());
        assert!(literal_includes(&conditional).is_err());
    }

    #[test]
    fn closure_detects_same_size_content_and_new_earlier_candidates() {
        let tree = Tree::new("resolution");
        let component = tree.write("cl.exe", "compiler");
        std::fs::create_dir(tree.0.join("first")).unwrap();
        std::fs::create_dir(tree.0.join("second")).unwrap();
        let first = canonical(&tree.0.join("first")).unwrap();
        let second = canonical(&tree.0.join("second")).unwrap();
        let used_path = tree.write("second/value.h", "alpha");
        let used = canonical(&used_path).unwrap();
        let context = fake_context(&component, vec![first.clone(), second.clone()]);
        let closure = make_closure(
            context.compile_identity(),
            BTreeSet::from([used]),
            &context.include_roots,
            Some(&component),
            false,
        )
        .unwrap();
        let modified = used_path.metadata().unwrap().modified().unwrap();
        std::fs::write(&used_path, "bravo").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&used_path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert!(validate(&context, &closure).unwrap().is_none());

        let used = canonical(&tree.write("second/value.h", "alpha")).unwrap();
        let closure = make_closure(
            context.compile_identity(),
            BTreeSet::from([used]),
            &context.include_roots,
            Some(&component),
            false,
        )
        .unwrap();
        tree.write("first/value.h", "shadow");
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    #[test]
    fn old_or_corrupt_closure_metadata_never_validates() {
        let tree = Tree::new("metadata");
        let component = tree.write("cl.exe", "compiler");
        let context = fake_context(&component, Vec::new());
        let mut closure = DependencyClosure {
            schema: "old-schema".into(),
            recipe: context.compile_identity().into(),
            files: Vec::new(),
            searches: Vec::new(),
            absent: Vec::new(),
            preprocessor: None,
        };
        assert!(validate(&context, &closure).unwrap().is_none());
        closure.schema = CLOSURE_SCHEMA.into();
        assert!(validate(&context, &closure).unwrap().is_none());
        closure.recipe = "wrong-recipe".into();
        assert!(validate(&context, &closure).unwrap().is_none());
        assert!(serde_json::from_slice::<DependencyClosure>(b"{corrupt").is_err());
    }

    #[test]
    fn link_closure_tracks_selected_library_only() {
        let tree = Tree::new("library");
        let component = tree.write("link.exe", "linker");
        std::fs::create_dir(tree.0.join("lib")).unwrap();
        let root = canonical(&tree.0.join("lib")).unwrap();
        let used_path = tree.write("lib/used.lib", "used-library");
        let used = canonical(&used_path).unwrap();
        let unused = tree.write("lib/unused.lib", "unused-library");
        let mut context = fake_context(&component, Vec::new());
        context.library_roots = vec![identity(&root).unwrap()];
        let closure = make_closure(
            context.link_identity(false),
            BTreeSet::from([used]),
            &context.library_roots,
            None,
            true,
        )
        .unwrap();
        let identity = validate(&context, &closure).unwrap().unwrap();
        std::fs::write(unused, "other-library!").unwrap();
        assert_eq!(validate(&context, &closure).unwrap().unwrap(), identity);
        std::fs::write(used_path, "newd-library").unwrap();
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    #[test]
    fn second_validation_detects_mid_build_tool_mutation() {
        let tree = Tree::new("component");
        let component = tree.write("cl.exe", "old-tool");
        let context = fake_context(&component, Vec::new());
        std::fs::write(component, "new-tool").unwrap();
        assert!(!validate_context_for_test(&context).unwrap());
    }

    #[test]
    fn runtime_component_mutation_invalidates_context() {
        let tree = Tree::new("runtime component");
        let runtime = tree.write("ucrtbase.dll", "old-runtime");
        let context = fake_context(&runtime, Vec::new());
        std::fs::write(runtime, "new-runtime").unwrap();
        assert!(!validate_context_for_test(&context).unwrap());
    }

    #[test]
    fn quoted_include_in_includer_directory_invalidates_resolution() {
        let tree = Tree::new("nested quoted shadow");
        let component = tree.write("cl.exe", "compiler");
        std::fs::create_dir_all(tree.0.join("first/nested")).unwrap();
        std::fs::create_dir(tree.0.join("second")).unwrap();
        let first = canonical(&tree.0.join("first")).unwrap();
        let second = canonical(&tree.0.join("second")).unwrap();
        let wrapper =
            canonical(&tree.write("first/nested/wrapper.h", "#include \"value.h\"\n")).unwrap();
        let value = canonical(&tree.write("second/value.h", "#define VALUE 1\n")).unwrap();
        let context = fake_context(&component, vec![first.clone(), second.clone()]);
        let closure = make_closure(
            context.compile_identity(),
            BTreeSet::from([wrapper, value]),
            &context.include_roots,
            Some(&tree.write("main.c", "#include <nested/wrapper.h>\n")),
            false,
        )
        .unwrap();
        assert!(validate(&context, &closure).unwrap().is_some());

        tree.write("first/nested/value.h", "#define VALUE 2\n");
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    #[test]
    fn dependency_snapshot_must_predate_artifact_production() {
        let tree = Tree::new("precompile baseline");
        let component = tree.write("cl.exe", "compiler");
        std::fs::create_dir(tree.0.join("include")).unwrap();
        let root = canonical(&tree.0.join("include")).unwrap();
        let header = tree.write("include/value.h", "before");
        let context = fake_context(&component, vec![root]);
        let closure = make_closure(
            context.compile_identity(),
            BTreeSet::from([canonical(&header).unwrap()]),
            &context.include_roots,
            Some(&component),
            false,
        )
        .unwrap();
        std::fs::write(&header, "after!").unwrap();
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    #[test]
    fn linker_capture_rejects_partial_nonempty_reports() {
        let tree = Tree::new("partial link report");
        let component = tree.write("link.exe", "linker");
        std::fs::create_dir(tree.0.join("lib")).unwrap();
        let explicit = tree.write("main.obj", "object");
        let implicit = tree.write("lib/one-default.lib", "library");
        let report = tree.write("inputs.rsp", &format!("\"{}\"\n", implicit.display()));
        let mut context = fake_context(&component, Vec::new());
        context.library_roots = vec![identity(&tree.0.join("lib")).unwrap()];

        assert!(link(&context, &report, &[explicit], b"").is_err());
    }

    #[test]
    fn complete_link_reports_track_implicit_libraries_and_shadowing() {
        let tree = Tree::new("complete link report");
        let component = tree.write("link.exe", "linker");
        let first = tree.0.join("first");
        let second = tree.0.join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let explicit = tree.write("main.obj", "object");
        let implicit = tree.write("second/default.lib", "library");
        let report = tree.write("inputs.rsp", &format!("\"{}\"\n", explicit.display()));
        let verbose = format!(
            "Searching libraries\n    Searching {}:\nFinished searching libraries\n",
            implicit.display()
        );
        let mut context = fake_context(&component, Vec::new());
        context.library_roots = vec![identity(&first).unwrap(), identity(&second).unwrap()];
        let closure = link(&context, &report, &[explicit], verbose.as_bytes()).unwrap();
        assert!(
            !closure.searches.is_empty(),
            "{:?} {:?}",
            closure.files,
            context.library_roots
        );
        assert!(validate(&context, &closure).unwrap().is_some());
        std::fs::write(&implicit, "changed").unwrap();
        assert!(validate(&context, &closure).unwrap().is_none());
        std::fs::write(&implicit, "library").unwrap();
        tree.write("first/default.lib", "shadow");
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    #[test]
    fn source_dependency_includes_field_is_mandatory() {
        let tree = Tree::new("partial source report");
        let component = tree.write("cl.exe", "compiler");
        let source = tree.write("main.c", "int main(void) { return 0; }\n");
        let context = fake_context(&component, Vec::new());
        let bytes = serde_json::to_vec(&serde_json::json!({
            "Version": "1.2",
            "Data": { "Source": source }
        }))
        .unwrap();
        assert!(parse_source_dependencies(&context, &bytes, &source).is_err());
        let bytes = serde_json::to_vec(&serde_json::json!({
            "Version": "1.2",
            "Data": { "Source": source, "Includes": [] }
        }))
        .unwrap();
        assert!(parse_source_dependencies(&context, &bytes, &source).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn supported_context_includes_system_and_allocator_runtime_components() {
        let toolchain = Toolchain::new(
            &crate::config::Profile::named("iteration").unwrap(),
            false,
            false,
            crate::config::ArtifactKind::Executable,
        )
        .unwrap();
        let context = toolchain.context().unwrap().unwrap();
        let names = context
            .components
            .iter()
            .filter_map(|component| component.path.file_name())
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .collect::<BTreeSet<_>>();
        assert!(names.contains("ucrtbase.dll"));
        assert!(names.contains("tbbmalloc.dll"));
    }

    #[test]
    fn archive_recipe_includes_linker_component_content() {
        let tree = Tree::new("archive linker component");
        let linker = tree.write("link.exe", "linker one");
        let archive = tree.write("lib.exe", "archive stub");
        let toolchain = Toolchain::new(
            &crate::config::Profile::named("iteration").unwrap(),
            false,
            false,
            crate::config::ArtifactKind::StaticLibrary,
        )
        .unwrap();
        let environment = BTreeMap::new();
        let before_files = snapshot_files([linker.clone(), archive.clone()]).unwrap();
        let before_refs = before_files.iter().collect::<Vec<_>>();
        let before = recipe(
            &toolchain,
            &environment,
            "archive",
            &before_refs,
            &[],
            &[],
            &["/NOLOGO"],
        );
        std::fs::write(linker, "linker two").unwrap();
        let after_files = snapshot_files([archive, tree.0.join("link.exe")]).unwrap();
        let after_refs = after_files.iter().collect::<Vec<_>>();
        let after = recipe(
            &toolchain,
            &environment,
            "archive",
            &after_refs,
            &[],
            &[],
            &["/NOLOGO"],
        );
        assert_ne!(before, after);
    }

    #[cfg(windows)]
    #[test]
    fn dependency_alias_retarget_invalidates_resolution() {
        fn junction(target: &Path, link: &Path) {
            let output = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let tree = Tree::new("dependency alias");
        let component = tree.write("cl.exe", "compiler");
        let first = tree.0.join("first");
        let second = tree.0.join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        std::fs::write(first.join("value.h"), "same bytes").unwrap();
        std::fs::write(second.join("value.h"), "same bytes").unwrap();
        let alias = tree.0.join("alias");
        junction(&first, &alias);
        let context = fake_context(&component, vec![alias.clone()]);
        let closure = make_closure(
            context.compile_identity(),
            BTreeSet::from([alias.join("value.h")]),
            &context.include_roots,
            Some(&component),
            false,
        )
        .unwrap();
        std::fs::remove_dir(&alias).unwrap();
        junction(&second, &alias);
        assert!(validate(&context, &closure).unwrap().is_none());
    }

    fn validate_context_for_test(context: &ToolchainContext) -> Result<bool, String> {
        if context.schema != CONTEXT_SCHEMA {
            return Ok(false);
        }
        validate_files(&context.components)
    }
}

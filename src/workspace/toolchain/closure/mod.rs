mod exec;
mod include_scan;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod trace_tests;

#[cfg(test)]
pub(super) use exec::add_context_component_for_test;
pub(super) use exec::{
    compile, compile_many_static, compile_static, link, make_preprocessor_closure,
    preprocessor_witness_data, verify_compile, verify_compile_many,
};

use super::Toolchain;
use exec::{
    environment_value, is_sorted_unique, resolve, roots, snapshot_files, validate_absent,
    validate_files, validate_paths,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CONTEXT_SCHEMA: &str = "zeo-msvc-context-v4";
const CLOSURE_SCHEMA: &str = "zeo-msvc-dependency-closure-v5";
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
    compile_proof: Option<CompileProof>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum CompileProof {
    Static {
        source: FileDependency,
        source_dir: PathIdentity,
    },
    Preprocessor(PreprocessorWitness),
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
        "static C include closure proof with /P preprocessor transcript fallback",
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
    let mut link_flags = vec![
        "/nologo",
        "/INCREMENTAL:NO",
        "/LINKREPROFULLPATHRSP",
        "/VERBOSE:LIB",
    ];
    if toolchain.cpp_linker {
        link_flags.push("cpp_linker");
    }
    let link_recipe = recipe(
        toolchain,
        &environment,
        "link",
        &link_components,
        &library_roots,
        &["LIB", "PATH", "TMP", "TEMP", "SystemRoot"],
        &link_flags,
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

pub(super) fn validate_context(toolchain: &Toolchain, context: &ToolchainContext) -> bool {
    if context.schema != CONTEXT_SCHEMA
        || context.environment.iter().any(|(name, expected)| {
            environment_value(toolchain, name).as_slice() != expected.as_slice()
        })
    {
        return false;
    }
    validate_paths(&context.include_roots)
        && validate_paths(&context.library_roots)
        && validate_files(&context.components)
}

fn has_valid_shape(context: &ToolchainContext, dependency: &DependencyClosure) -> bool {
    dependency.schema == CLOSURE_SCHEMA
        && matches!(
            dependency.recipe.as_str(),
            recipe if recipe == context.compile_recipe || recipe == context.link_recipe
        )
        && is_sorted_unique(dependency.files.iter().map(|file| &file.path))
        && (dependency.recipe == context.compile_recipe) == dependency.compile_proof.is_some()
        && match &dependency.compile_proof {
            Some(CompileProof::Static { source, source_dir }) => {
                source.path.parent() == Some(source_dir.path.as_path())
            }
            Some(CompileProof::Preprocessor(_)) | None => true,
        }
}

fn finish_validate(
    context: &ToolchainContext,
    dependency: &DependencyClosure,
    check_absent: &mut impl FnMut(&[PathBuf]) -> Result<bool, String>,
    resolve_search: &mut impl FnMut(bool, &Path) -> Result<Option<PathIdentity>, String>,
) -> Result<Option<String>, String> {
    if !check_absent(&dependency.absent)? {
        return Ok(None);
    }
    let is_compile = dependency.recipe == context.compile_recipe;
    let expected_roots = if is_compile {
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
            || resolve_search(is_compile, &search.relative)? != Some(search.selected.clone())
        {
            return Ok(None);
        }
    }
    let bytes = serde_json::to_vec(dependency).map_err(|e| e.to_string())?;
    Ok(Some(crate::fingerprint::bytes(&bytes)))
}

pub(super) fn validate(
    context: &ToolchainContext,
    dependency: &DependencyClosure,
) -> Result<Option<String>, String> {
    if !has_valid_shape(context, dependency) {
        return Ok(None);
    }
    let source_valid = dependency
        .compile_proof
        .as_ref()
        .is_none_or(|proof| validate_files(std::slice::from_ref(proof_source(proof))));
    if !source_valid || !validate_files(&dependency.files) {
        return Ok(None);
    }
    if let Some(CompileProof::Static { source_dir, .. }) = &dependency.compile_proof
        && exec::identity(&source_dir.path).as_ref() != Ok(source_dir)
    {
        return Ok(None);
    }
    finish_validate(
        context,
        dependency,
        &mut validate_absent,
        &mut |is_compile, relative| {
            let roots = if is_compile {
                &context.include_roots
            } else {
                &context.library_roots
            };
            resolve(roots, relative)
        },
    )
}

fn proof_source(proof: &CompileProof) -> &FileDependency {
    match proof {
        CompileProof::Static { source, .. }
        | CompileProof::Preprocessor(PreprocessorWitness { source, .. }) => source,
    }
}

pub(in crate::workspace::toolchain) fn is_static_compile_closure(
    dependency: &DependencyClosure,
) -> bool {
    matches!(dependency.compile_proof, Some(CompileProof::Static { .. }))
}

pub(super) fn validate_batch(
    context: &ToolchainContext,
    dependencies: &[&DependencyClosure],
) -> Result<Vec<Option<String>>, String> {
    let mut results = vec![None; dependencies.len()];
    let mut unique_paths = std::collections::BTreeSet::new();
    let mut candidates = Vec::with_capacity(dependencies.len());

    for (index, &dependency) in dependencies.iter().enumerate() {
        if !has_valid_shape(context, dependency) {
            continue;
        }
        if let Some(proof) = &dependency.compile_proof {
            unique_paths.insert(proof_source(proof).path.clone());
        }
        for file in &dependency.files {
            unique_paths.insert(file.path.clone());
        }
        candidates.push((index, dependency));
    }

    if candidates.is_empty() {
        return Ok(results);
    }

    let unique_list = unique_paths.into_iter().collect::<Vec<_>>();
    let snapshots = exec::snapshot_unique_paths(&unique_list);
    let matches_snapshot = |file: &FileDependency| {
        snapshots
            .get(&file.path)
            .and_then(Option::as_ref)
            .is_some_and(|current| current.target == file.target && current.digest == file.digest)
    };
    let mut search_cache: std::collections::BTreeMap<(bool, PathBuf), Option<PathIdentity>> =
        std::collections::BTreeMap::new();
    let mut dir_cache: std::collections::BTreeMap<PathBuf, Option<PathIdentity>> =
        std::collections::BTreeMap::new();
    let mut absent_cache: std::collections::BTreeMap<PathBuf, bool> =
        std::collections::BTreeMap::new();

    for (index, dependency) in candidates {
        let source_valid = dependency
            .compile_proof
            .as_ref()
            .is_none_or(|proof| matches_snapshot(proof_source(proof)));
        if !source_valid || !dependency.files.iter().all(matches_snapshot) {
            continue;
        }
        if let Some(CompileProof::Static { source_dir, .. }) = &dependency.compile_proof {
            let dir_ok = if let Some(cached) = dir_cache.get(&source_dir.path) {
                cached.as_ref() == Some(source_dir)
            } else {
                let current = exec::identity(&source_dir.path).ok();
                let ok = current.as_ref() == Some(source_dir);
                dir_cache.insert(source_dir.path.clone(), current);
                ok
            };
            if !dir_ok {
                continue;
            }
        }
        results[index] = finish_validate(
            context,
            dependency,
            &mut |paths| exec::validate_absent_cached(paths, &mut absent_cache),
            &mut |is_compile, relative| {
                let key = (is_compile, relative.to_path_buf());
                if let Some(cached) = search_cache.get(&key) {
                    return Ok(cached.clone());
                }
                let roots = if is_compile {
                    &context.include_roots
                } else {
                    &context.library_roots
                };
                let resolved = resolve(roots, relative)?;
                search_cache.insert(key, resolved.clone());
                Ok(resolved)
            },
        )?;
    }

    Ok(results)
}

#[cfg(test)]
pub(super) fn tree(name: &str) -> crate::Scratch {
    let path = std::env::temp_dir().join(format!(
        "zeo closure {name} {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&path).unwrap();
    crate::Scratch(path)
}

#[cfg(test)]
pub(super) trait TreeWrite {
    fn write(&self, relative: &str, contents: &str) -> PathBuf;
}

#[cfg(test)]
impl TreeWrite for crate::Scratch {
    fn write(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, contents).unwrap();
        path
    }
}

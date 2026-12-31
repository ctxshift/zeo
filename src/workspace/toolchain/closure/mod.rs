mod apple_topology;
mod exec;
mod include_scan;
mod relocation;
pub(super) use include_scan::MacroOperands;
pub(crate) use relocation::NativeSourceRoot;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod trace_tests;

#[cfg(test)]
pub(super) use exec::add_context_component_for_test;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) use exec::apple_link;
pub(super) use exec::{
    compile, compile_depfile, compile_many_depfile, compile_many_static, compile_static,
    compile_static_pairs, link, make_preprocessor_closure, preprocessor_witness_data,
    verify_compile, verify_compile_depfile, verify_compile_many, verify_compile_many_depfile,
};

use super::Toolchain;
use exec::{
    environment_value, is_sorted_unique, resolve, roots, snapshot_files, validate_existence,
    validate_files, validate_paths,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CONTEXT_SCHEMA: &str = "zeo-toolchain-context-v7";
const CLOSURE_SCHEMA: &str = "zeo-dependency-closure-v13";
const COMPILE: u8 = 1;
const LINK: u8 = 2;
const ARCHIVE: u8 = 4;
const ALL_ROLES: u8 = COMPILE | LINK | ARCHIVE;
const MSVC_UNWIND_RUNTIME: &str = "vcruntime140_1.dll";

const DEPFILE_ENV_VARS: &[&str] = &[
    "AR",
    "CXX",
    "CPATH",
    "C_INCLUDE_PATH",
    "GCC_EXEC_PREFIX",
    "COMPILER_PATH",
    "SOURCE_DATE_EPOCH",
    "INCLUDE",
    "PATH",
    "TMP",
    "TEMP",
    "TMPDIR",
    "SystemRoot",
    "SDKROOT",
    "MACOSX_DEPLOYMENT_TARGET",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(in crate::workspace::toolchain) enum ToolchainDriver {
    Msvc,
    Depfile(zeo_build::native::DriverKind),
}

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
        roles: ALL_ROLES,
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
        name: MSVC_UNWIND_RUNTIME,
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
    driver: ToolchainDriver,
    supports_link_cache: bool,
    compile_recipe: String,
    link_recipe: String,
    archive_recipe: String,
    components: Vec<FileDependency>,
    absent_components: Vec<PathBuf>,
    include_roots: Vec<PathIdentity>,
    ignored_include_roots: Vec<zeo_build::native::IgnoredIncludeRoot>,
    apple_sdk_settings: Option<PathIdentity>,
    apple_topology: AppleTopologyMode,
    implicit_darwin_frameworks: bool,
    command_line_defines: bool,
    library_roots: Vec<PathIdentity>,
    environment: BTreeMap<String, Vec<u16>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum AppleTopologyMode {
    Disabled,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    Fallback,
    Required,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct DependencyClosure {
    schema: String,
    recipe: String,
    files: Vec<FileDependency>,
    searches: Vec<SearchResolution>,
    absent: Vec<PathBuf>,
    present: Vec<PathBuf>,
    compile_proof: Option<CompileProof>,
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
impl DependencyClosure {
    pub(super) fn uses_installed_test_headers(
        &self,
        headers: &super::apple::InstalledHeaders,
    ) -> bool {
        matches!(self.compile_proof, Some(CompileProof::Apple { .. }))
            && self
                .files
                .iter()
                .all(|file| headers.contains(&file.path, &file.target))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum CompileProof {
    Static {
        source: FileDependency,
        source_dir: PathIdentity,
    },
    Depfile {
        source: FileDependency,
        source_dir: PathIdentity,
    },
    Apple {
        source: FileDependency,
        source_dir: PathIdentity,
        topology: apple_topology::AppleTopology,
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
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn with_apple_topology(mut self, path: &Path, mode: AppleTopologyMode) -> Self {
        self = self.with_apple_sdk_settings(path);
        if self.apple_sdk_settings.is_some() {
            self.compile_recipe = crate::fingerprint::bytes(
                &serde_json::to_vec(&("apple-include-topology-v1", &self.compile_recipe, mode))
                    .unwrap(),
            );
            self.apple_topology = mode;
        }
        self
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn with_apple_sdk_settings(mut self, path: &Path) -> Self {
        self.apple_topology = AppleTopologyMode::Disabled;
        if let Ok(settings) = exec::identity(path)
            && let Ok(bytes) =
                serde_json::to_vec(&("apple-sdk-settings", &self.compile_recipe, &settings))
        {
            self.compile_recipe = crate::fingerprint::bytes(&bytes);
            self.apple_sdk_settings = Some(settings);
        }
        self
    }

    fn is_apple_sdk_settings(&self, file: &FileDependency, bytes: &[u8]) -> bool {
        self.apple_sdk_settings
            .as_ref()
            .is_some_and(|settings| file.path == settings.path && file.target == settings.target)
            && serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(bytes).is_ok()
    }

    pub(crate) fn for_c_options(&self, options: &crate::config::COptions) -> Option<Self> {
        let mut context = self.clone();
        let mut roots = options
            .include_dirs
            .iter()
            .map(|dir| exec::identity(dir))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        roots.append(&mut context.include_roots);
        context.include_roots = roots;
        context.command_line_defines = !options.defines.is_empty();
        context.compile_recipe = crate::fingerprint::bytes(
            &serde_json::to_vec(&(
                "external-c",
                &self.compile_recipe,
                options,
                &context.include_roots,
            ))
            .ok()?,
        );
        Some(context)
    }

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

    pub(crate) fn supports_link_cache(&self, _archive: bool) -> bool {
        self.supports_link_cache
    }

    pub(in crate::workspace::toolchain) fn driver(&self) -> ToolchainDriver {
        self.driver
    }
}

pub(super) fn depfile_context(
    toolchain: &Toolchain,
    probe: &zeo_build::native::DriverProbe,
) -> Result<ToolchainContext, String> {
    let include_roots = probe
        .include_roots
        .iter()
        .map(|dir| exec::identity(dir))
        .collect::<Result<Vec<_>, _>>()?;
    let environment = DEPFILE_ENV_VARS
        .iter()
        .map(|name| ((*name).to_owned(), environment_value(toolchain, name)))
        .collect::<BTreeMap<_, _>>();
    let mut compile_paths = vec![probe.compiler.clone()];
    compile_paths.extend(probe.extra_components.iter().cloned());
    compile_paths.sort();
    compile_paths.dedup();
    let mut component_paths = compile_paths.clone();
    if let Some(linker_exe) = &toolchain.resolved_linker.executable
        && !component_paths.contains(linker_exe)
    {
        component_paths.push(linker_exe.clone());
    }
    component_paths.sort();
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let apple = toolchain.apple.as_deref();
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    let apple: Option<()> = None;
    let components = if apple.is_some() {
        Vec::new()
    } else {
        snapshot_files(component_paths)?
    };
    let compile_refs = components
        .iter()
        .filter(|file| compile_paths.contains(&file.path))
        .collect::<Vec<_>>();
    let link_refs = components.iter().collect::<Vec<_>>();
    let mut compile_flags = vec![
        probe.kind.as_str(),
        probe.version.as_str(),
        "depfile closure proof v2 with preprocessor transcript fallback",
    ];
    if cfg!(target_os = "macos") {
        compile_flags.push("replay framework header lookup");
        if probe.kind == zeo_build::native::DriverKind::Clang {
            compile_flags.push("verified Clang include search and ignored directories");
        }
    }
    if probe.implicit_darwin_frameworks {
        compile_flags.push("implicit Darwin frameworks require lookup proof or transcript");
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let apple_fingerprint = apple
        .map(|probe| {
            probe
                .artifact_fingerprint()
                .ok_or("invalid Apple toolchain fingerprint")
        })
        .transpose()?;
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if let Some(fingerprint) = &apple_fingerprint {
        compile_flags.push(fingerprint);
    }
    let lto = toolchain.effective_lto();
    if toolchain.msvc {
        compile_flags.extend([
            "/nologo",
            "/std:c11",
            "/TC",
            "/c",
            if toolchain.profile.optimized {
                "/O2"
            } else {
                "/Od"
            },
        ]);
        if toolchain.floating {
            compile_flags.push(if toolchain.profile.float_mode.is_fast() {
                "/fp:fast"
            } else {
                "/fp:strict"
            });
        }
        if toolchain.profile.debug_info {
            compile_flags.push("/Z7");
        }
        if toolchain.profile.name == "iteration" && toolchain.aggressive_inlining {
            compile_flags.push("/Ob3");
        }
        match lto {
            crate::config::LtoMode::Off => {}
            crate::config::LtoMode::Thin => compile_flags.push("-flto=thin"),
            crate::config::LtoMode::Auto => compile_flags.push("-flto"),
        }
    } else {
        compile_flags.extend([
            "-std=c11",
            "-pedantic-errors",
            "-c",
            if toolchain.profile.name == "shipping" {
                "-O3"
            } else if toolchain.profile.optimized {
                "-O2"
            } else {
                "-O0"
            },
        ]);
        if cfg!(target_os = "macos") {
            compile_flags.push("-D_DARWIN_C_SOURCE");
        }
        if toolchain.kind == crate::config::ArtifactKind::SharedLibrary {
            compile_flags.extend(["-fPIC", "-fvisibility=hidden"]);
        }
        if toolchain.floating {
            if toolchain.profile.float_mode.is_fast() {
                compile_flags.extend([
                    "-ffast-math",
                    "-fno-finite-math-only",
                    "-ffp-contract=fast",
                ]);
            } else {
                compile_flags.extend([
                    "-ffp-contract=off",
                    "-frounding-math",
                    "-fexcess-precision=standard",
                ]);
            }
        }
        if toolchain.profile.debug_info {
            compile_flags.push("-g");
        }
        match lto {
            crate::config::LtoMode::Off => {}
            crate::config::LtoMode::Thin => {
                compile_flags.push(if probe.kind == zeo_build::native::DriverKind::Clang {
                    "-flto=thin"
                } else {
                    "-flto=auto"
                });
            }
            crate::config::LtoMode::Auto => compile_flags.push("-flto"),
        }
        if lto.is_enabled()
            && probe.kind == zeo_build::native::DriverKind::Gcc
            && toolchain.kind == crate::config::ArtifactKind::StaticLibrary
        {
            compile_flags.push("-ffat-lto-objects");
        }
        if toolchain.threads {
            compile_flags.push("-pthread");
        }
    }
    let compile_recipe = recipe(
        toolchain,
        &environment,
        "compile",
        &compile_refs,
        &include_roots,
        DEPFILE_ENV_VARS,
        &compile_flags,
    );
    let mut link_flags = vec![
        probe.kind.as_str(),
        probe.version.as_str(),
        toolchain.resolved_linker.kind.as_str(),
        lto.as_str(),
        if toolchain.profile.incremental_link {
            "incremental"
        } else {
            "full"
        },
    ];
    if let Some(version) = &toolchain.resolved_linker.version {
        link_flags.push(version.as_str());
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if let Some(fingerprint) = &apple_fingerprint {
        link_flags.push(fingerprint);
    }
    if toolchain.cpp_linker {
        link_flags.push("cpp_linker");
    }
    if toolchain.net {
        link_flags.push("net");
    }
    if toolchain.dl {
        link_flags.push("dl");
    }
    let link_recipe = recipe(
        toolchain,
        &environment,
        "link",
        &link_refs,
        &[],
        DEPFILE_ENV_VARS,
        &link_flags,
    );
    let archive_recipe = recipe(
        toolchain,
        &environment,
        "archive",
        &compile_refs,
        &[],
        DEPFILE_ENV_VARS,
        &[probe.kind.as_str(), probe.version.as_str()],
    );
    Ok(ToolchainContext {
        schema: CONTEXT_SCHEMA.into(),
        driver: ToolchainDriver::Depfile(probe.kind),
        supports_link_cache: apple.is_some()
            && !toolchain.cpp_linker
            && toolchain.kind != crate::config::ArtifactKind::StaticLibrary,
        compile_recipe,
        link_recipe,
        archive_recipe,
        components,
        absent_components: Vec::new(),
        include_roots,
        ignored_include_roots: probe.ignored_include_roots.clone(),
        apple_sdk_settings: None,
        apple_topology: AppleTopologyMode::Disabled,
        implicit_darwin_frameworks: probe.implicit_darwin_frameworks,
        command_line_defines: false,
        library_roots: Vec::new(),
        environment,
    })
}

pub(super) fn context(toolchain: &Toolchain, bin: &Path) -> Result<ToolchainContext, String> {
    msvc_context(toolchain, bin, std::env::consts::ARCH)
}

fn msvc_context(
    toolchain: &Toolchain,
    bin: &Path,
    host_arch: &str,
) -> Result<ToolchainContext, String> {
    let include_roots = roots(toolchain, "INCLUDE")?;
    let library_roots = roots(toolchain, "LIB")?;
    let environment = ["INCLUDE", "LIB", "PATH", "TMP", "TEMP", "SystemRoot"]
        .into_iter()
        .map(|name| (name.to_owned(), environment_value(toolchain, name)))
        .collect::<BTreeMap<_, _>>();

    // This is an explicit description of the components used by the supported
    // MSVC C pipeline. PDB/runtime components are part of the supported
    // layout because link.exe loads them for /DEBUG:FULL and the tools import
    // their adjacent runtimes. Other layouts conservatively disable reuse.
    let system_root = std::env::var_os("SystemRoot")
        .filter(|value| !value.is_empty())
        .ok_or("SystemRoot is required for validated MSVC reuse")?;
    let system = PathBuf::from(system_root).join("System32");
    let mut component_paths = Vec::new();
    let mut absent_components = Vec::new();
    for spec in COMPONENT_SPECS {
        let path = match spec.root {
            ComponentRoot::ToolBin => bin.join(spec.name),
            ComponentRoot::System32 => system.join(spec.name),
        };
        if !path.is_file() {
            // Native Arm64 MSVC ships without the x64 unwind runtime. If the
            // DLL is installed alongside the tools, fingerprint it as usual.
            if spec.name == MSVC_UNWIND_RUNTIME
                && host_arch == "aarch64"
                && is_native_arm64_bin(bin)
                && validate_existence(std::slice::from_ref(&path), false) == Ok(true)
            {
                absent_components.push(path);
                continue;
            }
            return Err(missing_msvc_component(&path));
        }
        component_paths.push(path);
    }
    if let Some(linker_exe) = &toolchain.resolved_linker.executable
        && !component_paths.contains(linker_exe)
    {
        component_paths.push(linker_exe.clone());
    }
    component_paths.sort();
    let components = snapshot_files(component_paths)?;
    if let Some(path) = absent_components.first()
        && !msvc_host_executables_are_arm64(bin, &components)
    {
        return Err(missing_msvc_component(path));
    }
    let component = |role: u8| {
        components
            .iter()
            .filter(|file| {
                if role & LINK != 0
                    && toolchain
                        .resolved_linker
                        .executable
                        .as_ref()
                        .is_some_and(|exe| exe == &file.path)
                {
                    return true;
                }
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
    if toolchain.floating {
        compile_flags.push(if toolchain.profile.float_mode.is_fast() {
            "/fp:fast"
        } else {
            "/fp:strict"
        });
    }
    let lto = toolchain.effective_lto();
    if lto.is_enabled() {
        compile_flags.push("/GL");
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
    let supports_link_cache = toolchain.resolved_linker.kind
        == zeo_build::native::LinkerKind::System
        && !toolchain.profile.incremental_link
        && lto != crate::config::LtoMode::Thin;
    let mut link_flags = vec![
        "/nologo",
        toolchain.resolved_linker.kind.as_str(),
        lto.as_str(),
        if toolchain.profile.incremental_link {
            "incremental"
        } else {
            "full"
        },
    ];
    if supports_link_cache {
        link_flags.extend(["/INCREMENTAL:NO", "/LINKREPROFULLPATHRSP", "/VERBOSE:LIB"]);
    }
    if let Some(version) = &toolchain.resolved_linker.version {
        link_flags.push(version.as_str());
    }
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
        driver: ToolchainDriver::Msvc,
        supports_link_cache,
        compile_recipe,
        link_recipe,
        archive_recipe,
        components,
        absent_components,
        include_roots,
        ignored_include_roots: Vec::new(),
        apple_sdk_settings: None,
        apple_topology: AppleTopologyMode::Disabled,
        implicit_darwin_frameworks: false,
        command_line_defines: false,
        library_roots,
        environment,
    })
}

fn is_native_arm64_bin(bin: &Path) -> bool {
    let mut directories = bin.ancestors();
    ["arm64", "Hostarm64", "bin"].into_iter().all(|expected| {
        directories
            .next()
            .and_then(Path::file_name)
            .is_some_and(|name| name.eq_ignore_ascii_case(expected))
    })
}

fn missing_msvc_component(path: &Path) -> String {
    format!(
        "supported MSVC layout is incomplete: {} is missing",
        path.display()
    )
}

fn msvc_host_executables_are_arm64(bin: &Path, components: &[FileDependency]) -> bool {
    let Ok(bin) = std::path::absolute(bin) else {
        return false;
    };
    // A junction can put an x64 toolset under the native directory name.
    // Check the PE machine against the bytes already fingerprinted for each
    // MSVC process so a file change cannot decouple the two observations.
    ["cl.exe", "link.exe", "lib.exe", "mspdbsrv.exe"]
        .into_iter()
        .all(|name| {
            let path = bin.join(name);
            components
                .iter()
                .find(|file| file.path == path)
                .is_some_and(|file| {
                    std::fs::read(&path).is_ok_and(|bytes| {
                        is_arm64_pe_executable(&bytes)
                            && crate::fingerprint::bytes(&bytes) == file.digest
                    })
                })
        })
}

fn is_arm64_pe_executable(bytes: &[u8]) -> bool {
    const DOS_HEADER_SIZE: usize = 0x40;
    const COFF_HEADER_SIZE: usize = 20;
    const PE32_PLUS_FIXED_HEADER_SIZE: usize = 112;
    const ARM64_MACHINE: u16 = 0xaa64;
    const PE32_PLUS_MAGIC: [u8; 2] = 0x20bu16.to_le_bytes();
    const EXECUTABLE_IMAGE: u16 = 0x0002;
    const DLL_IMAGE: u16 = 0x2000;

    let Some(dos) = bytes
        .get(..DOS_HEADER_SIZE)
        .filter(|header| header.starts_with(b"MZ"))
    else {
        return false;
    };
    let pe_offset = u32::from_le_bytes(dos[0x3c..].try_into().unwrap()) as usize;
    if pe_offset < DOS_HEADER_SIZE {
        return false;
    }
    let Some((coff, optional)) = bytes
        .get(pe_offset..)
        .and_then(|pe| pe.strip_prefix(b"PE\0\0"))
        .and_then(|pe| pe.split_at_checked(COFF_HEADER_SIZE))
    else {
        return false;
    };
    let machine = u16::from_le_bytes(coff[..2].try_into().unwrap());
    let optional_size = usize::from(u16::from_le_bytes(coff[16..18].try_into().unwrap()));
    let characteristics = u16::from_le_bytes(coff[18..20].try_into().unwrap());
    machine == ARM64_MACHINE
        && characteristics & (EXECUTABLE_IMAGE | DLL_IMAGE) == EXECUTABLE_IMAGE
        && optional_size >= PE32_PLUS_FIXED_HEADER_SIZE
        && optional
            .get(..optional_size)
            .is_some_and(|header| header.starts_with(&PE32_PLUS_MAGIC))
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
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if let Some(apple) = &toolchain.apple
        && !apple.valid()
    {
        return false;
    }
    validate_paths(&context.include_roots)
        && context
            .ignored_include_roots
            .iter()
            .all(zeo_build::native::IgnoredIncludeRoot::valid)
        && validate_paths(&context.library_roots)
        && validate_existence(&context.absent_components, false) == Ok(true)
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
            Some(
                CompileProof::Static { source, source_dir }
                | CompileProof::Depfile { source, source_dir }
                | CompileProof::Apple {
                    source, source_dir, ..
                },
            ) => source.path.parent() == Some(source_dir.path.as_path()),
            Some(CompileProof::Preprocessor(_)) | None => true,
        }
}

fn finish_validate(
    context: &ToolchainContext,
    dependency: &DependencyClosure,
    check_existence: &mut impl FnMut(&[PathBuf], bool) -> Result<bool, String>,
    resolve_search: &mut impl FnMut(
        bool,
        usize,
        &[PathIdentity],
        &Path,
    ) -> Result<Option<PathIdentity>, String>,
) -> Result<Option<String>, String> {
    if !check_existence(&dependency.absent, false)? || !check_existence(&dependency.present, true)?
    {
        return Ok(None);
    }
    let is_compile = dependency.recipe == context.compile_recipe;
    let expected_roots = if is_compile {
        &context.include_roots
    } else {
        &context.library_roots
    };
    for search in &dependency.searches {
        let Some(start_offset) = expected_roots.len().checked_sub(search.roots.len()) else {
            return Ok(None);
        };
        if search.roots.is_empty()
            || !expected_roots.ends_with(&search.roots)
            || !dependency
                .files
                .iter()
                .any(|file| file.target == search.selected.target)
            || resolve_search(is_compile, start_offset, &search.roots, &search.relative)?
                != Some(search.selected.clone())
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
    if let Some(
        CompileProof::Static { source_dir, .. }
        | CompileProof::Depfile { source_dir, .. }
        | CompileProof::Apple { source_dir, .. },
    ) = &dependency.compile_proof
        && exec::identity(&source_dir.path).as_ref() != Ok(source_dir)
    {
        return Ok(None);
    }
    if !valid_apple_topology(
        context,
        dependency,
        &mut apple_topology::TopologySnapshot::default(),
    ) {
        return Ok(None);
    }
    finish_validate(
        context,
        dependency,
        &mut validate_existence,
        &mut |_is_compile, _start_offset, search_roots, relative| resolve(search_roots, relative),
    )
}

fn proof_source(proof: &CompileProof) -> &FileDependency {
    match proof {
        CompileProof::Static { source, .. }
        | CompileProof::Depfile { source, .. }
        | CompileProof::Apple { source, .. }
        | CompileProof::Preprocessor(PreprocessorWitness { source, .. }) => source,
    }
}

pub(super) fn consistent_compile_snapshot<'a>(
    closures: impl IntoIterator<Item = &'a DependencyClosure>,
) -> bool {
    let mut content = BTreeMap::new();
    for closure in closures {
        for file in closure
            .files
            .iter()
            .chain(closure.compile_proof.iter().map(proof_source))
        {
            if content
                .insert(&file.target, &file.digest)
                .is_some_and(|digest| digest != &file.digest)
            {
                return false;
            }
        }
    }
    true
}

pub(in crate::workspace::toolchain) fn is_static_compile_closure(
    dependency: &DependencyClosure,
) -> bool {
    matches!(
        dependency.compile_proof,
        Some(
            CompileProof::Static { .. } | CompileProof::Depfile { .. } | CompileProof::Apple { .. }
        )
    )
}

fn valid_apple_topology(
    context: &ToolchainContext,
    dependency: &DependencyClosure,
    snapshot: &mut apple_topology::TopologySnapshot,
) -> bool {
    if let Some(CompileProof::Apple {
        source, topology, ..
    }) = &dependency.compile_proof
    {
        context.apple_topology != AppleTopologyMode::Disabled
            && snapshot.validates(&context.include_roots, source, topology)
    } else {
        true
    }
}

pub(super) fn validate_batch(
    context: &ToolchainContext,
    dependencies: &[&DependencyClosure],
) -> Result<Vec<Option<String>>, String> {
    validate_batch_with_snapshot(context, dependencies, exec::snapshot_unique_paths)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn validate_apple_batch(
    context: &ToolchainContext,
    dependencies: &[&DependencyClosure],
    apple: &super::apple::AppleProbe,
) -> Result<Vec<Option<String>>, String> {
    validate_batch_with_snapshot(context, dependencies, |paths| {
        exec::snapshot_apple_paths(paths, apple)
    })
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn validate_apple_link(
    context: &ToolchainContext,
    dependency: &DependencyClosure,
    apple: &super::apple::AppleProbe,
) -> bool {
    dependency.recipe == context.link_recipe
        && dependency
            .absent
            .iter()
            .all(|path| super::apple::path_missing(path))
        && apple.covers_link_inputs(dependency.files.iter().map(|file| file.path.as_path()))
        && validate_apple_batch(context, &[dependency], apple)
            .is_ok_and(|identities| identities[0].is_some())
}

fn validate_batch_with_snapshot(
    context: &ToolchainContext,
    dependencies: &[&DependencyClosure],
    snapshot: impl FnOnce(&[PathBuf]) -> BTreeMap<PathBuf, Option<FileDependency>>,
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
    let snapshots = snapshot(&unique_list);
    let matches_snapshot = |file: &FileDependency| {
        snapshots
            .get(&file.path)
            .and_then(Option::as_ref)
            .is_some_and(|current| current.target == file.target && current.digest == file.digest)
    };
    let mut search_cache: std::collections::BTreeMap<(bool, usize, PathBuf), Option<PathIdentity>> =
        std::collections::BTreeMap::new();
    let mut dir_cache: std::collections::BTreeMap<PathBuf, Option<PathIdentity>> =
        std::collections::BTreeMap::new();
    let mut exists_cache: std::collections::BTreeMap<PathBuf, bool> =
        std::collections::BTreeMap::new();
    let mut apple_topology = apple_topology::TopologySnapshot::default();

    for (index, dependency) in candidates {
        let source_valid = dependency
            .compile_proof
            .as_ref()
            .is_none_or(|proof| matches_snapshot(proof_source(proof)));
        if !source_valid || !dependency.files.iter().all(matches_snapshot) {
            continue;
        }
        if let Some(
            CompileProof::Static { source_dir, .. }
            | CompileProof::Depfile { source_dir, .. }
            | CompileProof::Apple { source_dir, .. },
        ) = &dependency.compile_proof
        {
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
        if !valid_apple_topology(context, dependency, &mut apple_topology) {
            continue;
        }
        results[index] = finish_validate(
            context,
            dependency,
            &mut |paths, expected| {
                exec::validate_existence_cached(paths, expected, &mut exists_cache)
            },
            &mut |is_compile, start_offset, search_roots, relative| {
                let key = (is_compile, start_offset, relative.to_path_buf());
                if let Some(cached) = search_cache.get(&key) {
                    return Ok(cached.clone());
                }
                let resolved = resolve(search_roots, relative)?;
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

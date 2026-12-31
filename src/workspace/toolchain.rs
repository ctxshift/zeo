use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod apple;
mod closure;
mod cross;
mod driver;
mod response;
#[cfg(test)]
mod tests;

pub(crate) use closure::{DependencyClosure, NativeSourceRoot, ToolchainContext};
pub(crate) use cross::CrossTarget;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub(crate) struct NativeSourceDebugMap {
    root: PathBuf,
    pub(crate) destination: String,
}

#[derive(Clone)]
pub struct Toolchain {
    kind: crate::config::ArtifactKind,
    compiler: OsString,
    compiler_args: Vec<String>,
    zig: bool,
    cross: Option<CrossTarget>,
    msvc: bool,
    driver_kind: Option<zeo_build::native::DriverKind>,
    profile: crate::config::Profile,
    floating: bool,
    threads: bool,
    net: bool,
    dl: bool,
    aggressive_inlining: bool,
    cpp_linker: bool,
    resolved_linker: zeo_build::native::ResolvedLinker,
    link_cache_root: Option<PathBuf>,
    c_options: Option<crate::config::COptions>,
    native_source_debug_map: Option<NativeSourceDebugMap>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    apple: Option<std::sync::Arc<apple::AppleProbe>>,
    #[cfg(windows)]
    environment: Option<crate::toolchain_env::MsvcEnvironment>,
}

impl Toolchain {
    #[cfg(test)]
    pub fn new(
        profile: &crate::config::Profile,
        floating: bool,
        threads: bool,
        kind: crate::config::ArtifactKind,
    ) -> Result<Self, String> {
        Self::for_build(profile, floating, threads, kind, None, None)
    }

    #[cfg(test)]
    pub fn new_cached(
        profile: &crate::config::Profile,
        floating: bool,
        threads: bool,
        kind: crate::config::ArtifactKind,
        cache_root: &Path,
    ) -> Result<Self, String> {
        Self::for_build(profile, floating, threads, kind, Some(cache_root), None)
    }

    pub(crate) fn for_build(
        profile: &crate::config::Profile,
        floating: bool,
        threads: bool,
        kind: crate::config::ArtifactKind,
        cache_root: Option<&Path>,
        native_target: Option<(&str, &str)>,
    ) -> Result<Self, String> {
        let explicit_compiler = std::env::var_os("CC");
        let driver = driver::Driver::parse(
            explicit_compiler
                .clone()
                .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into()),
        )?;
        let zig = driver.is_zig();
        let cross = native_target
            .filter(|&target| target != (std::env::consts::ARCH, std::env::consts::OS))
            .map(CrossTarget::select)
            .transpose()?;
        if let Some(target) = cross {
            if !zig {
                return Err(format!(
                    "cannot build native target {target} from {}-{} with this C driver; set CC to 'zig cc' with Zig on PATH or supply the path to Zig followed by cc",
                    std::env::consts::ARCH,
                    std::env::consts::OS,
                ));
            }
            if !Path::new(&driver.program).is_file() {
                return Err(format!(
                    "cannot find Zig executable '{}' for native target {target}; install Zig and set CC to 'zig cc' or a path to Zig followed by cc",
                    Path::new(&driver.program).display(),
                ));
            }
            if profile.incremental_link {
                return Err(format!(
                    "--incremental-link is unavailable for cross native target {target}"
                ));
            }
        }
        if zig
            && cross.map_or(std::env::consts::OS, CrossTarget::os) == "macos"
            && kind != crate::config::ArtifactKind::StaticLibrary
            && profile.lto == crate::config::LtoMode::Thin
        {
            return Err("Zig's Mach-O linker does not support ThinLTO; use --lto off".into());
        }
        #[cfg(windows)]
        let environment = {
            let wrong_arch = cfg!(target_arch = "aarch64")
                && std::env::var("VSCMD_ARG_TGT_ARCH")
                    .is_ok_and(|arch| !arch.eq_ignore_ascii_case("arm64"));
            if explicit_compiler.is_none() && (wrong_arch || !Path::new(&driver.program).is_file())
            {
                Some(crate::toolchain_env::msvc()?)
            } else {
                None
            }
        };
        #[cfg(windows)]
        let driver = if let Some(environment) = &environment {
            driver::Driver {
                program: environment.compiler.as_os_str().to_owned(),
                ..driver
            }
        } else {
            driver
        };
        let stem = compiler_stem(Path::new(&driver.program));
        let msvc = matches!(stem.as_str(), "cl" | "clang-cl");
        #[cfg(windows)]
        let env_pairs = msvc_env_pairs(environment.as_ref());
        #[cfg(not(windows))]
        let env_pairs: Vec<(&'static str, OsString)> = Vec::new();
        let env_refs: Vec<(&str, &std::ffi::OsStr)> = env_pairs
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let apple = cache_root
            .filter(|_| driver.args.is_empty())
            .and_then(|root| {
                apple::AppleProbe::load(root, Path::new(&driver.program), kind, profile)
            })
            .map(std::sync::Arc::new);
        let discover = || -> Result<_, String> {
            let driver_kind = if zig {
                Some(zeo_build::native::DriverKind::Clang)
            } else {
                driver.probe_kind(msvc, &env_refs)
            };
            // Driver prefixes can select a different compiler or sysroot. The
            // existing linker probes only model standalone executables.
            if !driver.args.is_empty() {
                if !matches!(
                    profile.linker,
                    crate::config::LinkerPreference::Auto | crate::config::LinkerPreference::System
                ) {
                    return Err("a C driver with arguments uses its default linker; select --linker auto or system".into());
                }
                return Ok((driver_kind, zeo_build::native::ResolvedLinker::default()));
            }
            let linker = resolve_linker(
                Path::new(&driver.program),
                msvc,
                driver_kind,
                kind,
                profile,
                &env_refs,
            )?;
            Ok((driver_kind, linker))
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let (driver_kind, resolved_linker) = match &apple {
            Some(apple) => (Some(apple.driver.kind), apple.linker()),
            None => discover()?,
        };
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        let (driver_kind, resolved_linker) = discover()?;
        Ok(Self {
            kind,
            compiler: driver.program,
            compiler_args: driver.args,
            zig,
            cross,
            msvc,
            driver_kind,
            profile: profile.clone(),
            floating,
            threads,
            net: false,
            dl: false,
            aggressive_inlining: false,
            cpp_linker: false,
            resolved_linker,
            link_cache_root: cache_root.map(Path::to_path_buf),
            c_options: None,
            native_source_debug_map: None,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            apple,
            #[cfg(windows)]
            environment,
        })
    }

    pub(crate) fn with_c_options(mut self, options: Option<&crate::config::COptions>) -> Self {
        self.c_options = options.cloned();
        self
    }

    pub(crate) fn native_source_context(&self, context: ToolchainContext) -> ToolchainContext {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(apple) = &self.apple {
            if apple.supports_static_lookups() {
                return context.with_apple_topology(
                    &apple.sdk_settings(),
                    closure::AppleTopologyMode::Fallback,
                );
            }
            return context.with_apple_sdk_settings(&apple.sdk_settings());
        }
        let _ = self;
        context
    }

    pub(crate) fn installed_apple_header_filter(&self) -> impl Fn(&Path, &Path) -> bool + use<> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            let installed = self
                .apple
                .as_deref()
                .and_then(apple::AppleProbe::installed_headers);
            move |path, target| {
                installed
                    .as_ref()
                    .is_some_and(|headers| headers.contains(path, target))
            }
        }
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        {
            let _ = self;
            |_, _| false
        }
    }

    pub(crate) fn generated_source_context(&self, context: ToolchainContext) -> ToolchainContext {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(apple) = &self.apple
            && apple.supports_static_lookups()
        {
            let _phase = crate::metrics::phase("toolchain_identity");
            return context
                .with_apple_topology(&apple.sdk_settings(), closure::AppleTopologyMode::Required);
        }
        let _ = self;
        context
    }

    pub(crate) fn native_source_debug_map(
        &self,
        source: &crate::packages::NativeSource,
        context: &ToolchainContext,
    ) -> Option<NativeSourceDebugMap> {
        if !self.uses_apple_link_cache(context)
            || !self.profile.debug_info
            || self.effective_lto().is_enabled()
        {
            return None;
        }
        let root = source.editable_root.as_ref()?;
        if root.to_str()?.contains('=') {
            return None;
        }
        let (_, id) = source.package_id.rsplit_once("@editable:")?;
        Some(NativeSourceDebugMap {
            root: root.clone(),
            destination: format!("/__zeo/c/{id}"),
        })
    }

    pub(crate) fn with_native_source_debug_map(
        mut self,
        debug_map: Option<&NativeSourceDebugMap>,
    ) -> Self {
        self.native_source_debug_map = debug_map.cloned();
        self
    }

    #[cfg(test)]
    pub fn with_explicit_compiler_for_test(mut self, compiler: &Path) -> Self {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            self.apple = None;
        }
        let resolved = resolve(compiler.as_os_str())
            .map_or_else(|| compiler.as_os_str().to_owned(), PathBuf::into_os_string);
        let stem = Path::new(&resolved)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        self.msvc = matches!(stem.as_str(), "cl" | "clang-cl");
        self.compiler = resolved;
        self.compiler_args.clear();
        self.zig = false;
        #[cfg(windows)]
        let env_pairs = msvc_env_pairs(self.environment.as_ref());
        #[cfg(not(windows))]
        let env_pairs: Vec<(&'static str, OsString)> = Vec::new();
        let env_refs: Vec<(&str, &std::ffi::OsStr)> = env_pairs
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        self.driver_kind =
            zeo_build::native::probe_driver_kind(Path::new(&self.compiler), self.msvc, &env_refs);
        self.resolved_linker = resolve_linker(
            Path::new(&self.compiler),
            self.msvc,
            self.driver_kind,
            self.kind,
            &self.profile,
            &env_refs,
        )
        .unwrap_or_default();
        self
    }

    pub fn resolved_linker(&self) -> &zeo_build::native::ResolvedLinker {
        &self.resolved_linker
    }

    pub(crate) fn target_os(&self) -> &'static str {
        self.cross.map_or(std::env::consts::OS, CrossTarget::os)
    }

    pub(crate) fn artifact_extension(&self) -> &'static str {
        use crate::config::ArtifactKind;
        match (self.cross, self.kind) {
            (None, kind) => kind.extension(),
            (_, ArtifactKind::Executable) => "bin",
            (_, ArtifactKind::StaticLibrary) => "a",
            (Some(CrossTarget::MacArm64), ArtifactKind::SharedLibrary) => "dylib",
            (_, ArtifactKind::SharedLibrary) => "so",
            (_, ArtifactKind::Component) => "wasm",
        }
    }

    pub(crate) fn validate_link_inputs<'a>(
        &self,
        inputs: impl IntoIterator<Item = &'a PathBuf>,
    ) -> Result<(), String> {
        let target = self.cross.or_else(|| {
            (self.zig && CrossTarget::host() == Some(CrossTarget::MacArm64))
                .then_some(CrossTarget::MacArm64)
        });
        if let Some(target) = target {
            for input in inputs {
                target.validate_input(input, self.kind)?;
            }
        }
        Ok(())
    }

    fn output_validation_target(&self) -> Option<CrossTarget> {
        self.cross.or_else(|| {
            // Fixed arguments can change the artifact kind even in a host build.
            (!self.compiler_args.is_empty())
                .then(CrossTarget::host)
                .flatten()
        })
    }

    fn validate_link_output(&self, output: &Path) -> Result<(), String> {
        if let Some(target) = self.output_validation_target() {
            return target.validate_output(output, self.kind);
        }
        #[cfg(windows)]
        if !self.compiler_args.is_empty() {
            cross::validate_windows_output(output, self.kind)?;
        }
        Ok(())
    }

    pub(in crate::workspace) fn uses_incremental_slot(&self) -> bool {
        self.is_cl()
            && self.resolved_linker.kind == zeo_build::native::LinkerKind::System
            && self.kind != crate::config::ArtifactKind::StaticLibrary
            && (self.profile.incremental_link || self.profile.lto == crate::config::LtoMode::Thin)
    }

    pub(super) fn effective_lto(&self) -> crate::config::LtoMode {
        // Clang and clang-cl emit LLVM bitcode under LTO, which non-LTO archive
        // consumers (system ld, link.exe, or non-LTO cc) cannot read as fat objects.
        if self.kind == crate::config::ArtifactKind::StaticLibrary
            && (self.is_clang() || self.is_clang_cl())
            || (self.zig
                && self.target_os() == "macos"
                && self.profile.lto == crate::config::LtoMode::Auto)
        {
            crate::config::LtoMode::Off
        } else {
            self.profile.lto
        }
    }

    fn is_clang_cl(&self) -> bool {
        is_clang_cl_driver(Path::new(&self.compiler), self.msvc, self.driver_kind)
    }

    fn is_cl(&self) -> bool {
        is_cl_driver(Path::new(&self.compiler), self.msvc, self.driver_kind)
    }

    fn is_clang(&self) -> bool {
        is_clang_driver(Path::new(&self.compiler), self.msvc, self.driver_kind)
    }

    fn is_gcc(&self) -> bool {
        !self.msvc
            && (self.driver_kind == Some(zeo_build::native::DriverKind::Gcc)
                || (self.driver_kind.is_none()
                    && matches!(
                        compiler_stem(Path::new(&self.compiler)).as_str(),
                        "gcc" | "cc"
                    )))
    }

    #[cfg_attr(
        not(windows),
        expect(
            clippy::unused_self,
            reason = "Windows can override these values per toolchain"
        )
    )]
    pub(super) fn environment_value(&self, name: &str) -> OsString {
        #[cfg(windows)]
        if let Some(value) = self.environment.as_ref().and_then(|env| env.value(name)) {
            return value;
        }
        std::env::var_os(name).unwrap_or_default()
    }
    pub fn with_aggressive_inlining(mut self, enabled: bool) -> Self {
        self.aggressive_inlining = enabled;
        self
    }

    pub fn with_cpp_linker(mut self, enabled: bool) -> Self {
        self.cpp_linker = enabled;
        self
    }

    pub fn with_net(mut self, enabled: bool) -> Self {
        self.net = enabled;
        self
    }

    pub fn with_dl(mut self, enabled: bool) -> Self {
        self.dl = enabled;
        self
    }
    pub fn separate_debug(&self) -> bool {
        self.msvc
            && self.profile.debug_info
            && self.kind != crate::config::ArtifactKind::StaticLibrary
    }
    pub fn import_library(&self) -> bool {
        self.msvc && self.kind == crate::config::ArtifactKind::SharedLibrary
    }
    pub fn context(&self) -> Result<Option<ToolchainContext>, String> {
        let _phase = crate::metrics::phase("toolchain_identity");
        // Reuse is enabled for validated native MSVC (cl.exe) and depfile-capable
        // Clang/GCC/clang-cl drivers. Unknown wrappers remain usable with reuse disabled.
        if cfg!(windows) && self.msvc {
            for option in ["CL", "_CL_", "LINK", "_LINK_"] {
                if std::env::var_os(option).is_some_and(|value| !value.is_empty()) {
                    return Err(format!(
                        "unset {option}; ambient native-tool flags are not supported by controlled Zeo builds"
                    ));
                }
            }
        }
        if !self.compiler_args.is_empty() {
            return Ok(None);
        }
        let path = Path::new(&self.compiler);
        if !path.is_file() {
            return Ok(None);
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if cfg!(windows) && self.msvc && stem == "cl" {
            let bin = path.parent().unwrap();
            if !["cl.exe", "c1.dll", "c2.dll", "link.exe"]
                .iter()
                .all(|name| bin.join(name).is_file())
            {
                return Ok(None);
            }
            if path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase()
                != "cl.exe"
            {
                return Ok(None);
            }
            return Ok(closure::context(self, bin).ok());
        }
        if self.msvc && stem != "clang-cl" {
            return Ok(None);
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(apple) = &self.apple {
            return Ok(apple
                .valid()
                .then(|| closure::depfile_context(self, &apple.driver).ok())
                .flatten());
        }
        #[cfg(windows)]
        let env_pairs = msvc_env_pairs(self.environment.as_ref());
        #[cfg(not(windows))]
        let env_pairs: Vec<(&'static str, OsString)> = Vec::new();
        let env_refs: Vec<(&str, &std::ffi::OsStr)> = env_pairs
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        let Some(probe) = zeo_build::native::probe_depfile_driver(path, self.msvc, &env_refs)?
        else {
            return Ok(None);
        };
        Ok(closure::depfile_context(self, &probe).ok())
    }
    #[must_use]
    pub fn validate_context(&self, context: &ToolchainContext) -> bool {
        let _phase = crate::metrics::phase("toolchain_identity");
        closure::validate_context(self, context)
    }
    pub fn closure_identity(
        context: &ToolchainContext,
        dependency: &DependencyClosure,
    ) -> Result<Option<String>, String> {
        let _phase = crate::metrics::phase("native_dependency_validation");
        closure::validate(context, dependency)
    }
    #[cfg(test)]
    pub fn validate_closure(
        &self,
        context: &ToolchainContext,
        dependency: &DependencyClosure,
    ) -> Result<Option<String>, String> {
        self.validate_closures(context, std::slice::from_ref(dependency))
            .map(|mut results| results.pop().unwrap())
    }
    pub fn validate_closures(
        &self,
        context: &ToolchainContext,
        dependencies: &[DependencyClosure],
    ) -> Result<Vec<Option<String>>, String> {
        self.validate_closures_with_hook(context, dependencies, || {})
    }

    #[cfg_attr(
        not(all(target_os = "macos", target_arch = "aarch64")),
        expect(
            clippy::unused_self,
            reason = "the Apple path shares the build's digest cache"
        )
    )]
    fn validate_closure_batch(
        &self,
        context: &ToolchainContext,
        dependencies: &[&DependencyClosure],
    ) -> Result<Vec<Option<String>>, String> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(apple) = &self.apple {
            return closure::validate_apple_batch(context, dependencies, apple);
        }
        closure::validate_batch(context, dependencies)
    }

    #[cfg_attr(
        not(all(target_os = "macos", target_arch = "aarch64")),
        expect(
            clippy::unused_self,
            reason = "only Apple Silicon builds carry this probe"
        )
    )]
    pub(crate) fn uses_apple_link_cache(&self, context: &ToolchainContext) -> bool {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            self.apple.is_some() && context.supports_link_cache(false)
        }
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        {
            let _ = context;
            false
        }
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(crate) fn uses_installed_test_headers(&self, closures: &[DependencyClosure]) -> bool {
        self.apple
            .as_deref()
            .and_then(apple::AppleProbe::installed_test_headers)
            .is_some_and(|headers| {
                closures
                    .iter()
                    .all(|closure| closure.uses_installed_test_headers(&headers))
            })
    }

    pub(crate) fn consistent_compile_snapshot<'a>(
        closures: impl IntoIterator<Item = &'a DependencyClosure>,
    ) -> bool {
        closure::consistent_compile_snapshot(closures)
    }

    #[cfg_attr(
        not(all(target_os = "macos", target_arch = "aarch64")),
        expect(
            clippy::unused_self,
            reason = "the Apple path shares the build's digest cache"
        )
    )]
    pub(crate) fn validate_link_closure(
        &self,
        context: &ToolchainContext,
        dependency: &DependencyClosure,
    ) -> bool {
        let _phase = crate::metrics::phase("native_dependency_validation");
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if self.uses_apple_link_cache(context)
            && let Some(apple) = &self.apple
        {
            return closure::validate_apple_link(context, dependency, apple);
        }
        closure::validate(context, dependency).is_ok_and(|identity| identity.is_some())
    }

    pub(crate) fn recheck_compiler_files(
        &self,
        context: &ToolchainContext,
        dependencies: &[DependencyClosure],
    ) -> Result<bool, String> {
        let _phase = crate::metrics::phase("native_dependency_validation");
        let refs = dependencies.iter().collect::<Vec<_>>();
        Ok(self
            .validate_closure_batch(context, &refs)?
            .iter()
            .all(Option::is_some))
    }

    fn validate_closures_with_hook<F: FnOnce()>(
        &self,
        context: &ToolchainContext,
        dependencies: &[DependencyClosure],
        after_replay: F,
    ) -> Result<Vec<Option<String>>, String> {
        let validation = crate::metrics::phase("native_dependency_validation");
        let dependency_refs = dependencies.iter().collect::<Vec<_>>();
        let mut identities = self.validate_closure_batch(context, &dependency_refs)?;
        let mut static_validations = 0u64;
        let pending = dependencies
            .iter()
            .enumerate()
            .filter(|(index, dependency)| {
                if identities[*index].is_some() {
                    if closure::preprocessor_witness_data(dependency).is_some() {
                        return true;
                    }
                    if closure::is_static_compile_closure(dependency) {
                        static_validations += 1;
                    }
                }
                false
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if static_validations > 0 {
            crate::metrics::count("static_dependency_validations", static_validations);
        }
        if pending.is_empty() {
            return Ok(identities);
        }
        let replay = crate::metrics::phase("native_preprocessor_replay");
        crate::metrics::count("dependency_validations", pending.len() as u64);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8)
            .min(pending.len());
        let results = std::thread::scope(|scope| {
            (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut outcomes = Vec::new();
                        loop {
                            let offset = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&index) = pending.get(offset) else {
                                return outcomes;
                            };
                            let dependency = &dependencies[index];
                            let (source, expected) =
                                closure::preprocessor_witness_data(dependency).unwrap();
                            let matches = self
                                .preprocessor_digest(source)
                                .is_ok_and(|digest| digest == expected);
                            outcomes.push((index, matches));
                        }
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(std::thread::ScopedJoinHandle::join)
                .collect::<Vec<_>>()
        });
        drop(replay);
        for result in results {
            for (index, matches) in result.map_err(|_| "dependency-validation worker panicked")? {
                if !matches {
                    identities[index] = None;
                }
            }
        }
        after_replay();
        let recheck_indices = pending
            .iter()
            .copied()
            .filter(|&index| identities[index].is_some())
            .collect::<Vec<_>>();
        if !recheck_indices.is_empty() {
            let recheck_deps = recheck_indices
                .iter()
                .map(|&index| &dependencies[index])
                .collect::<Vec<_>>();
            let rechecked = self.validate_closure_batch(context, &recheck_deps)?;
            for (index, identity) in recheck_indices.into_iter().zip(rechecked) {
                identities[index] = identity;
            }
        }
        drop(validation);
        if !self.validate_context(context) {
            identities.fill(None);
        }
        Ok(identities)
    }
    #[cfg(test)]
    fn validate_closure_with_hook<F: FnOnce()>(
        &self,
        context: &ToolchainContext,
        dependency: &DependencyClosure,
        after_replay: F,
    ) -> Result<Option<String>, String> {
        self.validate_closures_with_hook(context, std::slice::from_ref(dependency), after_replay)
            .map(|mut results| results.pop().unwrap())
    }
    #[cfg(test)]
    pub fn compile(
        &self,
        source: &Path,
        object: &Path,
        context: Option<&ToolchainContext>,
    ) -> Result<Option<DependencyClosure>, String> {
        self.compile_with_hook(source, object, context, || {})
    }

    #[cfg(test)]
    fn compile_with_hook<F: FnOnce()>(
        &self,
        source: &Path,
        object: &Path,
        context: Option<&ToolchainContext>,
        between_discovery_and_compile: F,
    ) -> Result<Option<DependencyClosure>, String> {
        self.compile_with_options_and_hook(
            source,
            object,
            context,
            false,
            between_discovery_and_compile,
        )
    }

    fn compile_with_options_and_hook<F: FnOnce()>(
        &self,
        source: &Path,
        object: &Path,
        context: Option<&ToolchainContext>,
        allow_empty: bool,
        between_discovery_and_compile: F,
    ) -> Result<Option<DependencyClosure>, String> {
        let is_depfile =
            context.is_some_and(|ctx| matches!(ctx.driver(), closure::ToolchainDriver::Depfile(_)));
        let dependency = object.with_extension("dependencies.json");
        let dep_file = sidecar_path(object, "d");
        let discovery_dep_file = sidecar_path(object, "discovery.d");
        let discovery = object.with_extension("discovery.json");
        let preprocessed = object.with_extension("discovery.i");
        let baseline = if let Some(context) = context {
            let _phase = crate::metrics::phase("native_dependency_discovery");
            crate::metrics::count("dependency_discoveries", 1);
            if is_depfile {
                let command = self.depfile_discovery_command(source, &discovery_dep_file)?;
                let discovered = self
                    .run(response::prepare(
                        command,
                        &sidecar_path(object, "discovery.rsp"),
                        self.msvc,
                    )?)
                    .is_ok();
                if discovered {
                    let probe = |names: &[&str]| {
                        self.probe_unexpanded_macro_operands(source, object, names)
                    };
                    let predefined = self
                        .predefined_macro_operands(source)
                        .map(|facts| facts.with_probe(&probe));
                    match closure::compile_depfile(
                        context,
                        source,
                        &discovery_dep_file,
                        predefined.as_ref(),
                    ) {
                        Ok(mut batch) => {
                            if let Some(closure) = batch.closures.pop().flatten() {
                                Some(closure)
                            } else if let Some(fallback) = batch.fallback_inputs.pop() {
                                let command = self.preprocess_command(source, &preprocessed)?;
                                self.run(response::prepare(
                                    command,
                                    &sidecar_path(object, "preprocess.rsp"),
                                    self.msvc,
                                )?)
                                .ok()
                                .and_then(|()| {
                                    closure::make_preprocessor_closure(
                                        context,
                                        fallback,
                                        &preprocessed,
                                    )
                                    .ok()
                                })
                            } else {
                                None
                            }
                        }
                        Err(_) => None,
                    }
                } else {
                    None
                }
            } else {
                let mut command = self.compile_command(object);
                command
                    .arg("/Zs")
                    .arg("/sourceDependencies")
                    .arg(&discovery)
                    .arg(source);
                command.current_dir(
                    source
                        .parent()
                        .ok_or("C source requires a parent directory")?,
                );
                let discovered = self
                    .run(response::prepare(
                        command,
                        &object.with_extension("discovery.rsp"),
                        self.msvc,
                    )?)
                    .is_ok();
                if discovered {
                    let probe = |names: &[&str]| {
                        self.probe_unexpanded_macro_operands(source, object, names)
                    };
                    let predefined = closure::MacroOperands::probe_only(&probe);
                    match closure::compile_static(
                        context,
                        &discovery,
                        source,
                        allow_empty,
                        Some(&predefined),
                    ) {
                        Ok(Some(closure)) => Some(closure),
                        Ok(None) => {
                            let command = self.preprocess_command(source, &preprocessed)?;
                            self.run(response::prepare(
                                command,
                                &object.with_extension("preprocess.rsp"),
                                self.msvc,
                            )?)
                            .ok()
                            .and_then(|()| {
                                closure::compile(
                                    context,
                                    &discovery,
                                    &preprocessed,
                                    source,
                                    allow_empty,
                                )
                                .ok()
                            })
                        }
                        Err(_) => None,
                    }
                } else {
                    None
                }
            }
        } else {
            None
        };
        between_discovery_and_compile();
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", 1);
        let command = if baseline.is_some() && is_depfile {
            self.depfile_compile_command(source, object, &dep_file)?
        } else {
            let mut command = self.compile_command(object);
            command.arg(source);
            command.current_dir(
                source
                    .parent()
                    .ok_or("C source requires a parent directory")?,
            );
            if baseline.is_some() {
                command.arg("/sourceDependencies").arg(&dependency);
            }
            command
        };
        self.run(self.prepare_response(command, &object.with_extension("rsp"), self.msvc)?)?;
        if let (Some(context), Some(baseline)) = (context, baseline) {
            let valid = if is_depfile {
                closure::verify_compile_depfile(context, &dep_file, source, &baseline)?
            } else {
                closure::verify_compile(context, &dependency, source, &baseline, allow_empty)?
            };
            if !valid {
                return Err("C compiler dependencies changed during compilation; retry".into());
            }
            Ok(Some(baseline))
        } else {
            Ok(None)
        }
    }

    pub fn compile_many(
        &self,
        inputs: &[(PathBuf, PathBuf)],
        context: Option<&ToolchainContext>,
    ) -> Result<Vec<Option<DependencyClosure>>, String> {
        self.compile_many_with_options_and_hook(inputs, context, false, || {})
    }

    pub fn compile_native_many(
        &self,
        inputs: &[(PathBuf, PathBuf)],
        context: Option<&ToolchainContext>,
    ) -> Result<Vec<Option<DependencyClosure>>, String> {
        self.compile_many_with_options_and_hook(inputs, context, true, || {})
    }

    fn compile_many_with_options_and_hook<F: FnOnce()>(
        &self,
        inputs: &[(PathBuf, PathBuf)],
        context: Option<&ToolchainContext>,
        allow_empty: bool,
        between_discovery_and_compile: F,
    ) -> Result<Vec<Option<DependencyClosure>>, String> {
        let Some((_, first)) = inputs.first() else {
            return Ok(Vec::new());
        };
        if inputs.len() == 1 {
            return self
                .compile_with_options_and_hook(
                    &inputs[0].0,
                    &inputs[0].1,
                    context,
                    allow_empty,
                    between_discovery_and_compile,
                )
                .map(|closure| vec![closure]);
        }
        let directory = first
            .parent()
            .ok_or("object requires an output directory")?;
        let source_directory = inputs[0]
            .0
            .parent()
            .ok_or("C source requires a parent directory")?;
        let same_source_dir = inputs
            .iter()
            .all(|(source, _)| source.parent() == Some(source_directory));
        let cl = self.is_cl();
        let mut outputs = std::collections::HashSet::new();
        let batch = cl
            && same_source_dir
            && inputs.iter().all(|(source, object)| {
                object.parent() == Some(directory)
                    && source.file_stem() == object.file_stem()
                    && object.extension().is_some_and(|ext| ext == "obj")
                    && outputs.insert(object)
            });
        if batch {
            return self.compile_many_msvc_batch(
                inputs,
                directory,
                source_directory,
                context,
                allow_empty,
                between_discovery_and_compile,
            );
        }
        if let Some(context) = context {
            if matches!(context.driver(), closure::ToolchainDriver::Depfile(_)) {
                return self.compile_many_depfile_parallel(
                    inputs,
                    context,
                    between_discovery_and_compile,
                );
            }
            return self.compile_many_msvc_parallel(
                inputs,
                context,
                allow_empty,
                between_discovery_and_compile,
            );
        }
        between_discovery_and_compile();
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", inputs.len() as u64);
        zeo_build::parallel::try_map(inputs, 8, |_, (source, object)| {
            let mut command = self.compile_command(object);
            command.arg(source);
            command.current_dir(
                source
                    .parent()
                    .ok_or("C source requires a parent directory")?,
            );
            self.run(self.prepare_response(command, &sidecar_path(object, "rsp"), self.msvc)?)?;
            Ok(None)
        })
    }

    fn compile_many_depfile_parallel<F: FnOnce()>(
        &self,
        inputs: &[(PathBuf, PathBuf)],
        context: &ToolchainContext,
        between_discovery_and_compile: F,
    ) -> Result<Vec<Option<DependencyClosure>>, String> {
        let discovery_pairs: Vec<(PathBuf, PathBuf)> = inputs
            .iter()
            .map(|(source, object)| (source.clone(), sidecar_path(object, "discovery.d")))
            .collect();
        let baselines = {
            let _phase = crate::metrics::phase("native_dependency_discovery");
            crate::metrics::count("dependency_discoveries", inputs.len() as u64);
            let discovery_results =
                zeo_build::parallel::try_map(inputs, 8, |index, (source, object)| {
                    let (_, dep_path) = &discovery_pairs[index];
                    let command = self.depfile_discovery_command(source, dep_path)?;
                    let prepared = response::prepare(
                        command,
                        &sidecar_path(object, "discovery.rsp"),
                        self.msvc,
                    )?;
                    Ok::<_, String>(self.run(prepared).is_ok())
                })?;
            if discovery_results.into_iter().all(|ok| ok) {
                let (source, object) = &inputs[0];
                let probe =
                    |names: &[&str]| self.probe_unexpanded_macro_operands(source, object, names);
                let predefined = self
                    .predefined_macro_operands(source)
                    .map(|facts| facts.with_probe(&probe));
                match closure::compile_many_depfile(context, &discovery_pairs, predefined.as_ref())
                {
                    Ok(mut static_batch) => {
                        if static_batch.fallback_inputs.is_empty() {
                            static_batch
                                .closures
                                .into_iter()
                                .collect::<Option<Vec<_>>>()
                        } else {
                            let fallback = std::mem::take(&mut static_batch.fallback_inputs);
                            let pre_paths =
                                zeo_build::parallel::try_map(&fallback, 8, |_, item| {
                                    let (source, object) = &inputs[item.index];
                                    let pre_path = sidecar_path(object, "discovery.i");
                                    let command = self.preprocess_command(source, &pre_path)?;
                                    let prepared = response::prepare(
                                        command,
                                        &sidecar_path(object, "preprocess.rsp"),
                                        self.msvc,
                                    )?;
                                    Ok::<_, String>(self.run(prepared).is_ok().then_some(pre_path))
                                })?;
                            let mut failed = false;
                            for (item, maybe_pre) in fallback.into_iter().zip(pre_paths) {
                                let input_index = item.index;
                                let Some(pre_path) = maybe_pre else {
                                    failed = true;
                                    break;
                                };
                                if let Ok(closure) =
                                    closure::make_preprocessor_closure(context, item, &pre_path)
                                {
                                    static_batch.closures[input_index] = Some(closure);
                                } else {
                                    failed = true;
                                    break;
                                }
                            }
                            if failed {
                                None
                            } else {
                                static_batch
                                    .closures
                                    .into_iter()
                                    .collect::<Option<Vec<_>>>()
                            }
                        }
                    }
                    Err(_) => None,
                }
            } else {
                None
            }
        };
        between_discovery_and_compile();
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", inputs.len() as u64);
        let prod_pairs: Vec<(PathBuf, PathBuf)> = inputs
            .iter()
            .map(|(source, object)| (source.clone(), sidecar_path(object, "dependencies.d")))
            .collect();
        let has_baselines = baselines.is_some();
        zeo_build::parallel::try_map(inputs, 8, |index, (source, object)| {
            let command = if has_baselines {
                self.depfile_compile_command(source, object, &prod_pairs[index].1)?
            } else {
                let mut command = self.compile_command(object);
                command.arg(source);
                command.current_dir(
                    source
                        .parent()
                        .ok_or("C source requires a parent directory")?,
                );
                command
            };
            self.run(self.prepare_response(command, &sidecar_path(object, "rsp"), self.msvc)?)
        })?;
        if let Some(baselines) = baselines {
            if !closure::verify_compile_many_depfile(context, &prod_pairs, &baselines)? {
                return Err("C compiler dependencies changed during compilation; retry".into());
            }
            Ok(baselines.into_iter().map(Some).collect())
        } else {
            Ok(vec![None; inputs.len()])
        }
    }

    fn compile_many_msvc_parallel<F: FnOnce()>(
        &self,
        inputs: &[(PathBuf, PathBuf)],
        context: &ToolchainContext,
        allow_empty: bool,
        between_discovery_and_compile: F,
    ) -> Result<Vec<Option<DependencyClosure>>, String> {
        let discovery_pairs: Vec<(PathBuf, PathBuf)> = inputs
            .iter()
            .map(|(source, object)| (source.clone(), sidecar_path(object, "discovery.json")))
            .collect();
        let baselines = {
            let _phase = crate::metrics::phase("native_dependency_discovery");
            crate::metrics::count("dependency_discoveries", inputs.len() as u64);
            let discovery_results =
                zeo_build::parallel::try_map(inputs, 8, |index, (source, object)| {
                    let (_, discovery) = &discovery_pairs[index];
                    let mut command = self.compile_command(object);
                    command
                        .arg("/Zs")
                        .arg("/sourceDependencies")
                        .arg(discovery)
                        .arg(source);
                    command.current_dir(
                        source
                            .parent()
                            .ok_or("C source requires a parent directory")?,
                    );
                    let prepared = response::prepare(
                        command,
                        &sidecar_path(object, "discovery.rsp"),
                        self.msvc,
                    )?;
                    Ok::<_, String>(self.run(prepared).is_ok())
                })?;
            if discovery_results.into_iter().all(|ok| ok) {
                let (source, object) = &inputs[0];
                let probe =
                    |names: &[&str]| self.probe_unexpanded_macro_operands(source, object, names);
                let predefined = closure::MacroOperands::probe_only(&probe);
                match closure::compile_static_pairs(
                    context,
                    &discovery_pairs,
                    allow_empty,
                    Some(&predefined),
                ) {
                    Ok(mut static_batch) => {
                        if static_batch.fallback_inputs.is_empty() {
                            static_batch
                                .closures
                                .into_iter()
                                .collect::<Option<Vec<_>>>()
                        } else {
                            let fallback = std::mem::take(&mut static_batch.fallback_inputs);
                            let pre_paths =
                                zeo_build::parallel::try_map(&fallback, 8, |_, item| {
                                    let (source, object) = &inputs[item.index];
                                    let pre_path = sidecar_path(object, "discovery.i");
                                    let command = self.preprocess_command(source, &pre_path)?;
                                    let prepared = response::prepare(
                                        command,
                                        &sidecar_path(object, "preprocess.rsp"),
                                        self.msvc,
                                    )?;
                                    Ok::<_, String>(self.run(prepared).is_ok().then_some(pre_path))
                                })?;
                            let mut failed = false;
                            for (item, maybe_pre) in fallback.into_iter().zip(pre_paths) {
                                let input_index = item.index;
                                let Some(pre_path) = maybe_pre else {
                                    failed = true;
                                    break;
                                };
                                if let Ok(closure) =
                                    closure::make_preprocessor_closure(context, item, &pre_path)
                                {
                                    static_batch.closures[input_index] = Some(closure);
                                } else {
                                    failed = true;
                                    break;
                                }
                            }
                            if failed {
                                None
                            } else {
                                static_batch
                                    .closures
                                    .into_iter()
                                    .collect::<Option<Vec<_>>>()
                            }
                        }
                    }
                    Err(_) => None,
                }
            } else {
                None
            }
        };
        between_discovery_and_compile();
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", inputs.len() as u64);
        let has_baselines = baselines.is_some();
        let dep_paths: Vec<PathBuf> = inputs
            .iter()
            .map(|(_, object)| sidecar_path(object, "dependencies.json"))
            .collect();
        zeo_build::parallel::try_map(inputs, 8, |index, (source, object)| {
            let mut command = self.compile_command(object);
            command.arg(source);
            command.current_dir(
                source
                    .parent()
                    .ok_or("C source requires a parent directory")?,
            );
            if has_baselines {
                command.arg("/sourceDependencies").arg(&dep_paths[index]);
            }
            self.run(response::prepare(
                command,
                &sidecar_path(object, "rsp"),
                self.msvc,
            )?)
        })?;
        if let Some(baselines) = baselines {
            for ((source, _), (dep_path, baseline)) in
                inputs.iter().zip(dep_paths.iter().zip(&baselines))
            {
                if !closure::verify_compile(context, dep_path, source, baseline, allow_empty)? {
                    return Err("C compiler dependencies changed during compilation; retry".into());
                }
            }
            Ok(baselines.into_iter().map(Some).collect())
        } else {
            Ok(vec![None; inputs.len()])
        }
    }

    fn compile_many_msvc_batch<F: FnOnce()>(
        &self,
        inputs: &[(PathBuf, PathBuf)],
        directory: &Path,
        source_directory: &Path,
        context: Option<&ToolchainContext>,
        allow_empty: bool,
        between_discovery_and_compile: F,
    ) -> Result<Vec<Option<DependencyClosure>>, String> {
        let discovery_directory = directory.join("source-dependencies-discovery");
        let baselines = if let Some(context) = context {
            std::fs::create_dir(&discovery_directory).map_err(|e| e.to_string())?;
            let _phase = crate::metrics::phase("native_dependency_discovery");
            crate::metrics::count("dependency_discoveries", inputs.len() as u64);
            let mut output = directory.as_os_str().to_owned();
            output.push(std::path::MAIN_SEPARATOR_STR);
            let mut command = self.compile_command(Path::new(&output));
            let jobs = std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(8);
            if inputs.len() > 1 {
                command.arg(format!("/MP{jobs}"));
            }
            command
                .arg("/Zs")
                .arg("/sourceDependencies")
                .arg(&discovery_directory)
                .args(inputs.iter().map(|(source, _)| source));
            command.current_dir(source_directory);
            let mut result = self.run(response::prepare(
                command,
                &directory.join("discover.rsp"),
                true,
            )?);
            let mut static_batch = if result.is_ok() && !inputs.is_empty() {
                let (source, object) = &inputs[0];
                let probe =
                    |names: &[&str]| self.probe_unexpanded_macro_operands(source, object, names);
                let predefined = closure::MacroOperands::probe_only(&probe);
                closure::compile_many_static(
                    context,
                    &discovery_directory,
                    inputs,
                    allow_empty,
                    Some(&predefined),
                )
                .ok()
            } else {
                None
            };
            let mut batch_failed = false;
            if let Some(batch) = &mut static_batch
                && !batch.fallback_inputs.is_empty()
            {
                let fallback = &batch.fallback_inputs;
                let worker_count = std::thread::available_parallelism()
                    .map_or(1, std::num::NonZeroUsize::get)
                    .min(8)
                    .min(fallback.len());
                let mut preprocessed = Vec::with_capacity(fallback.len());
                if worker_count <= 1 {
                    for fallback_item in fallback {
                        let (source, object) = &inputs[fallback_item.index];
                        let output = object.with_extension("discovery.i");
                        let mut command = self.compile_command(object);
                        let mut argument = std::ffi::OsString::from("/Fi");
                        argument.push(&output);
                        command.arg("/P").arg(argument).arg(source);
                        command.current_dir(source_directory);
                        result = self.run(response::prepare(
                            command,
                            &object.with_extension("preprocess.rsp"),
                            true,
                        )?);
                        preprocessed.push((fallback_item.index, output));
                        if result.is_err() {
                            break;
                        }
                    }
                } else {
                    let next = std::sync::atomic::AtomicUsize::new(0);
                    let failed = std::sync::atomic::AtomicBool::new(false);
                    let mut outputs = std::thread::scope(|scope| {
                        let handles = (0..worker_count)
                            .map(|_| {
                                scope.spawn(|| {
                                    let mut local = Vec::new();
                                    loop {
                                        if failed.load(std::sync::atomic::Ordering::Relaxed) {
                                            break;
                                        }
                                        let slot =
                                            next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                        if slot >= fallback.len() {
                                            break;
                                        }
                                        let input_index = fallback[slot].index;
                                        let (source, object) = &inputs[input_index];
                                        let output = object.with_extension("discovery.i");
                                        let mut command = self.compile_command(object);
                                        let mut argument = std::ffi::OsString::from("/Fi");
                                        argument.push(&output);
                                        command.arg("/P").arg(argument).arg(source);
                                        command.current_dir(source_directory);
                                        let prepared = response::prepare(
                                            command,
                                            &object.with_extension("preprocess.rsp"),
                                            true,
                                        )?;
                                        match self.run(prepared) {
                                            Ok(()) => local.push((slot, input_index, output, None)),
                                            Err(error) => {
                                                failed.store(
                                                    true,
                                                    std::sync::atomic::Ordering::Relaxed,
                                                );
                                                local.push((
                                                    slot,
                                                    input_index,
                                                    output,
                                                    Some(error),
                                                ));
                                                break;
                                            }
                                        }
                                    }
                                    Ok::<_, String>(local)
                                })
                            })
                            .collect::<Vec<_>>();
                        let mut collected = Vec::new();
                        for handle in handles {
                            let part = handle
                                .join()
                                .map_err(|_| String::from("preprocess worker panicked"))??;
                            collected.extend(part);
                        }
                        Ok::<_, String>(collected)
                    })?;
                    outputs.sort_by_key(|(slot, _, _, _)| *slot);
                    for (_, input_index, output, error) in outputs {
                        preprocessed.push((input_index, output));
                        if let Some(error) = error {
                            result = Err(error);
                            break;
                        }
                    }
                }
                if result.is_ok() {
                    for (fallback_item, (_, pre_path)) in batch
                        .fallback_inputs
                        .drain(..)
                        .zip(preprocessed.into_iter())
                    {
                        let input_index = fallback_item.index;
                        if let Ok(closure) =
                            closure::make_preprocessor_closure(context, fallback_item, &pre_path)
                        {
                            batch.closures[input_index] = Some(closure);
                        } else {
                            batch_failed = true;
                            break;
                        }
                    }
                }
            }
            if batch_failed {
                static_batch = None;
            }
            if result.is_ok() {
                static_batch
                    .and_then(|batch| batch.closures.into_iter().collect::<Option<Vec<_>>>())
            } else {
                None
            }
        } else {
            None
        };
        between_discovery_and_compile();
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", inputs.len() as u64);
        let mut output = directory.as_os_str().to_owned();
        output.push(std::path::MAIN_SEPARATOR_STR);
        let mut command = self.compile_command(Path::new(&output));
        let jobs = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8);
        if inputs.len() > 1 {
            command.arg(format!("/MP{jobs}"));
        }
        let dependency_directory = directory.join("source-dependencies");
        if baselines.is_some() {
            std::fs::create_dir(&dependency_directory).map_err(|e| e.to_string())?;
            command
                .arg("/sourceDependencies")
                .arg(&dependency_directory);
        }
        command.args(inputs.iter().map(|(source, _)| source));
        command.current_dir(source_directory);
        self.run(self.prepare_response(command, &directory.join("compile.rsp"), true)?)?;
        if let (Some(context), Some(baselines)) = (context, baselines) {
            if !closure::verify_compile_many(
                context,
                &dependency_directory,
                inputs,
                &baselines,
                allow_empty,
            )? {
                return Err("C compiler dependencies changed during compilation; retry".into());
            }
            Ok(baselines.into_iter().map(Some).collect())
        } else {
            Ok(vec![None; inputs.len()])
        }
    }

    fn compiler_command(&self) -> Command {
        let mut command = Command::new(&self.compiler);
        command.args(&self.compiler_args);
        // Let the driver discover the host SDK when the explicit tuple matches the host.
        if let Some(target) = self.cross {
            command.args(["-target", target.zig_target()]);
        }
        command
    }

    fn prepare_response(
        &self,
        command: Command,
        path: &Path,
        msvc: bool,
    ) -> Result<Command, String> {
        let prefix_len = if command.get_program() != self.compiler {
            0
        } else if self.zig && command.get_args().next().is_some_and(|arg| arg == "ar") {
            1
        } else {
            self.compiler_args.len()
        };
        response::prepare_prefixed(command, path, msvc, prefix_len)
    }

    fn compile_base_command(&self) -> Command {
        let mut command = self.compiler_command();
        let lto = self.effective_lto();
        let standard = self
            .c_options
            .as_ref()
            .map_or("c11", |options| options.standard.as_str());
        if self.msvc {
            command
                .args([
                    "/nologo",
                    if standard == "c17" {
                        "/std:c17"
                    } else {
                        "/std:c11"
                    },
                    "/TC",
                ])
                .arg(if self.profile.optimized { "/O2" } else { "/Od" });
            if self.floating {
                command.arg(if self.profile.float_mode.is_fast() {
                    "/fp:fast"
                } else {
                    "/fp:strict"
                });
            }
            if self.profile.debug_info {
                command.arg("/Z7");
            }
            if self.profile.name == "iteration" && self.aggressive_inlining {
                command.arg("/Ob3");
            }
            match lto {
                crate::config::LtoMode::Off => {}
                crate::config::LtoMode::Thin => {
                    command.arg(if self.is_cl() { "/GL" } else { "-flto=thin" });
                }
                crate::config::LtoMode::Auto => {
                    command.arg(if self.is_cl() { "/GL" } else { "-flto" });
                }
            }
        } else {
            command.arg(format!("-std={standard}"));
            if self.c_options.is_none() {
                command.arg("-pedantic-errors");
                if cfg!(target_os = "macos") {
                    command.arg("-D_DARWIN_C_SOURCE");
                }
            }
            command.arg(if self.profile.name == "shipping" {
                "-O3"
            } else if self.profile.optimized {
                "-O2"
            } else {
                "-O0"
            });
            if self.kind == crate::config::ArtifactKind::SharedLibrary {
                command.args(["-fPIC", "-fvisibility=hidden"]);
            }
            if self.floating {
                if self.profile.float_mode.is_fast() {
                    command.args(["-ffast-math", "-fno-finite-math-only", "-ffp-contract=fast"]);
                } else {
                    command.args([
                        "-ffp-contract=off",
                        "-frounding-math",
                        "-fexcess-precision=standard",
                    ]);
                }
            }
            if self.profile.debug_info {
                command.arg("-g");
            }
            if let Some(mapping) = &self.native_source_debug_map {
                let mut arg = path_option("-fdebug-prefix-map=", &mapping.root);
                arg.push("=");
                arg.push(&mapping.destination);
                command.arg(arg);
            }
            match lto {
                crate::config::LtoMode::Off => {}
                crate::config::LtoMode::Thin => {
                    command.arg(if self.is_clang() {
                        "-flto=thin"
                    } else {
                        "-flto=auto"
                    });
                }
                crate::config::LtoMode::Auto => {
                    command.arg("-flto");
                }
            }
            if lto.is_enabled()
                && !self.is_clang()
                && self.kind == crate::config::ArtifactKind::StaticLibrary
            {
                command.arg("-ffat-lto-objects");
            }
        }
        if self.threads && !self.msvc {
            command.arg("-pthread");
        }
        if let Some(options) = &self.c_options {
            let (include, define) = if self.msvc {
                ("/I", "/D")
            } else {
                ("-I", "-D")
            };
            command.args(
                options
                    .include_dirs
                    .iter()
                    .map(|dir| path_option(include, dir)),
            );
            command.args(
                options
                    .defines
                    .iter()
                    .map(|(name, value)| format!("{define}{name}={value}")),
            );
        }
        command
    }

    fn compile_command(&self, object: &Path) -> Command {
        let mut command = self.compile_base_command();
        if self.msvc {
            command.arg("/c").arg(path_option("/Fo", object));
        } else {
            command.arg("-c").arg("-o").arg(object);
        }
        command
    }

    fn predefined_macro_operands(&self, source: &Path) -> Option<closure::MacroOperands<'static>> {
        let mut command = self.compile_base_command();
        if self.msvc {
            command.args(["/E", "/clang:-dM", "NUL"]);
        } else {
            let empty = if cfg!(windows) { "NUL" } else { "/dev/null" };
            command.args(["-E", "-dM", "-x", "c", empty]);
        }
        let output = command.current_dir(source.parent()?).output().ok()?;
        output
            .status
            .success()
            .then(|| closure::MacroOperands::from_dump(&output.stdout))
            .flatten()
    }

    fn probe_unexpanded_macro_operands(
        &self,
        source: &Path,
        object: &Path,
        names: &[&str],
    ) -> BTreeSet<String> {
        let Some(directory) = source.parent() else {
            return BTreeSet::new();
        };
        let mut input = String::new();
        for (index, name) in names.iter().enumerate() {
            use std::fmt::Write as _;
            if writeln!(input, "{index} {name}").is_err() || input.len() > 4096 {
                return BTreeSet::new();
            }
        }
        let mut command = self.compile_base_command();
        if self.msvc {
            command.arg("/EP");
        } else {
            command.args(["-E", "-P", "-x", "c"]);
        }
        let Ok(probe) = std::path::absolute(sidecar_path(object, "operands.c")) else {
            return BTreeSet::new();
        };
        if std::fs::write(&probe, input).is_err() {
            return BTreeSet::new();
        }
        let output = command.current_dir(directory).arg(&probe).output();
        let _ = std::fs::remove_file(probe);
        let Ok(output) = output else {
            return BTreeSet::new();
        };
        let Ok(stdout) = std::str::from_utf8(&output.stdout) else {
            return BTreeSet::new();
        };
        if !output.status.success() {
            return BTreeSet::new();
        }
        let lines: Vec<_> = stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        if lines.len() != names.len() {
            return BTreeSet::new();
        }
        lines
            .into_iter()
            .zip(names)
            .enumerate()
            .filter_map(|(index, (line, name))| {
                let mut tokens = line.split_ascii_whitespace();
                (tokens.next()?.parse::<usize>().ok()? == index
                    && tokens.next() == Some(*name)
                    && tokens.next().is_none())
                .then(|| (*name).to_owned())
            })
            .collect()
    }

    fn depfile_discovery_command(&self, source: &Path, depfile: &Path) -> Result<Command, String> {
        let mut command = self.compile_base_command();
        if self.msvc {
            command
                .args(["/clang:-M", "/clang:-MT", "/clang:zeo", "/clang:-MF"])
                .arg(path_option("/clang:", depfile));
        } else {
            command.args(["-M", "-MT", "zeo", "-MF"]).arg(depfile);
        }
        command.arg(source);
        command.current_dir(
            source
                .parent()
                .ok_or("C source requires a parent directory")?,
        );
        Ok(command)
    }

    fn depfile_compile_command(
        &self,
        source: &Path,
        object: &Path,
        depfile: &Path,
    ) -> Result<Command, String> {
        let mut command = self.compile_command(object);
        if self.msvc {
            command
                .args(["/clang:-MD", "/clang:-MT", "/clang:zeo", "/clang:-MF"])
                .arg(path_option("/clang:", depfile));
        } else {
            command.args(["-MD", "-MT", "zeo", "-MF"]).arg(depfile);
        }
        command.arg(source);
        command.current_dir(
            source
                .parent()
                .ok_or("C source requires a parent directory")?,
        );
        Ok(command)
    }

    fn preprocess_command(&self, source: &Path, output: &Path) -> Result<Command, String> {
        let mut command = if self.msvc {
            let object = output.with_extension("obj");
            let mut command = self.compile_command(&object);
            command.arg("/P").arg(path_option("/Fi", output));
            command
        } else {
            let mut command = self.compile_base_command();
            command.arg("-E");
            command
        };
        command.arg(source);
        if !self.msvc {
            command.arg("-o").arg(output);
        }
        command.current_dir(
            source
                .parent()
                .ok_or("C source requires a parent directory")?,
        );
        Ok(command)
    }

    fn preprocessor_digest(&self, source: &Path) -> Result<String, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stem = format!("zeo-preprocessor-{}-{id}", std::process::id());
        let output = std::env::temp_dir().join(format!("{stem}.i"));
        let object = std::env::temp_dir().join(format!("{stem}.obj"));
        let response = std::env::temp_dir().join(format!("{stem}.rsp"));
        let command = self.preprocess_command(source, &output)?;
        let result = response::prepare(command, &response, self.msvc)
            .and_then(|command| self.run(command))
            .and_then(|()| {
                std::fs::read(&output)
                    .map(|bytes| crate::fingerprint::bytes(&bytes))
                    .map_err(|error| format!("{}: {error}", output.display()))
            });
        let _ = std::fs::remove_file(output);
        let _ = std::fs::remove_file(object);
        let _ = std::fs::remove_file(response);
        result
    }
    pub fn link(
        &self,
        objects: &[PathBuf],
        executable: &Path,
        debug: &Path,
        context: Option<&ToolchainContext>,
    ) -> Result<Option<DependencyClosure>, String> {
        let _phase = crate::metrics::phase("native_link");
        crate::metrics::count("links", 1);
        if self.kind == crate::config::ArtifactKind::StaticLibrary {
            if self.zig {
                let mut command = Command::new(&self.compiler);
                command.args(["ar", "rcs"]).arg(executable).args(objects);
                self.run(self.prepare_response(
                    command,
                    &executable.with_extension("rsp"),
                    false,
                )?)?;
                self.validate_link_output(executable)?;
                return Ok(None);
            }
            if cfg!(target_os = "macos") {
                let archiver = std::env::var_os("AR").filter(|value| !value.is_empty());
                self.archive_macos(objects, executable, archiver.as_deref())?;
                return Ok(None);
            }
            let mut command = Command::new(self.resolve_archiver());
            if self.msvc {
                command.arg("/NOLOGO").arg(path_option("/OUT:", executable));
            } else {
                command.arg("rcs").arg(executable);
            }
            command.args(objects);
            self.run(response::prepare(
                command,
                &executable.with_extension("rsp"),
                self.msvc,
            )?)?;
            return Ok(None);
        }
        let is_cl = self.is_cl();
        let lto = self.effective_lto();
        let linker_kind = self.resolved_linker.kind;
        if is_cl && linker_kind == zeo_build::native::LinkerKind::Lld {
            let lld_link = self
                .resolved_linker
                .executable
                .as_ref()
                .ok_or("lld-link executable missing")?;
            crate::metrics::count("fast_linker_links", 1);
            let mut command = Command::new(lld_link);
            command
                .arg("/NOLOGO")
                .arg(path_option("/OUT:", executable))
                .arg("/INCREMENTAL:NO");
            if self.kind == crate::config::ArtifactKind::Executable {
                command.arg("/STACK:8388608");
            }
            if self.kind == crate::config::ArtifactKind::SharedLibrary {
                command
                    .arg("/DLL")
                    .arg(path_option("/IMPLIB:", &executable.with_extension("lib")));
            }
            if self.profile.debug_info {
                command
                    .arg("/DEBUG:FULL")
                    .arg(path_option("/PDB:", &executable.with_extension("pdb")))
                    .arg(path_option("/PDBALTPATH:", debug));
            }
            if self.profile.name == "iteration" {
                command.arg("/OPT:REF");
            }
            command.args(objects);
            if self.net {
                command.args([
                    "ws2_32.lib",
                    "delayimp.lib",
                    "/DELAYLOAD:ws2_32.dll",
                    "/IGNORE:4199",
                ]);
            }
            command.current_dir(
                executable
                    .parent()
                    .ok_or("executable requires an output directory")?,
            );
            self.run_output(response::prepare(
                command,
                &executable.with_extension("rsp"),
                true,
            )?)
            .map_err(summarize_link_failure)?;
            return Ok(None);
        }

        let (mut command, active_linker_kind) = if self.cpp_linker && !self.msvc {
            let (driver, linker) = self.resolve_cpp_linker()?;
            (Command::new(driver), linker)
        } else {
            (self.compiler_command(), linker_kind)
        };
        if self.msvc {
            command.arg("/nologo").arg(path_option("/Fe", executable));
            if !is_cl && active_linker_kind == zeo_build::native::LinkerKind::Lld {
                command.arg("-fuse-ld=lld");
                crate::metrics::count("fast_linker_links", 1);
            }
        } else {
            command.arg("-o").arg(executable);
            match active_linker_kind {
                zeo_build::native::LinkerKind::System => {}
                zeo_build::native::LinkerKind::Lld => {
                    command.arg("-fuse-ld=lld");
                    crate::metrics::count("fast_linker_links", 1);
                }
                zeo_build::native::LinkerKind::Mold => {
                    command.arg("-fuse-ld=mold");
                    crate::metrics::count("fast_linker_links", 1);
                }
            }
        }
        command.args(objects);
        if self.threads && !self.msvc {
            command.arg("-pthread");
        }
        if self.kind == crate::config::ArtifactKind::SharedLibrary && !self.msvc {
            if self.target_os() == "macos" {
                let filename = executable
                    .file_name()
                    .ok_or("shared library requires a file name")?;
                command
                    .args([
                        "-dynamiclib",
                        "-Wl,-undefined,error",
                        "-Xlinker",
                        "-install_name",
                        "-Xlinker",
                    ])
                    .arg(path_option("@loader_path/", Path::new(filename)));
            } else {
                command.args(["-shared", "-Wl,-z,defs"]);
            }
        }
        if self.floating && !self.msvc {
            command.arg("-lm");
        }
        if self.net && !self.msvc && self.target_os() == "windows" {
            command.arg("-lws2_32");
        }
        if self.dl && !self.msvc && self.target_os() == "linux" {
            command.arg("-ldl");
        }
        if self.msvc {
            let incremental_cl = is_cl
                && active_linker_kind == zeo_build::native::LinkerKind::System
                && self.profile.incremental_link
                && lto != crate::config::LtoMode::Thin;
            command.arg("/link");
            if is_cl && lto == crate::config::LtoMode::Thin {
                command.args(["/INCREMENTAL:NO", "/LTCG:INCREMENTAL"]);
                crate::metrics::count("incremental_links", 1);
            } else if incremental_cl {
                command.arg("/INCREMENTAL");
                crate::metrics::count("incremental_links", 1);
            } else {
                command.arg("/INCREMENTAL:NO");
                if is_cl && lto == crate::config::LtoMode::Auto {
                    command.arg("/LTCG");
                }
            }
            if self.net {
                command.args([
                    "ws2_32.lib",
                    "delayimp.lib",
                    "/DELAYLOAD:ws2_32.dll",
                    "/IGNORE:4199",
                ]);
            }
            // Async task frames are caller-owned and bounded, but a server can
            // legitimately keep many frames live in one scope. Reserve virtual
            // stack space comparable to the usual Linux x64 process limit.
            if self.kind == crate::config::ArtifactKind::Executable {
                command.arg("/STACK:8388608");
            }
            if context.is_some_and(|ctx| ctx.supports_link_cache(false)) {
                command.arg(path_option(
                    "/LINKREPROFULLPATHRSP:",
                    &executable.with_extension("link-inputs.rsp"),
                ));
                command.arg("/VERBOSE:LIB");
            }
            if self.kind == crate::config::ArtifactKind::SharedLibrary {
                command
                    .arg("/DLL")
                    .arg(path_option("/IMPLIB:", &executable.with_extension("lib")));
            }
            if !is_cl
                && lto == crate::config::LtoMode::Thin
                && active_linker_kind == zeo_build::native::LinkerKind::Lld
                && let Some(cache_root) = &self.link_cache_root
            {
                let thinlto_dir = cache_root.join("thinlto");
                std::fs::create_dir_all(&thinlto_dir).map_err(|e| e.to_string())?;
                command.arg(path_option("/lldltocache:", &thinlto_dir));
                crate::metrics::count("thinlto_links", 1);
            }
            if self.profile.debug_info {
                command
                    .arg("/DEBUG:FULL")
                    .arg(path_option("/PDB:", &executable.with_extension("pdb")))
                    .arg(path_option("/PDBALTPATH:", debug));
            }
            if self.profile.name == "iteration" && !incremental_cl {
                // MSVC's debug setting disables reference elimination by default.
                command.arg("/OPT:REF");
            }
        } else {
            match lto {
                crate::config::LtoMode::Off => {}
                crate::config::LtoMode::Thin => {
                    if self.is_clang() {
                        command.arg("-flto=thin");
                        if active_linker_kind == zeo_build::native::LinkerKind::Lld
                            && let Some(cache_root) = &self.link_cache_root
                        {
                            let thinlto_dir = cache_root.join("thinlto");
                            std::fs::create_dir_all(&thinlto_dir).map_err(|e| e.to_string())?;
                            let mut option = OsString::from(if cfg!(windows) {
                                "-Wl,/lldltocache:"
                            } else if cfg!(target_os = "macos") {
                                "-Wl,-cache_path_lto,"
                            } else {
                                "-Wl,--thinlto-cache-dir="
                            });
                            option.push(&thinlto_dir);
                            command.arg(option);
                            crate::metrics::count("thinlto_links", 1);
                        }
                    } else {
                        command.arg("-flto=auto");
                    }
                }
                crate::config::LtoMode::Auto => {
                    command.arg("-flto");
                }
            }
        }
        command.current_dir(
            executable
                .parent()
                .ok_or("executable requires an output directory")?,
        );
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(context) = context.filter(|ctx| self.uses_apple_link_cache(ctx))
            && let Some(apple) = &self.apple
        {
            let report = executable.with_extension("link-inputs.dat");
            let mut capture = Command::new(command.get_program());
            capture
                .args(command.get_args())
                .args(["-Xlinker", "-dependency_info", "-Xlinker"])
                .arg(&report)
                .current_dir(command.get_current_dir().unwrap());
            let capture = response::prepare(capture, &executable.with_extension("rsp"), false)?;
            let started = std::time::SystemTime::now();
            if self.run_output(capture).is_ok() {
                return closure::apple_link(context, apple, &report, executable, objects, started);
            }
            crate::metrics::count("links", 1);
        }
        let output = self.run_link_driver(command, executable, objects)?;
        self.validate_link_output(executable)?;
        if let Some(context) = context.filter(|ctx| self.msvc && ctx.supports_link_cache(false)) {
            return Ok(closure::link(
                context,
                &executable.with_extension("link-inputs.rsp"),
                objects,
                &output.stdout,
            )
            .ok());
        }
        Ok(None)
    }

    fn run_link_driver(
        &self,
        command: Command,
        output: &Path,
        objects: &[PathBuf],
    ) -> Result<std::process::Output, String> {
        let response = output.with_extension("rsp");
        let can_retry = self.cross.is_none()
            && CrossTarget::host() == Some(CrossTarget::MacArm64)
            && self.zig
            && self.compiler_args.len() == 1
            && std::env::var_os("SDKROOT").is_none_or(|sdk| sdk.is_empty());
        if !can_retry {
            return self
                .run_output(self.prepare_response(command, &response, self.msvc)?)
                .map_err(summarize_link_failure);
        }

        let requested = cross::MacosDeployment::requested()?;
        let mut input_minimum = None;
        for object in objects {
            input_minimum = input_minimum.max(CrossTarget::macos_minimum(object, None)?);
        }
        let input_minimum =
            input_minimum.ok_or("cannot determine the macOS deployment target from link inputs")?;
        if let Some(requested) = requested
            && requested < input_minimum
        {
            return Err(format!(
                "MACOSX_DEPLOYMENT_TARGET={requested} is below the macOS {input_minimum} minimum recorded in the link inputs"
            ));
        }
        let minimum = requested.unwrap_or(input_minimum);
        let read_output_minimum = || {
            CrossTarget::macos_minimum(output, Some(self.kind))?.ok_or_else(|| {
                "the linked Mach-O image does not declare a macOS deployment target".to_owned()
            })
        };

        // The bundled stubs are also used by Zig's non-native target path.
        // Include the version explicitly so Zig cannot reset it to its cross default.
        let target = format!("{}.{minimum}", CrossTarget::MacArm64.zig_target());
        let mut fallback = Command::new(command.get_program());
        fallback.args(command.get_args()).args(["-target", &target]);
        if let Some(directory) = command.get_current_dir() {
            fallback.current_dir(directory);
        }
        let reason = match self.run_output(self.prepare_response(command, &response, self.msvc)?) {
            Ok(result) => {
                let actual = read_output_minimum()?;
                if actual >= minimum && requested.is_none_or(|requested| actual == requested) {
                    return Ok(result);
                }
                format!("Zig linked for macOS {actual} with deployment target {minimum} required")
            }
            Err(error) if error.contains("undefined symbol:") => summarize_link_failure(error),
            Err(error) => return Err(summarize_link_failure(error)),
        };
        crate::metrics::count("links", 1);
        let result = self
            .prepare_response(fallback, &response, false)
            .and_then(|command| self.run_output(command))
            .map_err(|error| {
                format!(
                    "{reason}\nZig's bundled-library link for macOS {minimum} failed:\n{}",
                    summarize_link_failure(error)
                )
            })?;
        let actual = read_output_minimum()?;
        if actual != minimum {
            return Err(format!(
                "Zig's bundled-library link produced macOS deployment target {actual}, expected {minimum}"
            ));
        }
        Ok(result)
    }

    fn run(&self, command: Command) -> Result<(), String> {
        self.run_output(command).map(|_| ())
    }

    fn archive_macos(
        &self,
        objects: &[PathBuf],
        output: &Path,
        archiver: Option<&std::ffi::OsStr>,
    ) -> Result<(), String> {
        if archiver.is_none()
            && !objects
                .iter()
                .any(|object| object.as_os_str().as_encoded_bytes().contains(&b'\n'))
        {
            return self.archive_filelist(
                libtool_archive(output),
                &sidecar_path(output, "filelist"),
                objects,
            );
        }

        let mut command = if let Some(archiver) = archiver {
            let mut command = Command::new(archiver);
            command.arg("rcs").arg(output);
            command
        } else {
            libtool_archive(output)
        };
        command.args(objects);
        let direct = command.output();
        if !matches!(
            &direct,
            Err(error) if error.kind() == std::io::ErrorKind::ArgumentListTooLong
        ) {
            return self.command_result(&command, direct).map(|_| ());
        }
        if let Some(archiver) = archiver
            && Command::new(archiver)
                .arg("--version")
                .output()
                .is_ok_and(|version| {
                    version.status.success()
                        && String::from_utf8_lossy(&version.stdout)
                            .lines()
                            .next()
                            .is_some_and(|banner| {
                                banner.contains("LLVM") || banner.starts_with("GNU ar")
                            })
                })
        {
            return self.run(response::force(
                &command,
                &sidecar_path(output, "rsp"),
                false,
            )?);
        }

        let parts = sidecar_path(output, "archive-parts");
        std::fs::create_dir(&parts)
            .map_err(|error| format!("native archive staging '{}': {error}", parts.display()))?;
        let parts = crate::Scratch(parts);
        let filename = output.file_name().ok_or("archive requires a file name")?;
        if let Some(archiver) = archiver {
            let staged = parts.0.join(filename);
            let append = || {
                let mut command = Command::new(archiver);
                command.arg("qcS").arg(&staged);
                command
            };
            // Append preserves members that have the same basename across batches.
            for batch in archive_batches(&append(), objects) {
                let mut command = append();
                command.args(batch);
                self.run(command)?;
            }
            let mut index = Command::new(archiver);
            index.arg("s").arg(&staged);
            self.run(index)?;
            return std::fs::rename(&staged, output)
                .map_err(|error| format!("native archive '{}': {error}", output.display()));
        }

        // libtool expands archive inputs into their members. Only these generated
        // names enter the file list, so member paths can contain literal newlines.
        let mut archives = Vec::new();
        let part_command = libtool_archive(&parts.0.join(format!("part-{}.a", usize::MAX)));
        for (index, batch) in archive_batches(&part_command, objects).enumerate() {
            let name = PathBuf::from(format!("part-{index}.a"));
            let mut command = libtool_archive(&parts.0.join(&name));
            command.args(batch);
            self.run(command)?;
            archives.push(name);
        }
        let output = std::path::absolute(output).map_err(|error| error.to_string())?;
        let mut command = libtool_archive(&output);
        command.current_dir(&parts.0);
        self.archive_filelist(command, &parts.0.join("members"), &archives)
    }

    fn archive_filelist(
        &self,
        mut command: Command,
        path: &Path,
        objects: &[PathBuf],
    ) -> Result<(), String> {
        let mut contents = Vec::new();
        for object in objects {
            contents.extend_from_slice(object.as_os_str().as_encoded_bytes());
            contents.push(b'\n');
        }
        std::fs::write(path, contents)
            .map_err(|error| format!("native archive file list '{}': {error}", path.display()))?;
        let filelist = command
            .get_current_dir()
            .and_then(|directory| path.strip_prefix(directory).ok())
            .unwrap_or(path);
        command.arg("-filelist").arg(filelist);
        let result = self.run(command);
        let _ = std::fs::remove_file(path);
        result
    }

    fn run_output(&self, mut command: Command) -> Result<std::process::Output, String> {
        #[cfg(windows)]
        if let Some(environment) = &self.environment {
            environment.apply(&mut command);
        }
        let result = command.output();
        self.command_result(&command, result)
    }

    fn command_result(
        &self,
        command: &Command,
        result: std::io::Result<std::process::Output>,
    ) -> Result<std::process::Output, String> {
        let program = command.get_program().to_string_lossy().into_owned();
        let role = if self.zig && command.get_args().next().is_some_and(|arg| arg == "ar") {
            "native archive tool"
        } else if command.get_program() == self.compiler {
            "C compiler"
        } else if self.kind != crate::config::ArtifactKind::StaticLibrary {
            "native linker"
        } else {
            "native archive tool"
        };
        let result = result.map_err(|error| format!("cannot run {role} '{program}': {error}. Set CC to a C11 compiler executable (cl/clang-cl or a GCC/Clang-compatible driver) or to 'zig cc' with Zig on PATH; for MSVC, use a Developer Command Prompt"))?;
        if !result.status.success() {
            let target = self.cross.map_or_else(String::new, |target| {
                format!(" for native target {target}; check that this Zig installation and target SDK support the target")
            });
            return Err(format!(
                "{role} '{program}' failed ({}){target}:\n{}{}",
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(result)
    }

    fn resolve_cpp_linker(&self) -> Result<(OsString, zeo_build::native::LinkerKind), String> {
        use crate::config::LinkerPreference;
        use zeo_build::native::{DriverKind, LinkerKind, probe_driver_kind, probe_gnu_linker};

        #[cfg(windows)]
        let env_pairs = msvc_env_pairs(self.environment.as_ref());
        #[cfg(not(windows))]
        let env_pairs: Vec<(&'static str, OsString)> = Vec::new();
        let env_refs: Vec<(&str, &std::ffi::OsStr)> = env_pairs
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();

        let explicit_cxx = std::env::var_os("CXX").filter(|value| !value.is_empty());
        let cpp_driver = if let Some(cxx) = explicit_cxx {
            resolve(&cxx).map(PathBuf::into_os_string).unwrap_or(cxx)
        } else if self.is_clang() {
            sibling_cpp_driver(Path::new(&self.compiler), DriverKind::Clang, &env_refs)
                .unwrap_or_else(|| "c++".into())
        } else if self.is_gcc() {
            sibling_cpp_driver(Path::new(&self.compiler), DriverKind::Gcc, &env_refs)
                .unwrap_or_else(|| "c++".into())
        } else {
            "c++".into()
        };

        let cpp_kind = probe_driver_kind(Path::new(&cpp_driver), false, &env_refs);
        if self.effective_lto().is_enabled()
            && self.driver_kind.is_some()
            && cpp_kind != self.driver_kind
        {
            return Err(format!(
                "C++ linker '{}' does not match C compiler '{}' with LTO enabled; set CXX to a matching C++ driver or disable LTO with --lto off",
                Path::new(&cpp_driver).display(),
                Path::new(&self.compiler).display(),
            ));
        }
        let linker_kind = if cpp_kind == self.driver_kind {
            self.resolved_linker.kind
        } else if self.resolved_linker.kind == LinkerKind::System {
            LinkerKind::System
        } else if let Some(resolved) =
            probe_gnu_linker(Path::new(&cpp_driver), self.resolved_linker.kind, &env_refs)
        {
            resolved.kind
        } else if self.profile.linker == LinkerPreference::Auto {
            LinkerKind::System
        } else {
            let requested = self.resolved_linker.kind.as_str();
            return Err(format!(
                "requested linker '{requested}' is not supported by C++ linker '{}'",
                Path::new(&cpp_driver).display(),
            ));
        };
        Ok((cpp_driver, linker_kind))
    }

    fn resolve_archiver(&self) -> OsString {
        let compiler = Path::new(&self.compiler);
        #[cfg(windows)]
        let env_pairs = msvc_env_pairs(self.environment.as_ref());
        #[cfg(not(windows))]
        let env_pairs: Vec<(&'static str, OsString)> = Vec::new();
        let env_refs: Vec<(&str, &std::ffi::OsStr)> = env_pairs
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();

        if self.msvc {
            return zeo_build::native::find_tool_near_compiler(
                compiler,
                &["lib.exe", "llvm-lib.exe"],
                &env_refs,
                &[],
            )
            .map_or_else(
                || compiler.with_file_name("lib.exe").into_os_string(),
                PathBuf::into_os_string,
            );
        }
        if let Some(ar) = std::env::var_os("AR").filter(|value| !value.is_empty()) {
            return ar;
        }
        if cfg!(windows) {
            zeo_build::native::find_tool_near_compiler(
                compiler,
                &["llvm-ar.exe", "ar.exe"],
                &env_refs,
                &[],
            )
            .map_or_else(|| OsString::from("ar"), PathBuf::into_os_string)
        } else {
            resolve(std::ffi::OsStr::new("ar"))
                .or_else(|| {
                    zeo_build::native::find_tool_near_compiler(
                        compiler,
                        &["llvm-ar"],
                        &env_refs,
                        &[],
                    )
                })
                .map_or_else(|| OsString::from("ar"), PathBuf::into_os_string)
        }
    }
}

fn sibling_cpp_driver(
    c_compiler: &Path,
    kind: zeo_build::native::DriverKind,
    extra_env: &[(&str, &std::ffi::OsStr)],
) -> Option<OsString> {
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let stem = compiler_stem(c_compiler);
    let (prefix, base) = match kind {
        zeo_build::native::DriverKind::Clang => ("clang-", "clang++"),
        zeo_build::native::DriverKind::Gcc => ("gcc-", "g++"),
        zeo_build::native::DriverKind::ClangCl => return None,
    };
    let mut names = Vec::new();
    if let Some(version_suffix) = stem.strip_prefix(prefix)
        && !version_suffix.is_empty()
    {
        names.push(format!("{base}-{version_suffix}{exe_suffix}"));
    }
    names.push(format!("{base}{exe_suffix}"));
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    zeo_build::native::find_tool_near_compiler(c_compiler, &refs, extra_env, &[])
        .map(PathBuf::into_os_string)
}

pub(crate) const DARWIN_UNDEFINED_SYMBOLS: &str = "Undefined symbols for architecture ";

pub(crate) fn darwin_undefined_symbol(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix("\"_")?
        .strip_suffix("\", referenced from:")
}

fn summarize_link_failure(error: String) -> String {
    if std::env::var("ZEO_NATIVE_LINK_VERBOSE").as_deref() == Ok("1") {
        return error;
    }
    let darwin = error.contains(DARWIN_UNDEFINED_SYMBOLS);
    let lines = error
        .lines()
        .filter(|line| {
            line.contains("LNK2019")
                || line.contains("LNK2001")
                || line.contains("undefined reference")
                || line.contains("undefined symbol")
                || darwin
                    && (line.starts_with(DARWIN_UNDEFINED_SYMBOLS)
                        || darwin_undefined_symbol(line).is_some())
        })
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return error;
    }
    format!(
        "native link failed:\n{}\nSet ZEO_NATIVE_LINK_VERBOSE=1 for the full linker output.",
        lines.join("\n")
    )
}

fn resolve(program: &std::ffi::OsStr) -> Option<PathBuf> {
    if Path::new(program).is_file() {
        return std::path::absolute(program).ok();
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join(program))
        .flat_map(|path| {
            let exe = cfg!(windows).then(|| {
                let mut executable = path.clone().into_os_string();
                executable.push(".exe");
                PathBuf::from(executable)
            });
            std::iter::once(path).chain(exe)
        })
        .find(|path| path.is_file())
        .and_then(|path| std::path::absolute(path).ok())
}

fn path_option(option: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(option);
    argument.push(path);
    argument
}

fn libtool_archive(output: &Path) -> Command {
    let mut command = Command::new("/usr/bin/libtool");
    command.args(["-static", "-o"]).arg(output);
    command
}

fn archive_batches<'a>(
    command: &Command,
    mut objects: &'a [PathBuf],
) -> impl Iterator<Item = &'a [PathBuf]> + use<'a> {
    // Darwin's ARG_MAX includes the inherited environment. Reserve space for
    // executable path resolution and the arguments added by a system tool shim.
    const DARWIN_ARG_MAX: usize = 256 * 1024;
    const SHIM_RESERVE: usize = 16 * 1024;
    let slot = |length| length + 1 + size_of::<usize>();
    let environment: usize = std::env::vars_os()
        .map(|(key, value)| slot(key.len() + 1 + value.len()))
        .sum();
    let command: usize = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|argument| slot(argument.len()))
        .sum();
    let budget = (DARWIN_ARG_MAX - SHIM_RESERVE).saturating_sub(environment + command);

    std::iter::from_fn(move || {
        let (first, rest) = objects.split_first()?;
        let mut remaining = budget.saturating_sub(slot(first.as_os_str().len()));
        let following = rest.iter().take_while(|object| {
            let Some(next) = remaining.checked_sub(slot(object.as_os_str().len())) else {
                return false;
            };
            remaining = next;
            true
        });
        let (batch, tail) = objects.split_at(1 + following.count());
        objects = tail;
        Some(batch)
    })
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut out = base.as_os_str().to_owned();
    out.push(".");
    out.push(suffix);
    PathBuf::from(out)
}

fn compiler_stem(compiler: &Path) -> String {
    compiler
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

#[cfg(windows)]
fn msvc_env_pairs(
    environment: Option<&crate::toolchain_env::MsvcEnvironment>,
) -> Vec<(&'static str, OsString)> {
    if let Some(env) = environment {
        ["PATH", "INCLUDE", "LIB", "LIBPATH"]
            .into_iter()
            .filter_map(|name| env.value(name).map(|value| (name, value)))
            .collect()
    } else {
        Vec::new()
    }
}

fn is_clang_cl_driver(
    compiler: &Path,
    msvc: bool,
    driver_kind: Option<zeo_build::native::DriverKind>,
) -> bool {
    msvc && (driver_kind == Some(zeo_build::native::DriverKind::ClangCl)
        || (driver_kind.is_none() && compiler_stem(compiler) == "clang-cl"))
}

fn is_cl_driver(
    compiler: &Path,
    msvc: bool,
    driver_kind: Option<zeo_build::native::DriverKind>,
) -> bool {
    msvc && !is_clang_cl_driver(compiler, msvc, driver_kind)
}

fn is_clang_driver(
    compiler: &Path,
    msvc: bool,
    driver_kind: Option<zeo_build::native::DriverKind>,
) -> bool {
    !msvc
        && (driver_kind == Some(zeo_build::native::DriverKind::Clang)
            || (driver_kind.is_none() && compiler_stem(compiler).contains("clang")))
}

fn resolve_linker(
    compiler: &Path,
    msvc: bool,
    driver_kind: Option<zeo_build::native::DriverKind>,
    kind: crate::config::ArtifactKind,
    profile: &crate::config::Profile,
    extra_env: &[(&str, &std::ffi::OsStr)],
) -> Result<zeo_build::native::ResolvedLinker, String> {
    use crate::config::{ArtifactKind, LinkerPreference};
    use zeo_build::native::{LinkerKind, ResolvedLinker, probe_gnu_linker, probe_lld_link};

    if kind == ArtifactKind::StaticLibrary {
        return Ok(ResolvedLinker::default());
    }
    let is_cl = is_cl_driver(compiler, msvc, driver_kind);
    let is_clang_cl = is_clang_cl_driver(compiler, msvc, driver_kind);
    let is_clang = is_clang_driver(compiler, msvc, driver_kind);

    if is_cl {
        return match profile.linker {
            LinkerPreference::Auto | LinkerPreference::System => Ok(ResolvedLinker::default()),
            LinkerPreference::Lld => {
                if profile.lto.is_enabled() {
                    return Err(
                        "MSVC cl.exe /GL LTO objects cannot be linked with lld-link; use linker = 'system' or CC=clang-cl for ThinLTO"
                            .into(),
                    );
                }
                probe_lld_link(compiler, extra_env).ok_or_else(|| {
                    "requested linker 'lld' was not found (expected lld-link)".into()
                })
            }
            LinkerPreference::Mold => {
                Err("linker 'mold' is not supported with MSVC toolchains".into())
            }
        };
    }

    if is_clang_cl {
        return match profile.linker {
            LinkerPreference::Auto => {
                if profile.lto.is_enabled() {
                    probe_lld_link(compiler, extra_env).ok_or_else(|| {
                        "clang-cl LTO requires linker = 'lld' or 'auto' with lld-link".into()
                    })
                } else {
                    Ok(probe_lld_link(compiler, extra_env).unwrap_or_default())
                }
            }
            LinkerPreference::Lld => probe_lld_link(compiler, extra_env)
                .ok_or_else(|| "requested linker 'lld' was not found (expected lld-link)".into()),
            LinkerPreference::System => {
                if profile.lto.is_enabled() {
                    Err("clang-cl LTO requires linker = 'lld' or 'auto' with lld-link".into())
                } else {
                    Ok(ResolvedLinker::default())
                }
            }
            LinkerPreference::Mold => {
                Err("linker 'mold' is not supported with MSVC toolchains".into())
            }
        };
    }

    if is_clang {
        return match profile.linker {
            LinkerPreference::Auto => {
                if profile.lto == crate::config::LtoMode::Thin {
                    Ok(probe_gnu_linker(compiler, LinkerKind::Lld, extra_env).unwrap_or_default())
                } else {
                    Ok(probe_gnu_linker(compiler, LinkerKind::Mold, extra_env)
                        .or_else(|| probe_gnu_linker(compiler, LinkerKind::Lld, extra_env))
                        .unwrap_or_default())
                }
            }
            LinkerPreference::System => Ok(ResolvedLinker::default()),
            LinkerPreference::Lld => probe_gnu_linker(compiler, LinkerKind::Lld, extra_env)
                .ok_or_else(|| {
                    "requested linker 'lld' is not supported by the active Clang driver".into()
                }),
            LinkerPreference::Mold => probe_gnu_linker(compiler, LinkerKind::Mold, extra_env)
                .ok_or_else(|| {
                    "requested linker 'mold' is not supported by the active Clang driver".into()
                }),
        };
    }

    match profile.linker {
        LinkerPreference::Auto | LinkerPreference::System => Ok(ResolvedLinker::default()),
        LinkerPreference::Lld => {
            if profile.lto.is_enabled() {
                return Err(
                    "GCC LTO is incompatible with linker = 'lld'; use linker = 'system' or CC=clang for ThinLTO"
                        .into(),
                );
            }
            probe_gnu_linker(compiler, LinkerKind::Lld, extra_env).ok_or_else(|| {
                "requested linker 'lld' is not supported by the active C driver".into()
            })
        }
        LinkerPreference::Mold => {
            if profile.lto.is_enabled() {
                return Err(
                    "GCC LTO is incompatible with linker = 'mold'; use linker = 'system' or CC=clang for ThinLTO"
                        .into(),
                );
            }
            probe_gnu_linker(compiler, LinkerKind::Mold, extra_env).ok_or_else(|| {
                "requested linker 'mold' is not supported by the active C driver".into()
            })
        }
    }
}

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

mod closure;
mod response;
#[cfg(test)]
mod tests;

pub(crate) use closure::{DependencyClosure, ToolchainContext};

pub struct Toolchain {
    kind: crate::config::ArtifactKind,
    compiler: OsString,
    msvc: bool,
    profile: crate::config::Profile,
    floating: bool,
    threads: bool,
    net: bool,
    dl: bool,
    aggressive_inlining: bool,
    cpp_linker: bool,
    #[cfg(windows)]
    environment: Option<crate::toolchain_env::MsvcEnvironment>,
}

impl Toolchain {
    pub fn new(
        profile: &crate::config::Profile,
        floating: bool,
        threads: bool,
        kind: crate::config::ArtifactKind,
    ) -> Result<Self, String> {
        let explicit_compiler = std::env::var_os("CC");
        let compiler = explicit_compiler
            .clone()
            .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
        if compiler.is_empty() {
            return Err(
                "CC must name a C compiler executable; omit CC to use the platform default".into(),
            );
        }
        #[cfg(windows)]
        let environment = if explicit_compiler.is_none() && resolve(&compiler).is_none() {
            Some(crate::toolchain_env::msvc()?)
        } else {
            None
        };
        #[cfg(windows)]
        let compiler = environment
            .as_ref()
            .map_or(compiler, |env| env.compiler.as_os_str().to_owned());
        let compiler = resolve(&compiler)
            .map(std::path::PathBuf::into_os_string)
            .unwrap_or(compiler);
        let stem = Path::new(&compiler)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let msvc = matches!(stem.as_str(), "cl" | "clang-cl");
        Ok(Self {
            kind,
            compiler,
            msvc,
            profile: profile.clone(),
            floating,
            threads,
            net: false,
            dl: false,
            aggressive_inlining: false,
            cpp_linker: false,
            #[cfg(windows)]
            environment,
        })
    }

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
        if self.cpp_linker {
            return Ok(None);
        }
        let _phase = crate::metrics::phase("toolchain_identity");
        // Reuse is enabled only for the validated native MSVC layout. Unknown
        // drivers/wrappers remain usable but never share native cached artifacts.
        if !cfg!(windows) || !self.msvc || !Path::new(&self.compiler).is_file() {
            return Ok(None);
        }
        for option in ["CL", "_CL_", "LINK", "_LINK_"] {
            if std::env::var_os(option).is_some_and(|value| !value.is_empty()) {
                return Err(format!(
                    "unset {option}; ambient native-tool flags are not supported by controlled Zeo builds"
                ));
            }
        }
        let bin = Path::new(&self.compiler).parent().unwrap();
        if !["cl.exe", "c1.dll", "c2.dll", "link.exe"]
            .iter()
            .all(|name| bin.join(name).is_file())
        {
            return Ok(None);
        }
        if Path::new(&self.compiler)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase()
            != "cl.exe"
        {
            return Ok(None);
        }
        Ok(closure::context(self, bin).ok())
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
        let _phase = crate::metrics::phase("toolchain_identity");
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
    fn validate_closures_with_hook<F: FnOnce()>(
        &self,
        context: &ToolchainContext,
        dependencies: &[DependencyClosure],
        after_replay: F,
    ) -> Result<Vec<Option<String>>, String> {
        let _phase = crate::metrics::phase("toolchain_identity");
        let dependency_refs = dependencies.iter().collect::<Vec<_>>();
        let mut identities = closure::validate_batch(context, &dependency_refs)?;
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
        let _validation = crate::metrics::phase("native_dependency_validation");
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
            let rechecked = closure::validate_batch(context, &recheck_deps)?;
            for (index, identity) in recheck_indices.into_iter().zip(rechecked) {
                identities[index] = identity;
            }
        }
        if !closure::validate_context(self, context) {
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

    fn compile_with_hook<F: FnOnce()>(
        &self,
        source: &Path,
        object: &Path,
        context: Option<&ToolchainContext>,
        between_discovery_and_compile: F,
    ) -> Result<Option<DependencyClosure>, String> {
        let dependency = object.with_extension("dependencies.json");
        let discovery = object.with_extension("discovery.json");
        let preprocessed = object.with_extension("discovery.i");
        let baseline = if let Some(context) = context {
            let _phase = crate::metrics::phase("native_dependency_discovery");
            crate::metrics::count("dependency_discoveries", 1);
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
                match closure::compile_static(context, &discovery, source) {
                    Ok(Some(closure)) => Some(closure),
                    Ok(None) => {
                        let mut command = self.compile_command(object);
                        let mut output = std::ffi::OsString::from("/Fi");
                        output.push(&preprocessed);
                        command.arg("/P").arg(output).arg(source);
                        command.current_dir(
                            source
                                .parent()
                                .ok_or("C source requires a parent directory")?,
                        );
                        self.run(response::prepare(
                            command,
                            &object.with_extension("preprocess.rsp"),
                            self.msvc,
                        )?)
                        .ok()
                        .and_then(|()| {
                            closure::compile(context, &discovery, &preprocessed, source).ok()
                        })
                    }
                    Err(_) => None,
                }
            } else {
                None
            }
        } else {
            None
        };
        between_discovery_and_compile();
        let _phase = crate::metrics::phase("native_compile");
        crate::metrics::count("compiled_objects", 1);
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
        self.run(response::prepare(
            command,
            &object.with_extension("rsp"),
            self.msvc,
        )?)?;
        if let (Some(context), Some(baseline)) = (context, baseline) {
            if !closure::verify_compile(context, &dependency, source, &baseline)? {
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
        self.compile_many_with_hook(inputs, context, || {})
    }

    fn compile_many_with_hook<F: FnOnce()>(
        &self,
        inputs: &[(PathBuf, PathBuf)],
        context: Option<&ToolchainContext>,
        between_discovery_and_compile: F,
    ) -> Result<Vec<Option<DependencyClosure>>, String> {
        let Some((_, first)) = inputs.first() else {
            return Ok(Vec::new());
        };
        let directory = first
            .parent()
            .ok_or("object requires an output directory")?;
        let source_directory = inputs[0]
            .0
            .parent()
            .ok_or("C source requires a parent directory")?;
        if inputs
            .iter()
            .any(|(source, _)| source.parent() != Some(source_directory))
        {
            return Err("batched C sources require one controlled source directory".into());
        }
        let cl = Path::new(&self.compiler)
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case("cl"));
        let mut outputs = std::collections::HashSet::new();
        let batch = cl
            && inputs.iter().all(|(source, object)| {
                object.parent() == Some(directory)
                    && source.file_stem() == object.file_stem()
                    && object.extension().is_some_and(|ext| ext == "obj")
                    && outputs.insert(object)
            });
        if !batch {
            let mut dependencies = Vec::with_capacity(inputs.len());
            let mut hook = Some(between_discovery_and_compile);
            for (source, object) in inputs {
                dependencies.push(self.compile_with_hook(source, object, context, || {
                    if let Some(hook) = hook.take() {
                        hook();
                    }
                })?);
            }
            return Ok(dependencies);
        }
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
                closure::compile_many_static(context, &discovery_directory, inputs).ok()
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
        self.run(response::prepare(
            command,
            &directory.join("compile.rsp"),
            true,
        )?)?;
        if let (Some(context), Some(baselines)) = (context, baselines) {
            if !closure::verify_compile_many(context, &dependency_directory, inputs, &baselines)? {
                return Err("C compiler dependencies changed during compilation; retry".into());
            }
            Ok(baselines.into_iter().map(Some).collect())
        } else {
            Ok(vec![None; inputs.len()])
        }
    }

    fn compile_command(&self, object: &Path) -> Command {
        let mut command = Command::new(&self.compiler);
        if self.msvc {
            command
                .args(["/nologo", "/std:c11", "/TC", "/c"])
                .arg(if self.profile.optimized { "/O2" } else { "/Od" })
                .arg(path_option("/Fo", object));
            if self.floating {
                command.arg("/fp:strict");
            }
            if self.profile.debug_info {
                command.arg("/Z7");
            }
            if self.profile.name == "iteration" && self.aggressive_inlining {
                command.arg("/Ob3");
            }
            if self.profile.lto {
                command.arg("/GL");
            }
        } else {
            command
                .args(["-std=c11", "-pedantic-errors", "-c"])
                .arg(if self.profile.name == "shipping" {
                    "-O3"
                } else if self.profile.optimized {
                    "-O2"
                } else {
                    "-O0"
                })
                .arg("-o")
                .arg(object);
            if self.kind == crate::config::ArtifactKind::SharedLibrary {
                command.args(["-fPIC", "-fvisibility=hidden"]);
            }
            if self.floating {
                command.args([
                    "-ffp-contract=off",
                    "-frounding-math",
                    "-fexcess-precision=standard",
                ]);
            }
            if self.profile.debug_info {
                command.arg("-g");
            }
            if self.profile.lto {
                command.arg("-flto");
            }
        }
        if self.threads && !self.msvc {
            command.arg("-pthread");
        }
        command
    }
    fn preprocessor_digest(&self, source: &Path) -> Result<String, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stem = format!("zeo-preprocessor-{}-{id}", std::process::id());
        let output = std::env::temp_dir().join(format!("{stem}.i"));
        let object = std::env::temp_dir().join(format!("{stem}.obj"));
        let response = std::env::temp_dir().join(format!("{stem}.rsp"));
        let mut command = self.compile_command(&object);
        let mut output_argument = std::ffi::OsString::from("/Fi");
        output_argument.push(&output);
        command.arg("/P").arg(output_argument).arg(source);
        command.current_dir(
            source
                .parent()
                .ok_or("C source requires a parent directory")?,
        );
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
            let mut command = if self.msvc {
                Command::new(Path::new(&self.compiler).with_file_name("lib.exe"))
            } else {
                Command::new(std::env::var_os("AR").unwrap_or_else(|| "ar".into()))
            };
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
        let mut command = Command::new(if self.cpp_linker && !self.msvc {
            std::env::var_os("CXX").unwrap_or_else(|| "c++".into())
        } else {
            self.compiler.clone()
        });
        if self.msvc {
            command.arg("/nologo").arg(path_option("/Fe", executable));
        } else {
            command.arg("-o").arg(executable);
        }
        command.args(objects);
        if self.threads && !self.msvc {
            command.arg("-pthread");
        }
        if self.kind == crate::config::ArtifactKind::SharedLibrary && !self.msvc {
            command.arg("-shared").arg("-Wl,-z,defs");
        }
        if self.floating && !self.msvc {
            command.arg("-lm");
        }
        if self.net && !self.msvc && cfg!(windows) {
            command.arg("-lws2_32");
        }
        if self.dl && !self.msvc && cfg!(target_os = "linux") {
            command.arg("-ldl");
        }
        if self.msvc {
            command.args(["/link", "/INCREMENTAL:NO"]);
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
            if context.is_some() {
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
            if self.profile.lto {
                command.arg("/LTCG");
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
        } else if self.profile.lto {
            command.arg("-flto");
        }
        command.current_dir(
            executable
                .parent()
                .ok_or("executable requires an output directory")?,
        );
        let output = self
            .run_output(response::prepare(
                command,
                &executable.with_extension("rsp"),
                self.msvc,
            )?)
            .map_err(summarize_link_failure)?;
        if let Some(context) = context {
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
    fn run(&self, command: Command) -> Result<(), String> {
        self.run_output(command).map(|_| ())
    }
    fn run_output(&self, mut command: Command) -> Result<std::process::Output, String> {
        #[cfg(windows)]
        if let Some(environment) = &self.environment {
            environment.apply(&mut command);
        }
        let program = command.get_program().to_string_lossy().into_owned();
        let role = if command.get_program() == self.compiler {
            "C compiler"
        } else {
            "native archive tool"
        };
        let result = command.output().map_err(|error| format!("cannot run {role} '{program}': {error}. Set CC to a C11 compiler executable (cl/clang-cl or a GCC/Clang-compatible driver); for MSVC, use a Developer Command Prompt"))?;
        if !result.status.success() {
            return Err(format!(
                "{role} '{program}' failed ({}):\n{}{}",
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(result)
    }
}

fn summarize_link_failure(error: String) -> String {
    if std::env::var("ZEO_NATIVE_LINK_VERBOSE").as_deref() == Ok("1") {
        return error;
    }
    let lines = error
        .lines()
        .filter(|line| {
            line.contains("LNK2019")
                || line.contains("LNK2001")
                || line.contains("undefined reference")
                || line.contains("undefined symbol")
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
            [
                path.clone(),
                path.with_extension(std::env::consts::EXE_EXTENSION),
            ]
        })
        .find(|path| path.is_file())
        .and_then(|path| std::path::absolute(path).ok())
}

fn path_option(option: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(option);
    argument.push(path);
    argument
}

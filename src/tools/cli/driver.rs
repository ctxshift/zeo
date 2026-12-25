use super::args::build_args;
use super::spec::{COMMAND_SPECS, command_help, render_top_help};
use super::verify::{SourceRequest, Verification};
use crate::toolchain::{CrossTarget, DARWIN_UNDEFINED_SYMBOLS, darwin_undefined_symbol};
use crate::{
    build_steps, c, cache, check, component_inspect, comptime, config, diagnostics, formatter,
    init, metrics, package_fetch, packages, project, run_command, source_tools, test_runner,
    toolchain_env, wasm_backend, wasm_toolchain, wit_bindings,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
struct NativeBuildFeatures {
    floating: bool,
    threads: bool,
    net: bool,
    dl: bool,
    aggressive_inlining: bool,
}

impl NativeBuildFeatures {
    fn from_units(units: &[c::Unit]) -> Self {
        Self {
            floating: units.iter().any(|unit| unit.floating),
            threads: units.iter().any(|unit| unit.threads),
            net: units.iter().any(|unit| unit.net),
            dl: units.iter().any(|unit| unit.dl),
            aggressive_inlining: units.iter().any(|unit| unit.specialization || unit.threads),
        }
    }
}

pub(super) fn run(
    args: Vec<std::ffi::OsString>,
    format: diagnostics::Format,
) -> Result<(), diagnostics::Failure> {
    match args.first().and_then(|arg| arg.to_str()) {
        Some("--help" | "-h" | "help") if args.len() == 1 => {
            println!("{}", render_top_help());
            return Ok(());
        }
        Some("--version" | "-V" | "version") if args.len() == 1 => {
            println!("zeo {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--build-info") if args.len() == 1 => {
            println!("zeo {}", env!("CARGO_PKG_VERSION"));
            println!("manifest parser: {}", config::manifest_parser_id());
            println!(
                "language surface: {}",
                crate::editor_surface::language_surface_id()
            );
            println!(
                "executable: {}",
                std::env::current_exe()
                    .map_err(|error| error.to_string())?
                    .display()
            );
            return Ok(());
        }
        Some(command) if COMMAND_SPECS.iter().any(|spec| spec.name == command) => {
            if (args.len() == 2
                || (matches!(command, "setup" | "doctor") && args.len() == 3 && args[1] == "wasm"))
                && args
                    .last()
                    .is_some_and(|arg| arg == "--help" || arg == "-h")
            {
                println!("{}", command_help(command));
                return Ok(());
            }
        }
        Some(command) => {
            return Err(format!("unknown command '{command}'; run 'zeo --help'").into());
        }
        None => return Err("missing command; run 'zeo --help'".into()),
    }
    if args.first().is_some_and(|arg| arg == "init") {
        return init::run(&args[1..]).map_err(Into::into);
    }
    if args.first().is_some_and(|arg| arg == "component") {
        return component_inspect::run(&args[1..]).map_err(Into::into);
    }
    if args.first().is_some_and(|arg| arg == "fmt") {
        return formatter::run(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "test") {
        return test_runner::run(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "run") {
        return run_command::run(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "serve") {
        return run_command::serve(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "env") {
        return toolchain_env::run(&args[1..]).map_err(Into::into);
    }
    if let Some(command) = args
        .first()
        .and_then(|arg| arg.to_str())
        .filter(|arg| matches!(*arg, "setup" | "doctor"))
    {
        return wasm_toolchain::run(command, &args[1..]).map_err(Into::into);
    }
    if let Some(command) = args
        .first()
        .and_then(|arg| arg.to_str())
        .filter(|arg| matches!(*arg, "check" | "lint"))
    {
        return source_tools::run(command, &args[1..], format);
    }
    if args.first().is_some_and(|arg| arg == "lock") {
        if args.len() != 2 && !(args.len() == 4 && args[2] == "--package-cache") {
            return Err(format!("usage: {}", command_help("lock")).into());
        }
        let manifest = Path::new(&args[1]);
        let package_cache = if args.len() == 4 {
            PathBuf::from(&args[3])
        } else {
            manifest
                .parent()
                .unwrap_or(Path::new("."))
                .join(".zeo-packages")
        };
        packages::Graph::load(manifest, &package_cache, true, false)?;
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "fetch") {
        let explicit_manifest = args
            .get(1)
            .is_some_and(|arg| !arg.to_string_lossy().starts_with('-'));
        let manifest = if explicit_manifest {
            Path::new(&args[1])
        } else {
            Path::new("package.toml")
        };
        if !explicit_manifest && !manifest.is_file() {
            return Err(
                "no package.toml in the current directory; pass a manifest path to zeo fetch"
                    .into(),
            );
        }
        let mut package_cache = manifest
            .parent()
            .unwrap_or(Path::new("."))
            .join(".zeo-packages");
        let mut registry_url = None;
        let mut github_repo = None;
        let mut index = if explicit_manifest { 2 } else { 1 };
        while index < args.len() {
            if args[index] == "--package-cache" && index + 1 < args.len() {
                index += 1;
                package_cache = PathBuf::from(&args[index]);
            } else if args[index] == "--registry-url" && index + 1 < args.len() {
                index += 1;
                registry_url = Some(args[index].to_str().ok_or("registry URL must be UTF-8")?);
            } else if args[index] == "--github-repo" && index + 1 < args.len() {
                index += 1;
                github_repo = Some(args[index].to_str().ok_or("GitHub repo must be UTF-8")?);
            } else {
                return Err(format!("usage: {}", command_help("fetch")).into());
            }
            index += 1;
        }
        if registry_url.is_some() && github_repo.is_some() {
            return Err("--registry-url and --github-repo cannot be combined".into());
        }
        package_fetch::run(manifest, &package_cache, registry_url, github_repo)?;
        return Ok(());
    }
    let args = if args.first().is_some_and(|arg| arg == "build") {
        build_args(&args)?
    } else {
        args
    };
    compile(&args, None, None, None, format)
}

pub(super) fn verify(
    args: &[std::ffi::OsString],
    verification: &mut Verification,
) -> Result<(), diagnostics::Failure> {
    compile(
        args,
        None,
        None,
        Some(verification),
        diagnostics::Format::Human,
    )
}

pub(crate) fn build_test(
    args: &[std::ffi::OsString],
    cache: &cache::Cache,
    selection: Option<&[&str]>,
) -> Result<(), diagnostics::Failure> {
    cache.start_build();
    compile(
        &build_args(args)?,
        Some(cache),
        selection,
        None,
        diagnostics::Format::Human,
    )
}

fn compile(
    args: &[std::ffi::OsString],
    test_cache: Option<&cache::Cache>,
    selection: Option<&[&str]>,
    verification: Option<&mut Verification>,
    diagnostic_format: diagnostics::Format,
) -> Result<(), diagnostics::Failure> {
    let mode = if selection.is_some() {
        cache::BuildMode::CachedOnly
    } else if test_cache.is_some() {
        cache::BuildMode::Test
    } else {
        cache::BuildMode::Build
    };
    if args.len() < 4 || args[2] != "-o" || (args[0] != "build" && args[0] != "emit-c") {
        let command = args.first().and_then(|arg| arg.to_str()).unwrap_or("build");
        return Err(format!("usage: {}", command_help(command)).into());
    }
    let source_path = Path::new(&args[1]);
    let output = Path::new(&args[3]);
    if source_path
        .canonicalize()
        .ok()
        .is_some_and(|path| output.canonicalize().ok() == Some(path))
    {
        return Err("output must differ from the source file or manifest".into());
    }
    let mut cache_directory = output.parent().unwrap_or(Path::new(".")).join(".zeo-cache");
    let mut cache_dir_explicit = false;
    let mut no_cache = false;
    let mut explain = false;
    let mut locked = false;
    let mut package_cache = source_path
        .parent()
        .unwrap_or(Path::new("."))
        .join(".zeo-packages");
    let mut target = None;
    let mut test_names = Vec::new();
    let mut test_harness = false;
    let mut test_module = None;
    let mut kind = None;
    let mut platform = None;
    let mut direct_wasm = false;
    let mut emit_object = false;
    let mut link_inputs = Vec::new();
    let mut profile_name = String::from(if verification.is_some() {
        "iteration"
    } else {
        "debug"
    });
    let mut runtime_checks = None;
    let mut float_mode_override = None;
    let mut linker_override = None;
    let mut lto_override = None;
    let mut incremental_link_override = None;
    let mut single_threaded = false;
    let mut comptime = comptime::config::Settings::default();
    let mut verification_inputs = Vec::new();
    let mut index = 4;
    while index < args.len() {
        if let Some(
            flag @ ("--target-pointer-bits"
            | "--target-atomics"
            | "--native-target"
            | "--comptime-steps"
            | "--comptime-memory"
            | "--comptime-ms"
            | "--comptime-input"),
        ) = args[index].to_str()
            && index + 1 < args.len()
        {
            comptime.option(flag, &args[index + 1])?;
            if verification.is_some() && flag == "--comptime-input" {
                verification_inputs.push(&args[index + 1]);
            }
            index += 1;
        } else if args[index] == "--kind" && index + 1 < args.len() {
            index += 1;
            kind = Some(config::ArtifactKind::parse(
                args[index].to_str().ok_or("artifact kind must be UTF-8")?,
            )?);
        } else if args[index] == "--emit-object" {
            emit_object = true;
        } else if args[index] == "--backend" && index + 1 < args.len() {
            if args[0] != "build" {
                return Err("--backend is only supported by build".into());
            }
            index += 1;
            direct_wasm = match args[index].to_str() {
                Some("direct-wasm") => true,
                Some("c") => false,
                _ => return Err("--backend expects c or direct-wasm".into()),
            };
        } else if args[index] == "--platform" && index + 1 < args.len() {
            index += 1;
            platform = Some(config::Platform::parse(
                args[index].to_str().ok_or("platform must be UTF-8")?,
            )?);
        } else if args[index] == "--link-input" && index + 1 < args.len() {
            index += 1;
            let canonical = PathBuf::from(&args[index])
                .canonicalize()
                .map_err(|e| format!("link input: {e}"))?;
            link_inputs.push(
                crate::project::lexical_key(&canonical).map_err(|e| format!("link input: {e}"))?,
            );
        } else if args[index] == "--explain" {
            explain = true;
        } else if args[index] == "--no-cache" {
            no_cache = true;
        } else if args[index] == "--timings"
            || args[index] == "--diagnostic-format=json"
            || args[index] == "--diagnostic-format=human"
            || args[index] == "--diagnostic-format=compact"
        {
        } else if args[index] == "--locked" {
            locked = true;
        } else if args[index] == "--single-threaded" {
            single_threaded = true;
        } else if args[index] == "--package-cache" && index + 1 < args.len() {
            index += 1;
            package_cache = PathBuf::from(&args[index]);
        } else if args[index] == "--cache-dir" && index + 1 < args.len() {
            index += 1;
            cache_dir_explicit = true;
            cache_directory = PathBuf::from(&args[index]);
        } else if args[index] == "--runtime-checks" && index + 1 < args.len() {
            index += 1;
            runtime_checks = Some(match args[index].to_str() {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("--runtime-checks expects on or off".into()),
            });
        } else if args[index] == "--float-mode" && index + 1 < args.len() {
            index += 1;
            float_mode_override = Some(config::FloatMode::parse(
                args[index].to_str().ok_or("float-mode must be UTF-8")?,
            )?);
        } else if args[index] == "--linker" && index + 1 < args.len() {
            index += 1;
            linker_override = Some(config::LinkerPreference::parse(
                args[index].to_str().ok_or("linker must be UTF-8")?,
            )?);
        } else if args[index] == "--lto" && index + 1 < args.len() {
            index += 1;
            lto_override = Some(config::LtoMode::parse(
                args[index].to_str().ok_or("lto must be UTF-8")?,
            )?);
        } else if args[index] == "--incremental-link" {
            incremental_link_override = Some(true);
        } else if args[index] == "--test-name" && index + 1 < args.len() {
            index += 1;
            test_names.push(
                args[index]
                    .to_str()
                    .ok_or("test name must be UTF-8")?
                    .to_owned(),
            );
        } else if args[index] == "--test-harness" {
            test_harness = true;
        } else if args[index] == "--test-module" && index + 1 < args.len() {
            index += 1;
            test_module = Some(
                args[index]
                    .to_str()
                    .ok_or("test module must be UTF-8")?
                    .to_owned(),
            );
        } else if (args[index] == "--target" || args[index] == "--profile")
            && index + 1 < args.len()
        {
            let is_target = args[index] == "--target";
            index += 1;
            let value = args[index]
                .to_str()
                .ok_or("target/profile must be UTF-8")?
                .to_owned();
            if is_target {
                target = Some(value);
            } else {
                profile_name = value;
            }
        } else {
            return Err(format!(
                "unknown or incomplete option: {}",
                args[index].to_string_lossy()
            )
            .into());
        }
        index += 1;
    }
    if emit_object && !direct_wasm {
        return Err("--emit-object requires zeo build --backend direct-wasm".into());
    }
    if single_threaded {
        if args.iter().any(|arg| arg == "--target-atomics") && comptime.atomic32 {
            return Err("--single-threaded cannot be combined with --target-atomics 32".into());
        }
        comptime.single_threaded = true;
        comptime.atomic32 = false;
    }
    comptime.validate()?;
    if verification.is_some() && comptime.cross_native_target().is_some() {
        return Err("Lean verification requires the hosted native target".into());
    }
    let cross = if args[0] == "build" {
        comptime
            .cross_native_target()
            .map(CrossTarget::select)
            .transpose()?
    } else {
        None
    };
    if let Some(target) = cross {
        // Generated C files have stable names within a native build cache.
        // Isolate them as well as any native artifacts when targets overlap.
        cache_directory = cache_directory.join("targets").join(target.to_string());
    }
    let explicit_pointer_bits = args.iter().any(|arg| arg == "--target-pointer-bits");
    let explicit_atomics = args.iter().any(|arg| arg == "--target-atomics");
    if !test_harness && test_names.len() > 1 {
        return Err("multiple --test-name flags require --test-harness".into());
    }
    if test_harness && test_names.is_empty() {
        return Err("--test-harness requires at least one --test-name".into());
    }
    let single_test = (!test_harness)
        .then(|| test_names.first().map(String::as_str))
        .flatten();
    let harness_tests: &[String] = if test_harness { &test_names } else { &[] };
    let manifest = if source_path.extension().is_some_and(|e| e == "toml") {
        Some(config::Manifest::load(source_path)?)
    } else {
        None
    };
    let mut profile = if let Some(manifest) = &manifest {
        manifest.profile(&profile_name)?
    } else {
        config::Profile::named(&profile_name)?
    };
    if let Some(checks) = runtime_checks {
        profile.runtime_checks = checks;
    }
    if let Some(mode) = float_mode_override {
        profile.float_mode = mode;
    }
    if let Some(linker) = linker_override {
        profile.linker = linker;
    }
    if let Some(lto) = lto_override {
        profile.lto = lto;
    }
    if let Some(incremental) = incremental_link_override {
        profile.incremental_link = incremental;
    }
    profile.validate_overrides()?;
    if let Some(verification) = verification {
        Verification::require_runtime_checks(&profile)?;
        let mut kind = config::ArtifactKind::Executable;
        let package_laws = target.is_none()
            && verification.discovers_source_laws()
            && manifest
                .as_ref()
                .is_some_and(|manifest| !manifest.law_targets.is_empty());
        if let Some(manifest) = &manifest
            && target.is_none()
            && (!package_laws
                || manifest
                    .targets
                    .iter()
                    .any(|(name, target)| !target.is_integration_test(name)))
        {
            target = Some(super::args::default_build_target(manifest)?);
        }
        let law_target = manifest.as_ref().is_some_and(|manifest| {
            target
                .as_ref()
                .is_some_and(|name| manifest.law_targets.contains_key(name))
        });
        if law_target && !verification.discovers_source_laws() {
            return Err(
                "law targets require source-law verification without --laws or --contracts".into(),
            );
        }
        if let Some(manifest) = &manifest
            && !law_target
            && target.is_some()
        {
            let selected = manifest.target(target.as_deref())?;
            if platform.is_some_and(|platform| platform != selected.effective_platform()) {
                return Err("--platform conflicts with the selected manifest target".into());
            }
            comptime.select_target(selected, explicit_pointer_bits, explicit_atomics)?;
            kind = selected.kind;
        } else {
            if manifest.is_none() && target.is_some() {
                return Err("--target requires a TOML manifest".into());
            }
            if manifest.is_none() && locked {
                return Err("--locked requires a TOML manifest".into());
            }
            comptime.apply_platform(
                platform.unwrap_or_default(),
                explicit_pointer_bits,
                explicit_atomics,
            )?;
            if manifest.is_some() {
                kind = config::ArtifactKind::StaticLibrary;
            }
        }
        Verification::require_host(&comptime)?;
        return verification.finish(
            &SourceRequest {
                path: source_path,
                manifest: manifest.as_ref(),
                package_cache: &package_cache,
                locked,
                target: target.as_deref(),
                package_laws,
                kind,
                settings: comptime,
                comptime_inputs: verification_inputs,
            },
            &profile,
        );
    }
    if no_cache {
        if args[0] != "build" {
            return Err("--no-cache is only supported by build".into());
        }
        if cache_dir_explicit {
            return Err("--no-cache cannot be combined with --cache-dir".into());
        }
        if explain {
            return Err("--no-cache cannot be combined with --explain".into());
        }
        if manifest.is_some() {
            return Err("--no-cache is not supported with TOML manifests".into());
        }
    }
    let opened_cache =
        if test_cache.is_none() && !no_cache && (args[0] == "build" || manifest.is_some()) {
            let explain_mode = if !explain {
                cache::ExplainMode::Off
            } else if diagnostic_format == diagnostics::Format::Json {
                cache::ExplainMode::Stdout
            } else {
                cache::ExplainMode::Stderr
            };
            Some(cache::Cache::open(&cache_directory, explain_mode)?)
        } else {
            None
        };
    let cache = test_cache.or(opened_cache.as_ref());
    let load_phase = metrics::phase("load");
    let mut prepared = None;
    let mut component_preparation = None;
    let mut plain_project = None;
    let mut selected_project = None;
    let mut freestanding_graph = None;
    let mut native_sources = Vec::new();
    let mut cpp_sources = Vec::new();
    let mut native_assets = Vec::new();
    if let Some(manifest) = &manifest {
        let mut graph = packages::Graph::load(source_path, &package_cache, false, locked)?;
        for package in graph.packages.values() {
            if output.canonicalize().ok().is_some_and(|path| {
                Some(path) == package.directory.join("package.toml").canonicalize().ok()
            }) {
                return Err("output must differ from package manifests".into());
            }
        }
        if output.canonicalize().ok().is_some_and(|path| {
            Some(path)
                == source_path
                    .with_file_name("package.lock")
                    .canonicalize()
                    .ok()
        }) {
            return Err("output must differ from the package lockfile".into());
        }
        if test_module.is_some() && (test_names.is_empty() || kind.is_some()) {
            return Err("--test-module requires --test-name and cannot combine with --kind".into());
        }
        let selected = if test_module.is_none() || target.is_some() {
            Some(manifest.target(target.as_deref())?)
        } else {
            None
        };
        if selected.is_some_and(|selected| kind.is_some_and(|kind| kind != selected.kind)) {
            return Err("--kind conflicts with the selected manifest target".into());
        }
        if let Some(selected) = selected {
            if platform.is_some_and(|platform| platform != selected.effective_platform()) {
                return Err("--platform conflicts with the selected manifest target".into());
            }
            comptime.select_target(selected, explicit_pointer_bits, explicit_atomics)?;
            if direct_wasm {
                crate::codegen::direct_wasm::check_target(
                    selected.effective_platform(),
                    selected.kind,
                )?;
            }
            component_preparation = wit_bindings::prepare(&mut graph, selected)?;
            comptime.wit_identity = component_preparation.as_ref().map(|p| p.identity.clone());
        } else {
            comptime.apply_platform(
                config::Platform::Host,
                explicit_pointer_bits,
                explicit_atomics,
            )?;
        }
        if mode == cache::BuildMode::CachedOnly
            && graph
                .packages
                .values()
                .any(|package| !package.manifest.build_steps.is_empty())
        {
            return Err("cached test harness requires build steps".into());
        }
        build_steps::prepare(&mut graph, cache.unwrap())?;
        let selected_platform = selected.map_or(
            config::Platform::Host,
            crate::workspace::config::Target::effective_platform,
        );
        let package_target = comptime
            .effective_native_target()
            .and_then(config::native_package_target);
        if !selected_platform.is_freestanding_wasm() {
            native_sources = graph.native_sources(selected_platform, package_target)?;
        }
        if selected_platform == config::Platform::Host {
            cpp_sources = graph.cpp_sources()?;
            if let Some(target) = cross
                && !cpp_sources.is_empty()
            {
                return Err(format!(
                    "package C++ sources are unsupported for cross native target {target}"
                )
                .into());
            }
            if args[0] == "build" {
                native_assets = graph.native_assets(package_target)?;
            }
        }
        if mode == cache::BuildMode::CachedOnly && !native_assets.is_empty() {
            // A reference from an unselected case can pull a library member
            // with startup effects into the full image.
            return Err("cached test harness links native assets".into());
        }
        let input = match &test_module {
            Some(module) => project::Input::TestModule(&graph, module),
            None => project::Input::Target(&graph, &selected.unwrap().root_module),
        };
        let project = cache.unwrap().project(
            input,
            comptime.clone(),
            selected.map_or(config::ArtifactKind::Executable, |selected| selected.kind),
            single_test,
            harness_tests,
            mode,
        )?;
        if let Some(names) = selection {
            selected_project = Some(project.project_for_test_selection(input, names)?);
        }
        prepared = Some(project);
        if let Some(target) =
            selected.filter(|target| target.effective_platform().is_freestanding_wasm())
        {
            // Protect declared sources even when this target omits their native
            // packages. Only an existing output can alias an existing source.
            if let Ok(destination) = output.canonicalize() {
                for package in graph.packages.values() {
                    if package
                        .manifest
                        .target_c_sources(selected_platform)
                        .any(|source| {
                            package.directory.join(source).canonicalize().as_ref().ok()
                                == Some(&destination)
                        })
                    {
                        return Err("output must differ from native source files".into());
                    }
                }
            }
            freestanding_graph = Some((graph, target));
        }
    } else {
        if test_module.is_some() {
            return Err("--test-module requires a TOML manifest".into());
        }
        if locked {
            return Err("--locked requires a TOML manifest".into());
        }
        if target.is_some() {
            return Err("--target requires a TOML manifest".into());
        }
        let resolved_kind = kind.unwrap_or_default();
        if resolved_kind == config::ArtifactKind::Component
            || platform == Some(config::Platform::Wasm32Wasip3)
        {
            return Err("WASI components require a manifest target with a pinned WIT world".into());
        }
        let selected_platform = platform.unwrap_or_default();
        if selected_platform.is_freestanding_wasm()
            && resolved_kind == config::ArtifactKind::StaticLibrary
        {
            return Err(
                "freestanding wasm targets must use kind = 'executable' or 'shared-library'".into(),
            );
        }
        comptime.apply_platform(selected_platform, explicit_pointer_bits, explicit_atomics)?;
        if let Some(cache) = cache {
            prepared = Some(cache.project(
                project::Input::Source(source_path),
                comptime.clone(),
                resolved_kind,
                single_test,
                harness_tests,
                mode,
            )?);
        } else {
            let mut project = project::Project::load_input(
                project::Input::Source(source_path),
                comptime,
                None,
                None,
            )?;
            project.kind = resolved_kind;
            plain_project = Some(project);
        }
    }
    drop(load_phase);
    if test_harness {
        if let Some(prepared) = &mut prepared {
            prepared.select_test_harness(&test_names)?;
        } else if let Some(project) = &mut plain_project {
            project.select_test_harness(&test_names)?;
        }
    } else if let Some(name) = single_test {
        if let Some(prepared) = &mut prepared {
            prepared.select_test(name)?;
        } else if let Some(project) = &mut plain_project {
            project.select_test(name)?;
        }
    }
    let project = prepared
        .as_ref()
        .map(|prepared| &prepared.project)
        .or(plain_project.as_ref())
        .unwrap();
    metrics::count("source_files", project.sources.len() as u64);
    if direct_wasm {
        crate::codegen::direct_wasm::check_target(project.settings.platform, project.kind)?;
        if !native_assets.is_empty() || !link_inputs.is_empty() {
            return Err(
                "direct-wasm does not support native assets or explicit link inputs".into(),
            );
        }
    }
    if args[0] == "emit-c" && !link_inputs.is_empty() {
        return Err("--link-input is only supported by build".into());
    }
    let windows_dll_build = args[0] == "build"
        && cfg!(windows)
        && cross.is_none()
        && project.settings.platform == config::Platform::Host
        && project.kind == config::ArtifactKind::SharedLibrary;
    if windows_dll_build
        && output
            .extension()
            .is_none_or(|extension| extension != "dll")
    {
        return Err(
            "Windows shared-library output must use .dll (its import library uses .lib)".into(),
        );
    }
    let mut destinations = vec![output.to_owned()];
    if windows_dll_build {
        destinations.push(output.with_extension("lib"));
    }
    let canonical_destinations: Vec<PathBuf> = destinations
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    for input in link_inputs.iter().chain(&native_assets) {
        if !input.is_file() {
            return Err("link inputs must be files".into());
        }
        let canonical_input = input
            .canonicalize()
            .map_err(|error| format!("link input: {error}"))?;
        if canonical_destinations.contains(&canonical_input) {
            return Err("output must differ from every link input".into());
        }
    }
    for source in &project.sources {
        if source.path.canonicalize().ok().is_some_and(|source_path| {
            destinations
                .iter()
                .any(|path| path.canonicalize().ok().as_ref() == Some(&source_path))
        }) {
            return Err("output must differ from the source file".into());
        }
    }
    for source in &native_sources {
        if destinations
            .iter()
            .any(|path| path.canonicalize().ok() == source.path.canonicalize().ok())
        {
            return Err("output must differ from native source files".into());
        }
    }
    if let Some(cache) = cache {
        cache.reset_summary();
    }
    let check_phase = metrics::phase("check");
    let program = if let Some(cache) = cache {
        cache.checked(prepared.as_mut().unwrap(), mode)?
    } else {
        check::check(plain_project.as_ref().unwrap())?
    };
    drop(check_phase);
    let project = prepared
        .as_ref()
        .map(|prepared| &prepared.project)
        .or(plain_project.as_ref())
        .unwrap();
    if direct_wasm {
        use crate::codegen::direct_wasm::{LoweredProgram, OutputKind};

        let _phase = metrics::phase("emit_direct_wasm");
        let platform = project.settings.platform;
        let kind = if emit_object {
            OutputKind::Object
        } else {
            OutputKind::Module
        };
        let lowered = LoweredProgram::for_target(&program, platform, profile.runtime_checks, kind)?;
        if let Some((graph, target)) = &freestanding_graph {
            native_sources =
                graph.freestanding_native_sources(target, project, lowered.import_files())?;
        }
        if emit_object && !native_sources.is_empty() {
            return Err("--emit-object does not support native sources (wasi-sources)".into());
        }
        let bytes = if emit_object {
            lowered.emit_object(false)?.bytes
        } else if !native_sources.is_empty() {
            // Relocatable output uses Wasm atomics. Confirm package selection
            // against that lowering if its imports differ.
            let object = LoweredProgram::for_target(
                &program,
                platform,
                profile.runtime_checks,
                OutputKind::Object,
            )?;
            if let Some((graph, target)) = &freestanding_graph
                && !lowered.import_files().eq(object.import_files())
            {
                native_sources =
                    graph.freestanding_native_sources(target, project, object.import_files())?;
            }
            wasm_backend::build_direct_mixed(
                object,
                platform,
                &native_sources,
                output,
                &profile,
                cache.expect("manifest sources have a build cache"),
            )?;
            return Ok(());
        } else {
            lowered.emit_module()?
        };
        if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        cache::publish(output, &bytes)?;
        return Ok(());
    }
    if let Some((graph, target)) = freestanding_graph {
        native_sources = graph.freestanding_native_sources(
            target,
            project,
            c::freestanding_import_files(&program),
        )?;
    }
    let adapters = component_preparation
        .as_ref()
        .map(|preparation| preparation.export_adapters(&program, project))
        .transpose()?
        .flatten();
    let emit_phase = metrics::phase("emit_c");
    let generated = c::emit(
        &program,
        project,
        &profile,
        args[0] == "build",
        (args[0] == "build").then_some(cache).flatten(),
    )?;
    metrics::count("c_units", generated.len() as u64);
    metrics::count(
        "specialization_units",
        generated.iter().filter(|unit| unit.specialization).count() as u64,
    );
    drop(emit_phase);
    if args[0] == "emit-c" {
        if manifest.is_none() && source_path.is_file() && generated.len() == 1 {
            return std::fs::write(output, &generated[0].code)
                .map_err(|error| error.to_string().into());
        }
        std::fs::create_dir(output).map_err(|e| format!("create C output directory: {e}"))?;
        for unit in &generated {
            std::fs::write(
                output.join(format!("{}.c", project::symbol(&unit.identity))),
                &unit.code,
            )
            .map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if no_cache {
        return build_without_cache(&generated, output, &profile, project, &link_inputs);
    }
    let regenerate = |identity: &str| {
        c::emit(&program, project, &profile, true, None)
            .map_err(|error| format!("{error:?}"))?
            .into_iter()
            .find(|unit| unit.identity == identity)
            .map(|unit| unit.code)
            .ok_or_else(|| format!("missing checked C unit {identity}"))
    };
    let cache = cache.unwrap();
    if project.kind == config::ArtifactKind::Component {
        if !native_assets.is_empty() || !link_inputs.is_empty() {
            return Err("WASI components cannot link host libraries or --link-input files; use wasi-sources for target C shims".into());
        }
        wasm_backend::build(
            &wasm_backend::Sources {
                generated: &generated,
                native: &native_sources,
            },
            output,
            &profile,
            project.settings.world.as_deref().unwrap(),
            cache,
            &regenerate,
            component_preparation
                .as_ref()
                .and_then(|preparation| preparation.bindings())
                .map(|bindings| (bindings, adapters.as_deref())),
        )?;
        cache.explain_summary(output);
        return Ok(());
    }
    if project.settings.platform.is_freestanding_wasm() {
        if !native_assets.is_empty() || !link_inputs.is_empty() {
            return Err("freestanding WASM modules cannot link host libraries or --link-input files; use wasi-sources for target C shims".into());
        }
        wasm_backend::build_freestanding(
            &wasm_backend::Sources {
                generated: &generated,
                native: &native_sources,
            },
            output,
            &profile,
            project.settings.platform,
            cache,
            &regenerate,
        )?;
        cache.explain_summary(output);
        return Ok(());
    }
    let features = NativeBuildFeatures::from_units(&generated);
    if mode == cache::BuildMode::CachedOnly
        && (!project.cpp_bindings.is_empty() || !cpp_sources.is_empty())
    {
        return Err("cached test harness requires C++ compilation".into());
    }
    if let Some((selected, names)) = selected_project.as_ref().zip(selection) {
        if !profile.runtime_checks || profile.optimized || profile.lto.is_enabled() {
            return Err(
                "cached test harness requires checked code without native optimization".into(),
            );
        }
        let selected_program = check::check(selected)?;
        if !c::equivalent_test_selection(&program, harness_tests, &selected_program, names) {
            return Err(
                "cached harness does not prove equivalent execution for this selection".into(),
            );
        }
        let selected_units = c::emit(&selected_program, selected, &profile, true, None)?;
        if features != NativeBuildFeatures::from_units(&selected_units) {
            return Err("test selection changes the native compiler or linker flags".into());
        }
    }
    let NativeBuildFeatures {
        floating,
        threads,
        net,
        dl,
        aggressive_inlining,
    } = features;
    let toolchain = crate::toolchain::Toolchain::for_build(
        &profile,
        floating,
        threads,
        project.kind,
        Some(&cache.root),
        project
            .settings
            .native_target
            .as_ref()
            .map(comptime::config::NativeTarget::tuple),
    )?
    .with_net(net)
    .with_dl(dl);
    toolchain.validate_link_inputs(link_inputs.iter().chain(&native_assets))?;
    let mut native_snapshots = Vec::new();
    let native_work = if native_sources.is_empty() {
        None
    } else {
        let directory = cache.root.join(format!(
            "native-work-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos()
        ));
        std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
        Some(crate::Scratch(directory))
    };
    if let Some(work) = &native_work {
        let base_context = toolchain
            .context()?
            .map(|context| toolchain.native_source_context(context));
        let installed_apple_header = toolchain.installed_apple_header_filter();
        let native_objects = cache.root.join("native-objects");
        std::fs::create_dir_all(&native_objects).map_err(|error| error.to_string())?;
        let obj_ext = if cfg!(windows) { "obj" } else { "o" };
        let mut ordered = vec![None; native_sources.len()];
        let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
        for (index, source) in native_sources.iter().enumerate() {
            let debug_map = base_context
                .as_ref()
                .and_then(|base| toolchain.native_source_debug_map(source, base));
            groups
                .entry((source.c_options.as_ref(), debug_map))
                .or_default()
                .push((index, source));
        }
        for ((options, debug_map), sources) in groups {
            let toolchain = toolchain
                .clone()
                .with_c_options(options)
                .with_native_source_debug_map(debug_map.as_ref());
            let mut selected_closures = Vec::new();
            let external_context =
                options.and_then(|options| base_context.as_ref()?.for_c_options(options));
            let context = if options.is_some() {
                external_context.as_ref()
            } else {
                base_context.as_ref()
            };
            let compile_identity =
                context.map(crate::toolchain::ToolchainContext::compile_identity);
            let mut cached_meta = Vec::new();
            let mut cached_closures = Vec::new();
            let mut pending = Vec::new();
            for (index, source) in sources {
                let inputs = (
                    &source.file_hash,
                    &source.path_set_hash,
                    &profile.compile_key(),
                    project.kind,
                    floating,
                    threads,
                    net,
                    dl,
                );
                let physical_key = crate::fingerprint::bytes(
                    &serde_json::to_vec(&(
                        "zeo-native-source-v3",
                        options,
                        &source.path,
                        &source.file_hash,
                        &source.path_set_hash,
                        compile_identity,
                        &profile.compile_key(),
                        project.kind,
                        floating,
                        threads,
                        net,
                        dl,
                    ))
                    .map_err(|error| error.to_string())?,
                );
                let physical_key = if let Some(debug_map) = &debug_map {
                    crate::fingerprint::bytes(
                        &serde_json::to_vec(&("native-source-debug-map", physical_key, debug_map))
                            .map_err(|error| error.to_string())?,
                    )
                } else {
                    physical_key
                };
                let portable = (|| {
                    if (profile.debug_info && debug_map.is_none()) || profile.lto.is_enabled() {
                        return None;
                    }
                    let base = base_context.as_ref()?;
                    let root = crate::toolchain::NativeSourceRoot::new(
                        source.editable_root.as_deref()?,
                        base,
                    )?;
                    let relative_options = match options {
                        Some(options) => Some(root.relative_options(options)?),
                        None => None,
                    };
                    let key = crate::fingerprint::bytes(
                        &serde_json::to_vec(&(
                            "zeo-editable-native-source-v2",
                            &source.package_id,
                            root.relative(&source.path)?,
                            relative_options,
                            base.compile_identity(),
                            debug_map.as_ref().map(|map| &map.destination),
                            inputs,
                        ))
                        .ok()?,
                    );
                    Some((key, root))
                })();
                let entry = |key| {
                    NativeSourceCacheEntry::new(&native_objects, key, obj_ext, debug_map.is_some())
                };
                let physical = entry(physical_key);
                let mut candidates = Vec::new();
                if let Some(ctx) = context {
                    if let Some((key, current_root)) = &portable
                        && let Some(base) = &base_context
                        && let Some((object, record)) = entry(key.clone()).load()
                        && let Some(origin) = &record.root
                        && let Some(closure) =
                            record
                                .closure
                                .relocate_source(origin, current_root, base, ctx)
                        && closure.matches_source(&source.path, &source.file_hash)
                    {
                        candidates.push((object, true));
                        cached_closures.push(closure);
                    }
                    if let Some((object, record)) = physical.load()
                        && record.root.is_none()
                        && record
                            .closure
                            .matches_source(&source.path, &source.file_hash)
                    {
                        candidates.push((object, false));
                        cached_closures.push(record.closure);
                    }
                }
                let pending_source = (index, source, physical, portable);
                if candidates.is_empty() {
                    pending.push(pending_source);
                } else {
                    cached_meta.push((pending_source, candidates));
                }
            }
            if let Some(ctx) = context
                && !cached_closures.is_empty()
            {
                let mut validated = toolchain
                    .validate_closures(ctx, &cached_closures)?
                    .into_iter()
                    .zip(cached_closures);
                for (source, candidates) in cached_meta {
                    let mut hit = None;
                    for (object, portable_hit) in candidates {
                        let (valid, closure) = validated.next().unwrap();
                        if hit.is_none() && valid.is_some() {
                            hit = Some((object, closure, portable_hit));
                        }
                    }
                    if let Some((object, closure, portable_hit)) = hit {
                        crate::metrics::count("native_source_objects_reused", 1);
                        ordered[source.0] = Some(object);
                        if portable_hit || toolchain.uses_apple_link_cache(ctx) {
                            selected_closures.push(closure);
                        }
                    } else {
                        pending.push(source);
                    }
                }
            }
            if !pending.is_empty() {
                if mode == cache::BuildMode::CachedOnly {
                    return Err("cached test harness requires C compilation".into());
                }
                let compile_inputs: Vec<_> = pending
                    .iter()
                    .map(|(index, source, _, _)| {
                        (
                            source.path.clone(),
                            work.0.join(format!("native-{index}.{obj_ext}")),
                        )
                    })
                    .collect();
                let closures = toolchain.compile_native_many(&compile_inputs, context)?;
                let verified_closures = if let Some(ctx) = context {
                    let mut captured_indices = Vec::new();
                    let mut captured_closures = Vec::new();
                    for (index, closure) in closures.iter().enumerate() {
                        if let Some(closure) = closure {
                            captured_indices.push(index);
                            captured_closures.push(closure.clone());
                        }
                    }
                    let mut verified = vec![None; closures.len()];
                    if !captured_closures.is_empty() {
                        let outcomes = toolchain.validate_closures(ctx, &captured_closures)?;
                        if toolchain.uses_apple_link_cache(ctx) && !toolchain.validate_context(ctx)
                        {
                            return Err(
                                "C toolchain inputs changed during compilation; retry".into()
                            );
                        }
                        for (idx, outcome) in captured_indices.into_iter().zip(outcomes) {
                            if outcome.is_none() {
                                return Err(
                                    "C compiler dependencies changed during compilation; retry"
                                        .into(),
                                );
                            }
                            verified[idx].clone_from(&closures[idx]);
                        }
                    }
                    verified
                } else {
                    vec![None; closures.len()]
                };
                for (((index, source, physical, portable), (_, object)), closure) in pending
                    .into_iter()
                    .zip(compile_inputs)
                    .zip(verified_closures)
                {
                    crate::metrics::count("native_source_objects_compiled", 1);
                    if let Some(closure) = closure {
                        if !closure.matches_source(&source.path, &source.file_hash) {
                            return Err("C source changed during the build; retry".into());
                        }
                        let destination = portable.and_then(|(key, root)| {
                            let (base, ctx) = base_context.as_ref().zip(context)?;
                            let portable_closure = closure.portable_source(
                                &root,
                                base,
                                ctx,
                                &installed_apple_header,
                            )?;
                            Some((key, root, portable_closure))
                        });
                        let (entry, root, portable_closure) = match destination {
                            Some((key, root, portable_closure)) => (
                                NativeSourceCacheEntry::new(
                                    &native_objects,
                                    key,
                                    obj_ext,
                                    debug_map.is_some(),
                                ),
                                Some(root),
                                Some(portable_closure),
                            ),
                            None => (physical, None, None),
                        };
                        if root.is_some()
                            || context.is_some_and(|ctx| toolchain.uses_apple_link_cache(ctx))
                        {
                            selected_closures.push(closure.clone());
                        }
                        let bytes = std::fs::read(&object).map_err(|error| error.to_string())?;
                        let object_digest = crate::fingerprint::bytes(&bytes);
                        let stable = entry.object_path(&object_digest);
                        if !entry.content_addressed
                            || crate::fingerprint::file(&stable).ok().as_ref()
                                != Some(&object_digest)
                        {
                            crate::cache::publish(&stable, &bytes)?;
                        }
                        let record = NativeSourceRecord {
                            key: entry.key,
                            object_digest,
                            closure: portable_closure.unwrap_or(closure),
                            root,
                        };
                        crate::cache::publish(
                            &entry.metadata,
                            &serde_json::to_vec(&record).map_err(|error| error.to_string())?,
                        )?;
                        ordered[index] = Some(stable);
                    } else {
                        ordered[index] = Some(object);
                    }
                }
            }
            if let Some(context) = context
                && !selected_closures.is_empty()
            {
                native_snapshots.push((toolchain, context.clone(), selected_closures));
            }
        }
        for stable in ordered {
            link_inputs.push(stable.unwrap());
        }
    }
    let cpp_work = if project.cpp_bindings.is_empty() && cpp_sources.is_empty() {
        None
    } else {
        let directory = cache.root.join(format!(
            "cpp-work-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos()
        ));
        std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
        Some(crate::Scratch(directory))
    };
    if let Some(work) = &cpp_work {
        let compiler_identity = crate::cpp_import::compiler_identity()?;
        let adapter_groups = crate::cpp_import::group_adapters(&project.cpp_bindings)?;
        let mut ordered_adapters = vec![None; adapter_groups.len()];
        let mut dirty_adapters = Vec::new();
        for (index, group) in adapter_groups.iter().enumerate() {
            let adapter = crate::cpp_import::adapter_unit(&group.bindings)?;
            let key = crate::fingerprint::bytes(
                &serde_json::to_vec(&(
                    &adapter,
                    &group.import_digests,
                    &group.key.standard,
                    &group.key.include_dirs,
                    &group.key.defines,
                    profile.optimized,
                    &compiler_identity,
                ))
                .map_err(|error| error.to_string())?,
            );
            let stable = cache.root.join("cpp-objects").join(format!("{key}.obj"));
            let record = cache.root.join("cpp-objects").join(format!("{key}.json"));
            let reusable = std::fs::read(&record)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<String>(&bytes).ok())
                .is_some_and(|digest| {
                    crate::fingerprint::file(&stable).ok().as_deref() == Some(digest.as_str())
                });
            if reusable {
                crate::metrics::count("cpp_adapter_objects_reused", 1);
                ordered_adapters[index] = Some(stable);
                continue;
            }
            let source = work.0.join(format!("adapter-{index}.cpp"));
            let object = work.0.join(format!("adapter-{index}.obj"));
            std::fs::write(&source, adapter).map_err(|error| error.to_string())?;
            dirty_adapters.push((index, source, object, stable, record, group));
        }
        if !dirty_adapters.is_empty() {
            zeo_build::parallel::try_map(&dirty_adapters, 8, |_, (_, src, obj, _, _, group)| {
                crate::cpp_import::compile_adapter_group(src, obj, group, profile.optimized)
            })?;
            for (index, _, object, stable, record, _) in dirty_adapters {
                let bytes = std::fs::read(&object).map_err(|error| error.to_string())?;
                crate::cache::publish(&stable, &bytes)?;
                crate::cache::publish(
                    &record,
                    &serde_json::to_vec(&crate::fingerprint::bytes(&bytes))
                        .map_err(|error| error.to_string())?,
                )?;
                crate::metrics::count("cpp_adapter_objects_compiled", 1);
                ordered_adapters[index] = Some(stable);
            }
        }
        for stable in ordered_adapters {
            link_inputs.push(stable.unwrap());
        }

        let mut ordered_sources = vec![None; cpp_sources.len()];
        let mut dirty_sources = Vec::new();
        for (index, source) in cpp_sources.iter().enumerate() {
            let key = crate::fingerprint::bytes(
                &serde_json::to_vec(&(
                    &source.path,
                    crate::fingerprint::file(&source.path)?,
                    &source.standard,
                    &source.include_dirs,
                    &source.defines,
                    profile.optimized,
                    &compiler_identity,
                ))
                .map_err(|error| error.to_string())?,
            );
            let stable = cache
                .root
                .join("cpp-source-objects")
                .join(format!("{key}.obj"));
            let record = cache
                .root
                .join("cpp-source-objects")
                .join(format!("{key}.json"));
            let reusable = std::fs::read(&record)
                .ok()
                .and_then(|bytes| {
                    serde_json::from_slice::<(String, Vec<(std::path::PathBuf, String)>)>(&bytes)
                        .ok()
                })
                .is_some_and(|(digest, dependencies)| {
                    crate::fingerprint::file(&stable).ok().as_deref() == Some(digest.as_str())
                        && !dependencies.is_empty()
                        && dependencies.iter().all(|(path, digest)| {
                            crate::fingerprint::file(path).ok().as_deref() == Some(digest.as_str())
                        })
                });
            if reusable {
                crate::metrics::count("cpp_source_objects_reused", 1);
                ordered_sources[index] = Some(stable);
                continue;
            }
            let object = work.0.join(format!("source-{index}.obj"));
            dirty_sources.push((index, source, object, stable, record));
        }
        if !dirty_sources.is_empty() {
            let compiled_deps =
                zeo_build::parallel::try_map(&dirty_sources, 8, |_, (_, source, object, _, _)| {
                    crate::cpp_import::compile_source(
                        &source.path,
                        object,
                        &source.standard,
                        &source.include_dirs,
                        &source.defines,
                        profile.optimized,
                    )
                })?;
            for ((index, source, object, stable, record), mut dependencies) in
                dirty_sources.into_iter().zip(compiled_deps)
            {
                dependencies.push(source.path.clone());
                let dependencies = dependencies
                    .iter()
                    .map(|path| Ok((path.clone(), crate::fingerprint::file(path)?)))
                    .collect::<Result<Vec<_>, String>>()?;
                let bytes = std::fs::read(&object).map_err(|error| error.to_string())?;
                crate::cache::publish(&stable, &bytes)?;
                crate::cache::publish(
                    &record,
                    &serde_json::to_vec(&(crate::fingerprint::bytes(&bytes), dependencies))
                        .map_err(|error| error.to_string())?,
                )?;
                crate::metrics::count("cpp_source_objects_compiled", 1);
                ordered_sources[index] = Some(stable);
            }
        }
        for stable in ordered_sources {
            link_inputs.push(stable.unwrap());
        }
    }
    link_inputs.extend(native_assets);
    let toolchain = toolchain
        .with_cpp_linker(!project.cpp_bindings.is_empty() || !cpp_sources.is_empty())
        .with_aggressive_inlining(aggressive_inlining);
    cache
        .build(
            &generated,
            output,
            &profile,
            project.kind,
            &link_inputs,
            &toolchain,
            &regenerate,
            mode,
            &|captured, reused| {
                if native_snapshots.is_empty() {
                    return Ok(());
                }
                if !crate::toolchain::Toolchain::consistent_compile_snapshot(
                    captured
                        .iter()
                        .chain(reused)
                        .chain(native_snapshots.iter().flat_map(|(_, _, files)| files)),
                ) {
                    return Err("C compiler dependencies changed during the build; retry".into());
                }
                for (toolchain, context, closures) in &native_snapshots {
                    if toolchain
                        .validate_closures(context, closures)?
                        .iter()
                        .any(Option::is_none)
                        || !toolchain.validate_context(context)
                    {
                        return Err(
                            "C compiler dependencies changed during the build; retry".into()
                        );
                    }
                }
                Ok(())
            },
        )
        .map_err(|error| c_link_failure(project, error))?;
    cache.explain_summary(output);
    Ok(())
}

fn c_link_failure(project: &project::Project, error: String) -> diagnostics::Failure {
    let darwin = error.contains(DARWIN_UNDEFINED_SYMBOLS);
    if !darwin
        && ![
            "LNK2019",
            "LNK2001",
            "undefined reference",
            "undefined symbol",
        ]
        .iter()
        .any(|marker| error.contains(marker))
    {
        return error.into();
    }
    let missing_symbol = |name: &str| {
        if darwin {
            error
                .lines()
                .filter_map(darwin_undefined_symbol)
                .any(|symbol| symbol == name)
        } else {
            error.contains(name)
        }
    };
    for source in &project.sources {
        if let Some(function) = source.unit.functions.iter().find(|function| {
            function.boundary == Some(crate::syntax::Boundary::Import)
                && source.editable
                && missing_symbol(function.link_name.as_deref().unwrap_or(&function.name.text))
        }) {
            return source.diagnostic(
                diagnostics::Diagnostic::new(
                    function.name.offset,
                    format!("unresolved C symbol '{}'", function.name.text),
                )
                .code("E0205")
                .note(error)
                .note("zeo check does not link; compare this declaration with the C header and native-sources/link inputs"),
            );
        }
        if let Some(selection) = source
            .unit
            .c_imports
            .iter()
            .flat_map(|import| &import.selections)
            .find(|selection| missing_symbol(&selection.name.text))
        {
            return source.diagnostic(
                diagnostics::Diagnostic::new(
                    selection.name.offset,
                    format!("unresolved C symbol '{}'", selection.name.text),
                )
                .code("E0205")
                .note(error)
                .note("zeo check does not link; include the C implementation in native-sources or link inputs"),
            );
        }
    }
    error.into()
}

fn build_without_cache(
    generated: &[c::Unit],
    output: &Path,
    profile: &config::Profile,
    project: &project::Project,
    extra_link_inputs: &[PathBuf],
) -> Result<(), diagnostics::Failure> {
    static NEXT_SCRATCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    if project.kind == config::ArtifactKind::Component
        || project.settings.platform.is_freestanding_wasm()
    {
        return Err("--no-cache is only supported for host native builds".into());
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = std::path::absolute(parent).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let seq = NEXT_SCRATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let scratch_dir = parent.join(format!(".zeo-nocache-{}-{nanos}-{seq}", std::process::id()));
    std::fs::create_dir(&scratch_dir).map_err(|error| error.to_string())?;
    let scratch = crate::Scratch(scratch_dir);

    let floating = generated.iter().any(|unit| unit.floating);
    let threads = generated.iter().any(|unit| unit.threads);
    let net = generated.iter().any(|unit| unit.net);
    let dl = generated.iter().any(|unit| unit.dl);
    let cpp_linker = !project.cpp_bindings.is_empty();
    let toolchain = crate::toolchain::Toolchain::for_build(
        profile,
        floating,
        threads,
        project.kind,
        None,
        project
            .settings
            .native_target
            .as_ref()
            .map(comptime::config::NativeTarget::tuple),
    )?
    .with_cpp_linker(cpp_linker)
    .with_net(net)
    .with_dl(dl)
    .with_aggressive_inlining(
        generated
            .iter()
            .any(|unit| unit.specialization || unit.threads),
    );
    toolchain.validate_link_inputs(extra_link_inputs)?;

    let obj_ext = if cfg!(windows) { "obj" } else { "o" };
    let mut compile_inputs = Vec::with_capacity(generated.len());
    let mut compiled_objects = Vec::with_capacity(generated.len());
    for (index, unit) in generated.iter().enumerate() {
        let c_path = scratch.0.join(format!("u{index}.c"));
        let obj_path = scratch.0.join(format!("u{index}.{obj_ext}"));
        std::fs::write(&c_path, &unit.code).map_err(|error| error.to_string())?;
        compile_inputs.push((c_path, obj_path.clone()));
        compiled_objects.push(obj_path);
    }
    toolchain.compile_many(&compile_inputs, None)?;

    let mut all_objects = compiled_objects;
    let adapter_groups = crate::cpp_import::group_adapters(&project.cpp_bindings)?;
    let mut nocache_adapters = Vec::with_capacity(adapter_groups.len());
    for (index, group) in adapter_groups.iter().enumerate() {
        let adapter = crate::cpp_import::adapter_unit(&group.bindings)?;
        let source = scratch.0.join(format!("adapter-{index}.cpp"));
        let object = scratch.0.join(format!("adapter-{index}.{obj_ext}"));
        std::fs::write(&source, adapter).map_err(|error| error.to_string())?;
        nocache_adapters.push((source, object, group));
    }
    if !nocache_adapters.is_empty() {
        zeo_build::parallel::try_map(&nocache_adapters, 8, |_, (src, obj, group)| {
            crate::cpp_import::compile_adapter_group(src, obj, group, profile.optimized)
        })?;
        for (_, object, _) in nocache_adapters {
            crate::metrics::count("cpp_adapter_objects_compiled", 1);
            all_objects.push(object);
        }
    }
    all_objects.extend_from_slice(extra_link_inputs);

    let file_name = output.file_name().ok_or("output requires a file name")?;
    let staged_output = scratch.0.join(file_name);
    let debug_pdb = scratch.0.join("program.pdb");
    toolchain
        .link(&all_objects, &staged_output, &debug_pdb, None)
        .map_err(|error| c_link_failure(project, error))?;

    std::fs::copy(&staged_output, output).map_err(|error| error.to_string())?;
    if toolchain.import_library() {
        let staged_lib = staged_output.with_extension("lib");
        if staged_lib.is_file() {
            std::fs::copy(&staged_lib, output.with_extension("lib"))
                .map_err(|error| error.to_string())?;
        }
    }
    if toolchain.separate_debug() && debug_pdb.is_file() {
        std::fs::copy(&debug_pdb, output.with_extension("pdb"))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct NativeSourceRecord {
    key: String,
    object_digest: String,
    closure: crate::toolchain::DependencyClosure,
    root: Option<crate::toolchain::NativeSourceRoot>,
}

struct NativeSourceCacheEntry {
    key: String,
    object: std::path::PathBuf,
    metadata: std::path::PathBuf,
    content_addressed: bool,
}

impl NativeSourceCacheEntry {
    fn new(directory: &Path, key: String, extension: &str, content_addressed: bool) -> Self {
        Self {
            object: directory.join(format!("{key}.{extension}")),
            metadata: directory.join(format!("{key}.json")),
            key,
            content_addressed,
        }
    }

    fn object_path(&self, digest: &str) -> std::path::PathBuf {
        if self.content_addressed {
            // Mach-O debug maps reference the object path and modification
            // time. Preserve the object belonging to each linked image.
            let id = crate::fingerprint::bytes(digest.as_bytes());
            let extension = self.object.extension().unwrap().to_string_lossy();
            self.object
                .with_file_name(format!("{}-{id}.{extension}", self.key))
        } else {
            self.object.clone()
        }
    }

    fn load(&self) -> Option<(std::path::PathBuf, NativeSourceRecord)> {
        let bytes = std::fs::read(&self.metadata).ok()?;
        let record = serde_json::from_slice::<NativeSourceRecord>(&bytes).ok()?;
        let object = self.object_path(&record.object_digest);
        (record.key == self.key
            && crate::fingerprint::file(&object).ok().as_ref() == Some(&record.object_digest))
        .then_some((object, record))
    }
}

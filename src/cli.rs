use crate::{
    build_steps, c, cache, check, component_inspect, comptime, config, diagnostics, formatter,
    init, metrics, package_fetch, packages, project, run_command, source_tools, test_runner,
    toolchain_env, wasm_backend, wasm_toolchain, wit_bindings,
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(crate) fn main() {
    metrics::start(std::env::args_os().any(|arg| arg == "--timings"));
    let result = run();
    metrics::finish(result.is_ok());
    if let Err(failure) = result {
        if json_diagnostics() {
            eprintln!(
                "{}",
                serde_json::to_string(&failure).expect("diagnostic serialization")
            );
        } else {
            eprintln!("{}", failure.render());
        }
        std::process::exit(1);
    }
}

fn json_diagnostics() -> bool {
    std::env::args_os()
        .rev()
        .find(|arg| arg == "--diagnostic-format=json" || arg == "--diagnostic-format=human")
        .is_some_and(|arg| arg == "--diagnostic-format=json")
}

const TOP_HELP: &str = "Zeo compiler

Usage: zeo COMMAND [OPTIONS]

Commands:
  init DIRECTORY       Create a standalone package in a new or empty directory
  check [SOURCE]       Typecheck source or package targets without native compilation
  lint [SOURCE]        Check source and report style warnings
  fmt [SOURCE]          Normalize Zeo source whitespace
  test [MANIFEST]       Build and run named test declarations and targets
  run [SOURCE]          Build and run an executable or WASI component
  serve [MANIFEST]      Build and serve a WASI HTTP service component
  env powershell        Print a current-shell x64 MSVC setup command
  setup wasm            Install pinned WASI component tools once
  doctor wasm           Verify installed WASI component tools
  component inspect     Show a built component's WIT imports, exports, and identity
  build [SOURCE]       Check, compile, and link a source or manifest target
  emit-c SOURCE -o OUT  Check and emit generated C without native compilation
  lock MANIFEST         Resolve a package dependency lockfile
  fetch [MANIFEST]      Install source archives and write package.lock

Use 'zeo COMMAND --help' for command options. 'zeo --version' prints the compiler version; 'zeo --build-info' identifies the binary and manifest parser.";

fn command_help(command: &str) -> &'static str {
    match command {
        "init" => {
            "zeo init [DIRECTORY] [--template wasi-command|wasi-http-command]\n\nCreate package.toml with compatible pinned previews, an app module, .gitignore, and a project README. The wasi-command template selects the WASI 0.3 CLI world. The wasi-http-command template adds an outbound HTTP client with a Zeo-only entry point. Run zeo fetch in the new project to install dependencies and write package.lock. The destination must be new or empty. Without DIRECTORY, use the current directory."
        }
        "check" => {
            "zeo check [SOURCE_OR_MANIFEST] [--target NAME] [--package-cache DIR] [--locked] [--diagnostic-format=json]\n\nTypecheck without invoking the native C compiler or writing an executable. Without a source, use package.toml in the current directory. A manifest checks all targets unless --target selects one."
        }
        "lint" => {
            "zeo lint [SOURCE_OR_MANIFEST] [--target NAME] [--package-cache DIR] [--locked] [--deny-warnings] [--diagnostic-format=json]\n\nTypecheck and report trailing whitespace (W0001) and indentation tabs (W0002). Without a source, use package.toml in the current directory. Warnings normally leave exit status zero; --deny-warnings makes them fail CI."
        }
        "fmt" => {
            "zeo fmt [SOURCE_OR_MANIFEST] [--check]\n\nFormat all .zeo files under the manifest source root, a source directory, or one source file. With no path, use package.toml in the current directory. --check lists files that would change and exits nonzero without writing."
        }
        "test" => {
            "zeo test [MANIFEST] [--target NAME] [--filter TEXT] [--list] [--profile debug|iteration|shipping] [--locked] [--package-cache DIR] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all]\n\nDiscover named unit tests and executable or WASI command integration targets declared with integration-test = true (legacy test_* names also work). Each declaration runs in a separate process or Wasmtime guest. Named tests can propagate Result<void, i32> failures with try; deferred cleanup runs and the failing try site is reported. Legacy targets with a main function also run. If the default package has no tests, a sibling tests/package.toml is used when present. --filter selects names containing TEXT; --list prints discovered tests without building. Builds run with runtime checks on by default and failed builds never launch old executables. WASI tests require the wasi:cli/command@0.3.0 or @0.3.1 world and have no host directory, environment, or network access unless granted explicitly."
        }
        "run" => {
            "zeo run [SOURCE_OR_MANIFEST|COMPONENT.wasm] [--target NAME] [--profile debug|iteration|shipping] [--runtime-checks on|off] [--cache-dir DIR] [--locked] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all] [-- PROGRAM_ARGS...]\n\nBuild and run one executable or WASI component, preserving its exit status and output. In a package, the sole non-test runnable target is selected automatically. Output defaults to build/TARGET (or .exe/.wasm), and the profile defaults to iteration. A failed build never launches stale output. WASI components run with pinned Wasmtime and receive no directory, environment, or network grants by default. --allow-dir maps HOST to /BASENAME unless ::/GUEST is given. The current host supports full network inheritance with --allow-net all; address-scoped grants require another host. A prebuilt .wasm accepts run-time grants and program arguments only."
        }
        "serve" => {
            "zeo serve [MANIFEST|COMPONENT.wasm] [--target NAME] [--addr IP:PORT] [--shutdown-addr IP:PORT] [--profile debug|iteration|shipping] [--locked] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all]\n\nBuild a wasi:http/service@0.3.0 or @0.3.1 target and serve it with the pinned Wasmtime host. The default address is 127.0.0.1:8080. --shutdown-addr provides a graceful local stop socket. Host directory, environment, and outbound network access require explicit grants."
        }
        "env" => {
            "zeo env powershell\n\nPrint a PowerShell command that loads the installed x64 MSVC toolchain into the current shell. Run it once with: Invoke-Expression (& zeo env powershell)"
        }
        "setup" => {
            "zeo setup wasm [--sdk-dir DIR --runtime FILE --validator FILE --bindgen FILE]\n\nDownload and verify pinned WASI SDK, Wasmtime, wasm-tools, and wit-bindgen releases into a shared cache. Run once; builds stay offline. Specify all four paths to record an explicit system installation instead. Set ZEO_WASM_TOOLCHAIN_DIR to choose a cache directory."
        }
        "doctor" => {
            "zeo doctor wasm\n\nVerify the installed WASI toolchain receipt, tool versions, hashes, and wasm32-wasip3 sysroot without network access."
        }
        "component" => {
            "zeo component inspect [COMPONENT.wasm|MANIFEST] [--target NAME] [--world WIT_WORLD]\n\nValidate an existing component and show its SHA-256 identity, selected world, required host imports, and exports. With a manifest, inspect its default build artifact and check the selected target's WIT world and WASI package backends. Run `zeo build` first."
        }
        "build" => {
            "zeo build [SOURCE_OR_MANIFEST] [-o OUTPUT] [OPTIONS]\n\nWithout a source, use package.toml in the current directory. Select the sole ordinary target, or the sole executable when the package also has library targets. The default output is build/TARGET (with the platform suffix), and the default profile is iteration. Use --target when multiple apps exist; --platform verifies the selected manifest platform. Generated C, native objects, link records, and reusable images live in .zeo-cache beside OUTPUT; --cache-dir overrides that location. --explain prints reuse and artifact details.\n\nOptions: --target NAME, --platform host|wasm32-wasip3, --profile debug|iteration|shipping, --runtime-checks on|off, --cache-dir DIR, --package-cache DIR, --locked, --kind KIND, --link-input FILE, --explain, --timings, --diagnostic-format=json.\n\nExample: zeo build"
        }
        "emit-c" => {
            "zeo emit-c SOURCE_OR_MANIFEST -o OUTPUT [OPTIONS]\n\nCheck source and write C without invoking a native C compiler. Directory modules and manifest targets write a new C output directory. Options include --target NAME, --profile NAME, --runtime-checks on|off, --package-cache DIR, and --diagnostic-format=json."
        }
        "lock" => {
            "zeo lock MANIFEST [--package-cache DIR]\n\nResolve installed source dependencies and write package.lock. Resolution is offline; published sources must already be in the package cache."
        }
        "fetch" => {
            "zeo fetch [MANIFEST] [--package-cache DIR] [--registry-url URL] [--github-repo OWNER/REPO]\n\nWithout a manifest, use package.toml in the current directory. Fetch missing published source archives into the package cache and refresh package.lock after dependency edits. Existing locked published content is still verified. The first-party zeo registry uses zeo-stdlib GitHub Releases. For private releases, install GitHub CLI and run gh auth login; Zeo uses that credential on HTTP 404. --github-repo selects a first-party release repository; --registry-url selects an alternate HTTP(S) archive base."
        }
        _ => unreachable!("only supported commands have help"),
    }
}

fn build_args(args: &[OsString]) -> Result<Vec<OsString>, diagnostics::Failure> {
    let mut source = None;
    let mut output = None;
    let mut target = None;
    let mut kind = None;
    let mut profile_set = false;
    let mut options = Vec::new();
    let mut index = 1;
    while index < args.len() {
        let option = args[index].to_str();
        if option == Some("-o") {
            index += 1;
            output = Some(PathBuf::from(
                args.get(index).ok_or("-o requires an output path")?,
            ));
        } else if matches!(
            option,
            Some(
                "--target"
                    | "--profile"
                    | "--kind"
                    | "--link-input"
                    | "--package-cache"
                    | "--cache-dir"
                    | "--runtime-checks"
                    | "--test-name"
                    | "--test-module"
                    | "--target-pointer-bits"
                    | "--target-atomics"
                    | "--platform"
                    | "--comptime-steps"
                    | "--comptime-memory"
                    | "--comptime-ms"
                    | "--comptime-input"
            )
        ) {
            let flag = option.unwrap();
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| format!("{flag} requires a value"))?;
            match flag {
                "--target" => {
                    target = Some(value.to_str().ok_or("target must be UTF-8")?.to_owned())
                }
                "--profile" => profile_set = true,
                "--kind" => {
                    kind = Some(config::ArtifactKind::parse(
                        value.to_str().ok_or("artifact kind must be UTF-8")?,
                    )?)
                }
                _ => {}
            }
            options.push(args[index - 1].clone());
            options.push(value.clone());
        } else if args[index].to_string_lossy().starts_with('-') {
            options.push(args[index].clone());
        } else if source.is_none() {
            source = Some(PathBuf::from(&args[index]));
        } else {
            return Err(format!("extra source path: {}", args[index].to_string_lossy()).into());
        }
        index += 1;
    }
    let source = source.unwrap_or_else(|| PathBuf::from("package.toml"));
    let mut selected = None;
    if source
        .extension()
        .is_some_and(|extension| extension == "toml")
        && !options.iter().any(|option| option == "--test-module")
    {
        let manifest = config::Manifest::load(&source)?;
        let name = match target {
            Some(name) => name,
            None => default_build_target(&manifest)?,
        };
        let target_kind = manifest.target(Some(&name))?.kind;
        selected = Some((name, target_kind));
    }
    let output = output.unwrap_or_else(|| {
        let name = selected.as_ref().map_or_else(
            || {
                source
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("program")
            },
            |(name, _)| name.as_str(),
        );
        let artifact_kind = selected
            .as_ref()
            .map_or(kind.unwrap_or_default(), |(_, kind)| *kind);
        run_command::default_output(&source, name, artifact_kind)
    });
    let mut normalized = vec![
        OsString::from("build"),
        source.into_os_string(),
        OsString::from("-o"),
        output.into_os_string(),
    ];
    if let Some((name, _)) = selected
        && !options.iter().any(|option| option == "--target")
    {
        normalized.push("--target".into());
        normalized.push(name.into());
    }
    normalized.extend(options);
    if !profile_set {
        normalized.extend([OsString::from("--profile"), OsString::from("iteration")]);
    }
    Ok(normalized)
}

fn default_build_target(manifest: &config::Manifest) -> Result<String, diagnostics::Failure> {
    let ordinary: Vec<_> = manifest
        .targets
        .iter()
        .filter(|(name, target)| !target.is_integration_test(name))
        .collect();
    if ordinary.len() == 1 {
        return Ok(ordinary[0].0.clone());
    }
    let executables: Vec<_> = ordinary
        .iter()
        .filter(|(_, target)| target.kind == config::ArtifactKind::Executable)
        .collect();
    if executables.len() == 1 {
        return Ok(executables[0].0.clone());
    }
    let names = ordinary
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!("select a build target with --target NAME (available: {names})").into())
}

fn run() -> Result<(), diagnostics::Failure> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|arg| arg.to_str()) {
        Some("--help" | "-h" | "help") if args.len() == 1 => {
            println!("{TOP_HELP}");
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
                "executable: {}",
                std::env::current_exe()
                    .map_err(|error| error.to_string())?
                    .display()
            );
            return Ok(());
        }
        Some(
            command @ ("init" | "lock" | "fetch" | "build" | "emit-c" | "check" | "lint" | "fmt"
            | "test" | "run" | "serve" | "env" | "setup" | "doctor" | "component"),
        ) if args.len() == 2 && (args[1] == "--help" || args[1] == "-h") => {
            println!("{}", command_help(command));
            return Ok(());
        }
        Some(
            "init" | "lock" | "fetch" | "build" | "emit-c" | "check" | "lint" | "fmt" | "test"
            | "run" | "serve" | "env" | "setup" | "doctor" | "component",
        ) => {}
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
    if args
        .first()
        .is_some_and(|arg| arg == "setup" || arg == "doctor")
    {
        return wasm_toolchain::run(args[0].to_str().unwrap(), &args[1..]).map_err(Into::into);
    }
    if args
        .first()
        .is_some_and(|arg| arg == "check" || arg == "lint")
    {
        return source_tools::run(args[0].to_str().unwrap(), &args[1..], json_diagnostics());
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
    if args.len() < 4 || args[2] != "-o" || (args[0] != "build" && args[0] != "emit-c") {
        return Err(format!("usage: {}", command_help(args[0].to_str().unwrap())).into());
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
    let mut explain = false;
    let mut locked = false;
    let mut package_cache = source_path
        .parent()
        .unwrap_or(Path::new("."))
        .join(".zeo-packages");
    let mut target = None;
    let mut test_name = None;
    let mut test_module = None;
    let mut kind = None;
    let mut platform = None;
    let mut link_inputs = Vec::new();
    let mut profile_name = String::from("debug");
    let mut runtime_checks = None;
    let mut comptime = comptime::config::Settings::default();
    let mut index = 4;
    while index < args.len() {
        if matches!(
            args[index].to_str(),
            Some(
                "--target-pointer-bits"
                    | "--target-atomics"
                    | "--comptime-steps"
                    | "--comptime-memory"
                    | "--comptime-ms"
                    | "--comptime-input"
            )
        ) && index + 1 < args.len()
        {
            comptime.option(args[index].to_str().unwrap(), &args[index + 1])?;
            index += 1;
        } else if args[index] == "--kind" && index + 1 < args.len() {
            index += 1;
            kind = Some(config::ArtifactKind::parse(
                args[index].to_str().ok_or("artifact kind must be UTF-8")?,
            )?);
        } else if args[index] == "--platform" && index + 1 < args.len() {
            index += 1;
            platform = Some(config::Platform::parse(
                args[index].to_str().ok_or("platform must be UTF-8")?,
            )?);
        } else if args[index] == "--link-input" && index + 1 < args.len() {
            index += 1;
            link_inputs.push(
                PathBuf::from(&args[index])
                    .canonicalize()
                    .map_err(|e| format!("link input: {e}"))?,
            );
        } else if args[index] == "--explain" {
            explain = true;
        } else if args[index] == "--timings"
            || args[index] == "--diagnostic-format=json"
            || args[index] == "--diagnostic-format=human"
        {
        } else if args[index] == "--locked" {
            locked = true;
        } else if args[index] == "--package-cache" && index + 1 < args.len() {
            index += 1;
            package_cache = PathBuf::from(&args[index]);
        } else if args[index] == "--cache-dir" && index + 1 < args.len() {
            index += 1;
            cache_directory = PathBuf::from(&args[index]);
        } else if args[index] == "--runtime-checks" && index + 1 < args.len() {
            index += 1;
            runtime_checks = Some(match args[index].to_str() {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("--runtime-checks expects on or off".into()),
            });
        } else if args[index] == "--test-name" && index + 1 < args.len() {
            index += 1;
            test_name = Some(
                args[index]
                    .to_str()
                    .ok_or("test name must be UTF-8")?
                    .to_owned(),
            );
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
    comptime.validate()?;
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
    let cache = if args[0] == "build" || manifest.is_some() {
        Some(cache::Cache::open(
            &cache_directory,
            explain,
            json_diagnostics(),
        )?)
    } else {
        None
    };
    let load_phase = metrics::phase("load");
    let mut prepared = None;
    let mut component_preparation = None;
    let mut plain_project = None;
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
        if test_module.is_some() && (test_name.is_none() || kind.is_some()) {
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
            let explicit_pointer_bits = args.iter().any(|arg| arg == "--target-pointer-bits");
            let explicit_atomics = args.iter().any(|arg| arg == "--target-atomics");
            comptime.select_target(selected, explicit_pointer_bits, explicit_atomics)?;
            component_preparation = wit_bindings::prepare(&mut graph, selected)?;
            comptime.wit_identity = component_preparation.as_ref().map(|p| p.identity.clone());
        }
        build_steps::prepare(&mut graph, cache.as_ref().unwrap())?;
        let selected_platform =
            selected.map_or(config::Platform::Host, |target| target.effective_platform());
        native_sources = graph.native_sources(selected_platform)?;
        if selected_platform == config::Platform::Host {
            cpp_sources = graph.cpp_sources()?;
        }
        native_assets = graph.native_assets(selected_platform)?;
        prepared = Some(cache.as_ref().unwrap().project(
            match &test_module {
                Some(module) => project::Input::TestModule(&graph, module),
                None => project::Input::Target(&graph, &selected.unwrap().root_module),
            },
            comptime.clone(),
            selected.map_or(config::ArtifactKind::Executable, |selected| selected.kind),
            test_name.as_deref(),
        )?);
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
        if let Some(cache) = &cache {
            prepared = Some(cache.project(
                project::Input::Source(source_path),
                comptime.clone(),
                resolved_kind,
                test_name.as_deref(),
            )?);
        } else {
            let mut project = project::Project::load(source_path)?;
            project.kind = resolved_kind;
            project.settings = comptime.clone();
            plain_project = Some(project);
        }
    }
    drop(load_phase);
    if let Some(name) = &test_name {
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
    if args[0] == "emit-c" && !link_inputs.is_empty() {
        return Err("--link-input is only supported by build".into());
    }
    if args[0] == "build"
        && cfg!(windows)
        && project.kind == config::ArtifactKind::SharedLibrary
        && output
            .extension()
            .is_none_or(|extension| extension != "dll")
    {
        return Err(
            "Windows shared-library output must use .dll (its import library uses .lib)".into(),
        );
    }
    let mut destinations = vec![output.to_owned()];
    if args[0] == "build" && cfg!(windows) && project.kind == config::ArtifactKind::SharedLibrary {
        destinations.push(output.with_extension("lib"));
    }
    for input in link_inputs.iter().chain(&native_assets) {
        if !input.is_file() {
            return Err("link inputs must be files".into());
        }
        if destinations
            .iter()
            .any(|path| path.canonicalize().ok().as_ref() == Some(input))
        {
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
    if let Some(cache) = &cache {
        cache.reset_summary();
    }
    let check_phase = metrics::phase("check");
    let program = if let Some(cache) = &cache {
        cache.checked(prepared.as_mut().unwrap())?
    } else {
        check::check(plain_project.as_ref().unwrap())?
    };
    drop(check_phase);
    let project = prepared
        .as_ref()
        .map(|prepared| &prepared.project)
        .or(plain_project.as_ref())
        .unwrap();
    let adapters = component_preparation
        .as_ref()
        .map(|preparation| preparation.export_adapters(&program, project))
        .transpose()?
        .flatten();
    let emit_phase = metrics::phase("emit_c");
    let generated = c::emit(
        &program,
        project,
        profile.runtime_checks,
        args[0] == "build",
        (args[0] == "build").then_some(cache.as_ref()).flatten(),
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
    let regenerate = |identity: &str| {
        c::emit(&program, project, profile.runtime_checks, true, None)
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
            wasm_backend::Sources {
                generated: &generated,
                native: &native_sources,
            },
            output,
            &profile,
            project.settings.world.as_deref().unwrap(),
            &cache,
            &regenerate,
            component_preparation
                .as_ref()
                .and_then(|preparation| preparation.bindings())
                .map(|bindings| (bindings, adapters.as_deref())),
        )?;
        cache.explain_summary(output);
        return Ok(());
    }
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
        let floating = generated.iter().any(|unit| unit.floating);
        let threads = generated.iter().any(|unit| unit.threads);
        let toolchain =
            crate::toolchain::Toolchain::new(&profile, floating, threads, project.kind)?;
        let context = toolchain.context()?;
        let native_objects = cache.root.join("native-objects");
        std::fs::create_dir_all(&native_objects).map_err(|error| error.to_string())?;
        for (index, source) in native_sources.iter().enumerate() {
            let stable = native_objects.join(format!("native-{index}.obj"));
            let record = native_objects.join(format!("native-{index}.json"));
            let key = crate::fingerprint::bytes(
                &serde_json::to_vec(&(
                    &source.path,
                    &source.input_hash,
                    context.as_ref().map(|context| context.compile_identity()),
                    &profile,
                    project.kind,
                    floating,
                    threads,
                ))
                .map_err(|error| error.to_string())?,
            );
            let saved = std::fs::read(&record)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<(String, String)>(&bytes).ok());
            let reusable = context.is_some()
                && saved.as_ref().is_some_and(|(previous, digest)| {
                    previous == &key
                        && crate::fingerprint::file(&stable).ok().as_ref() == Some(digest)
                });
            if !reusable {
                let object = work.0.join(format!("native-{index}.obj"));
                toolchain.compile_many(&[(source.path.clone(), object.clone())], None)?;
                let bytes = std::fs::read(&object).map_err(|error| error.to_string())?;
                let digest = crate::fingerprint::bytes(&bytes);
                crate::cache::publish(&stable, &bytes)?;
                crate::cache::publish(
                    &record,
                    &serde_json::to_vec(&(key, digest)).map_err(|error| error.to_string())?,
                )?;
            }
            link_inputs.push(stable);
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
        for (index, binding) in project.cpp_bindings.iter().enumerate() {
            let adapter = crate::cpp_import::adapter(binding)?;
            let key = crate::fingerprint::bytes(
                &serde_json::to_vec(&(
                    &adapter,
                    &binding.import_digest,
                    &binding.standard,
                    &binding.include_dirs,
                    &binding.defines,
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
                link_inputs.push(stable);
                continue;
            }
            let source = work.0.join(format!("adapter-{index}.cpp"));
            let object = work.0.join(format!("adapter-{index}.obj"));
            std::fs::write(&source, adapter).map_err(|error| error.to_string())?;
            crate::cpp_import::compile_adapter(&source, &object, binding, profile.optimized)?;
            let bytes = std::fs::read(&object).map_err(|error| error.to_string())?;
            crate::cache::publish(&stable, &bytes)?;
            crate::cache::publish(
                &record,
                &serde_json::to_vec(&crate::fingerprint::bytes(&bytes))
                    .map_err(|error| error.to_string())?,
            )?;
            crate::metrics::count("cpp_adapter_objects_compiled", 1);
            link_inputs.push(stable);
        }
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
                link_inputs.push(stable);
                continue;
            }
            let object = work.0.join(format!("source-{index}.obj"));
            let dependencies = crate::cpp_import::compile_source(
                &source.path,
                &object,
                &source.standard,
                &source.include_dirs,
                &source.defines,
                profile.optimized,
            )?;
            let mut dependencies = dependencies;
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
            link_inputs.push(stable);
        }
    }
    link_inputs.extend(native_assets);
    cache
        .build(
            &generated,
            output,
            &profile,
            project.kind,
            &link_inputs,
            !project.cpp_bindings.is_empty() || !cpp_sources.is_empty(),
            &regenerate,
        )
        .map_err(|error| c_link_failure(project, error))?;
    cache.explain_summary(output);
    Ok(())
}

fn c_link_failure(project: &project::Project, error: String) -> diagnostics::Failure {
    if ![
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
    for source in &project.sources {
        if let Some(function) = source.unit.functions.iter().find(|function| {
            function.boundary == Some(crate::syntax::Boundary::Import)
                && source.editable
                && error.contains(function.link_name.as_deref().unwrap_or(&function.name.text))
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
            .find(|selection| error.contains(&selection.name.text))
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

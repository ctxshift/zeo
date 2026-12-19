use crate::config;
use crate::diagnostics;
use std::ffi::OsString;
use std::path::PathBuf;

pub(super) const TOP_HELP: &str = "Zeo compiler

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
  verify export|check|suggest  Export or check contracts and laws, or suggest law proofs
  lock MANIFEST         Resolve a package dependency lockfile
  fetch [MANIFEST]      Install source archives and write package.lock

Use 'zeo COMMAND --help' for command options. 'zeo --version' prints the compiler version; 'zeo --build-info' identifies the binary and manifest parser.";

pub(super) fn command_help(command: &str) -> &'static str {
    match command {
        "init" => {
            "zeo init [DIRECTORY] [--template wasi-command|wasi-http-command]\n\nCreate package.toml with compatible pinned previews, an app module, .gitignore, and a project README. The wasi-command template selects the WASI 0.3 CLI world. The wasi-http-command template adds an outbound HTTP client with a Zeo-only entry point. Run zeo fetch in the new project to install dependencies and write package.lock. The destination must be new or empty. Without DIRECTORY, use the current directory."
        }
        "check" => {
            "zeo check [SOURCE_OR_MANIFEST] [--target NAME] [--native-target ARCH-OS] [--platform PLATFORM] [--package-cache DIR] [--locked] [--emit-graph=json] [--diagnostic-format=json]\n\nTypecheck without invoking the native C compiler or writing an executable. Without a source, use package.toml in the current directory. A manifest checks all targets unless --target selects one. --emit-graph=json writes a JSON graph of modules, imports, declarations, and calls to stdout after successful checking."
        }
        "lint" => {
            "zeo lint [SOURCE_OR_MANIFEST] [--target NAME] [--native-target ARCH-OS] [--platform PLATFORM] [--package-cache DIR] [--locked] [--deny-warnings] [--diagnostic-format=json]\n\nTypecheck and report trailing whitespace (W0001) and indentation tabs (W0002). Without a source, use package.toml in the current directory. Warnings normally leave exit status zero; --deny-warnings makes them fail CI."
        }
        "fmt" => {
            "zeo fmt [SOURCE_OR_MANIFEST] [--check]\n\nFormat all .zeo files under the manifest source root, a source directory, or one source file. With no path, use package.toml in the current directory. --check lists files that would change and exits nonzero without writing."
        }
        "test" => {
            "zeo test [MANIFEST] [--target NAME] [--filter TEXT] [--list] [--jobs N] [--profile debug|iteration|shipping] [--locked] [--package-cache DIR] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all]\n\nDiscover named unit tests and executable or WASI command integration targets declared with integration-test = true (legacy test_* names also work). Each declaration runs in a separate process or Wasmtime guest. Named tests can propagate Result<void, i32> failures with try; deferred cleanup runs and the failing try site is reported. Legacy targets with a main function also run. If the default package has no tests, a sibling tests/package.toml is used when present. --filter selects names containing TEXT; --list prints discovered tests without building. Builds run with runtime checks on by default and failed builds never launch old executables. WASI tests require the wasi:cli/command@0.3.0 or @0.3.1 world and have no host directory, environment, or network access unless granted explicitly."
        }
        "run" => {
            "zeo run [SOURCE_OR_MANIFEST|COMPONENT.wasm] [--target NAME] [--native-target ARCH-OS] [--profile debug|iteration|shipping] [--runtime-checks on|off] [--float-mode strict|fast] [--cache-dir DIR] [--locked] [--allow-dir HOST[::/GUEST]] [--allow-env NAME[=VALUE]] [--allow-net all] [-- PROGRAM_ARGS...]\n\nBuild and run one executable or WASI component, preserving its exit status and output. Native execution requires the host target. In a package, the sole non-test runnable target is selected automatically. Output defaults to build/TARGET (or .exe/.wasm), and the profile defaults to iteration. A failed build never launches stale output. WASI components run with pinned Wasmtime and receive no directory, environment, or network grants by default. --allow-dir maps HOST to /BASENAME unless ::/GUEST is given. The current host supports full network inheritance with --allow-net all; address-scoped grants require another host. A prebuilt .wasm accepts run-time grants and program arguments only."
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
            "zeo build [SOURCE_OR_MANIFEST] [-o OUTPUT] [OPTIONS]\n\nWithout a source, use package.toml in the current directory. Select the sole ordinary target, or the sole executable when the package also has library targets. The default output is build/TARGET (with the target platform suffix), and the default profile is iteration. Use --target when multiple apps exist; --platform verifies the selected manifest platform. Generated C, native objects, link records, and reusable images live in .zeo-cache beside OUTPUT; --cache-dir overrides that location. --explain prints reuse and artifact details. Set CC to 'zig cc' for cross builds to x86_64-linux, aarch64-linux, or aarch64-macos.\n\nOptions: --target NAME, --native-target ARCH-OS, --backend c|direct-wasm (experimental wasm32-freestanding and wasm64-freestanding shared libraries), --emit-object (direct-wasm only), --platform host|wasm32-wasip3|wasm32-freestanding|wasm64-freestanding, --profile debug|iteration|shipping, --runtime-checks on|off, --float-mode strict|fast, --linker auto|system|lld|mold, --lto off|thin|auto, --incremental-link, --cache-dir DIR, --no-cache, --package-cache DIR, --locked, --kind KIND, --link-input FILE, --explain, --timings, --diagnostic-format=json.\n\nExample: zeo build"
        }
        "emit-c" => {
            "zeo emit-c SOURCE_OR_MANIFEST -o OUTPUT [OPTIONS]\n\nCheck source and write C without invoking a native C compiler. Directory modules and manifest targets write a new C output directory. Options include --target NAME, --native-target ARCH-OS, --platform PLATFORM, --profile NAME, --runtime-checks on|off, --float-mode strict|fast, --package-cache DIR, and --diagnostic-format=json."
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

pub(super) fn build_args(args: &[OsString]) -> Result<Vec<OsString>, diagnostics::Failure> {
    let mut source = None;
    let mut output = None;
    let mut target = None;
    let mut kind = None;
    let mut platform = None;
    let mut native_target = None;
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
                    | "--float-mode"
                    | "--linker"
                    | "--lto"
                    | "--test-name"
                    | "--test-module"
                    | "--target-pointer-bits"
                    | "--target-atomics"
                    | "--native-target"
                    | "--backend"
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
                    target = Some(value.to_str().ok_or("target must be UTF-8")?.to_owned());
                }
                "--profile" => profile_set = true,
                "--native-target" => {
                    native_target = Some(crate::comptime::config::NativeTarget::parse(
                        value.to_str().ok_or("native target must be UTF-8")?,
                    )?);
                }
                "--kind" => {
                    kind = Some(config::ArtifactKind::parse(
                        value.to_str().ok_or("artifact kind must be UTF-8")?,
                    )?);
                }
                "--platform" => {
                    platform = Some(config::Platform::parse(
                        value.to_str().ok_or("platform must be UTF-8")?,
                    )?);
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
        let target_info = manifest.target(Some(&name))?;
        selected = Some((name, target_info.kind, target_info.effective_platform()));
    }
    let output = output.unwrap_or_else(|| {
        let name = selected.as_ref().map_or_else(
            || {
                source
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("program")
            },
            |(name, _, _)| name.as_str(),
        );
        let artifact_kind = selected
            .as_ref()
            .map_or(kind.unwrap_or_default(), |(_, kind, _)| *kind);
        let artifact_platform = selected.as_ref().map_or(
            platform.unwrap_or(if artifact_kind == config::ArtifactKind::Component {
                config::Platform::Wasm32Wasip3
            } else {
                config::Platform::Host
            }),
            |(_, _, platform)| *platform,
        );
        let native_os = native_target.as_ref().map_or(
            std::env::consts::OS,
            crate::comptime::config::NativeTarget::os,
        );
        let output =
            config::default_output(&source, name, artifact_kind, artifact_platform, native_os);
        if options.iter().any(|option| option == "--emit-object") {
            output.with_extension("o")
        } else {
            output
        }
    });
    let mut normalized = vec![
        OsString::from("build"),
        source.into_os_string(),
        OsString::from("-o"),
        output.into_os_string(),
    ];
    if let Some((name, _, _)) = selected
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

pub(super) fn default_build_target(
    manifest: &config::Manifest,
) -> Result<String, diagnostics::Failure> {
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

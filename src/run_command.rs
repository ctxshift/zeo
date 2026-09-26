use crate::{config, diagnostics, project, wasm_toolchain};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

const HTTP_VERSIONS: [&str; 2] = ["0.3.0", "0.3.1"];

fn http_service_world(world: Option<&str>) -> bool {
    matches!(
        world,
        Some("wasi:http/service@0.3.0" | "wasi:http/service@0.3.1")
    )
}

#[derive(Default)]
pub(crate) struct Grants {
    directories: Vec<(PathBuf, String)>,
    environment: Vec<OsString>,
    pub(crate) network: bool,
}

impl Grants {
    pub(crate) fn directory(
        &mut self,
        value: &std::ffi::OsStr,
    ) -> Result<(), diagnostics::Failure> {
        let value = value.to_str().ok_or("--allow-dir path must be UTF-8")?;
        let (host, guest) = if let Some((host, guest)) = value.split_once("::") {
            (host, guest.to_owned())
        } else {
            let host = Path::new(value);
            let name = host.file_name().and_then(|name| name.to_str()).ok_or(
                "--allow-dir needs a named directory; use HOST::/GUEST for a root directory",
            )?;
            (value, format!("/{name}"))
        };
        if !guest.starts_with('/')
            || guest.split('/').any(|part| part == ".." || part == ".")
            || guest == "/"
        {
            return Err(
                "--allow-dir guest path must be an absolute path without . or .. segments".into(),
            );
        }
        let host =
            std::fs::canonicalize(host).map_err(|error| format!("--allow-dir {host}: {error}"))?;
        if !host.is_dir() {
            return Err(format!("--allow-dir {} is not a directory", host.display()).into());
        }
        if self
            .directories
            .iter()
            .any(|(_, existing)| existing == &guest)
        {
            return Err(format!(
                "duplicate --allow-dir guest path {guest}; use HOST::/GUEST to disambiguate"
            )
            .into());
        }
        self.directories.push((host, guest));
        Ok(())
    }

    pub(crate) fn environment(
        &mut self,
        value: &std::ffi::OsStr,
    ) -> Result<(), diagnostics::Failure> {
        let text = value.to_str().ok_or("--allow-env must be UTF-8")?;
        let name = text.split('=').next().unwrap();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || name.as_bytes()[0].is_ascii_digit()
        {
            return Err(
                "--allow-env expects NAME or NAME=VALUE with an ASCII environment name".into(),
            );
        }
        self.environment.push(value.to_os_string());
        Ok(())
    }
}

pub(crate) fn component_command(
    component: &Path,
    grants: &Grants,
) -> Result<Command, diagnostics::Failure> {
    component_command_for(component, grants, None, None)
}

fn component_command_for(
    component: &Path,
    grants: &Grants,
    serve_address: Option<&str>,
    shutdown_address: Option<&str>,
) -> Result<Command, diagnostics::Failure> {
    let selected = wasm_toolchain::selected()?;
    let mut host = Command::new(&selected.runtime.path);
    if let Some(address) = serve_address {
        host.args(["serve", "--addr", address]);
        if let Some(shutdown) = shutdown_address {
            host.args(["--shutdown-addr", shutdown]);
        }
    } else {
        host.arg("run");
    }
    host.args(["-S", "p3=y", "-S", "inherit-env=n"]);
    if grants.network {
        host.args([
            "-S",
            "inherit-network=y",
            "-S",
            "allow-ip-name-lookup=y",
            "-S",
            "http=y",
            "-S",
            "tcp=y",
            "-S",
            "udp=y",
        ]);
    } else {
        host.args([
            "-S",
            "inherit-network=n",
            "-S",
            "allow-ip-name-lookup=n",
            "-S",
            if serve_address.is_some() {
                "http=y"
            } else {
                "http=n"
            },
            "-S",
            "tcp=n",
            "-S",
            "udp=n",
        ]);
    }
    for (directory, guest) in &grants.directories {
        host.arg("--dir")
            .arg(format!("{}::{guest}", directory.display()));
    }
    for variable in &grants.environment {
        host.arg("--env").arg(variable);
    }
    host.arg(component);
    Ok(host)
}

fn run_component(
    component: &Path,
    args: &[OsString],
    grants: &Grants,
    serve_address: Option<&str>,
    shutdown_address: Option<&str>,
) -> Result<(), diagnostics::Failure> {
    if serve_address.is_some() {
        let selected = wasm_toolchain::selected()?;
        let inspected = Command::new(&selected.validator.path)
            .args(["component", "wit"])
            .arg(component)
            .output()
            .map_err(|error| format!("inspect WASI service component: {error}"))?;
        let wit = String::from_utf8_lossy(&inspected.stdout);
        if !inspected.status.success()
            || !HTTP_VERSIONS
                .iter()
                .any(|version| wit.contains(&format!("export wasi:http/handler@{version};")))
        {
            return Err("zeo serve requires a wasi:http/service@0.3.0 or @0.3.1 component with a handler export".into());
        }
        if !grants.network
            && HTTP_VERSIONS
                .iter()
                .any(|version| wit.contains(&format!("import wasi:http/client@{version};")))
        {
            return Err("this HTTP service imports wasi:http/client; pass --allow-net all to grant outbound HTTP, or select a service world without that import".into());
        }
    }
    let status = component_command_for(component, grants, serve_address, shutdown_address)?
        .args(args)
        .status()
        .map_err(|error| format!("launch pinned Wasmtime: {error}; run `zeo doctor wasm`"))?;
    if let Some(code) = status.code() {
        if code != 0 {
            if !grants.network || grants.directories.is_empty() {
                eprintln!(
                    "WASI host grants: use --allow-dir HOST[::/GUEST] for files or --allow-net all for network access; builds never grant host access."
                );
            }
            std::process::exit(code);
        }
        Ok(())
    } else {
        Err("WASI component terminated without an exit code".into())
    }
}

pub(crate) fn run(args: &[OsString]) -> Result<(), diagnostics::Failure> {
    run_mode(args, false)
}

pub(crate) fn serve(args: &[OsString]) -> Result<(), diagnostics::Failure> {
    run_mode(args, true)
}

fn run_mode(args: &[OsString], serve: bool) -> Result<(), diagnostics::Failure> {
    let mut source = None;
    let mut target = None;
    let mut profile = "iteration".to_owned();
    let mut runtime_checks = None;
    let mut package_cache = None;
    let mut cache_directory = None;
    let mut locked = false;
    let mut grants = Grants::default();
    let mut program_args = Vec::new();
    let mut address = "127.0.0.1:8080".to_owned();
    let mut shutdown_address = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--" {
            if serve {
                return Err("zeo serve does not accept program arguments".into());
            }
            program_args.extend_from_slice(&args[index + 1..]);
            break;
        } else if serve && args[index] == "--addr" && index + 1 < args.len() {
            index += 1;
            address = args[index]
                .to_str()
                .ok_or("--addr must be UTF-8")?
                .to_owned();
            if address.parse::<std::net::SocketAddr>().is_err() {
                return Err("--addr expects an IP:PORT socket address".into());
            }
        } else if serve && args[index] == "--shutdown-addr" && index + 1 < args.len() {
            index += 1;
            let value = args[index]
                .to_str()
                .ok_or("--shutdown-addr must be UTF-8")?;
            if value.parse::<std::net::SocketAddr>().is_err() {
                return Err("--shutdown-addr expects an IP:PORT socket address".into());
            }
            shutdown_address = Some(value.to_owned());
        } else if args[index] == "--target" && index + 1 < args.len() {
            index += 1;
            target = Some(
                args[index]
                    .to_str()
                    .ok_or("target must be UTF-8")?
                    .to_owned(),
            );
        } else if args[index] == "--profile" && index + 1 < args.len() {
            index += 1;
            profile = args[index]
                .to_str()
                .ok_or("profile must be UTF-8")?
                .to_owned();
        } else if args[index] == "--runtime-checks" && index + 1 < args.len() {
            index += 1;
            runtime_checks = Some(match args[index].to_str() {
                Some("on") => "on",
                Some("off") => "off",
                _ => return Err("--runtime-checks expects on or off".into()),
            });
        } else if args[index] == "--package-cache" && index + 1 < args.len() {
            index += 1;
            package_cache = Some(PathBuf::from(&args[index]));
        } else if args[index] == "--cache-dir" && index + 1 < args.len() {
            index += 1;
            cache_directory = Some(PathBuf::from(&args[index]));
        } else if args[index] == "--locked" {
            locked = true;
        } else if args[index] == "--allow-dir" && index + 1 < args.len() {
            index += 1;
            grants.directory(&args[index])?;
        } else if args[index] == "--allow-env" && index + 1 < args.len() {
            index += 1;
            grants.environment(&args[index])?;
        } else if args[index] == "--allow-net" && index + 1 < args.len() {
            index += 1;
            if args[index] != "all" {
                return Err("the pinned Wasmtime CLI supports only full network inheritance; use --allow-net all or run in a host with address-scoped network policy".into());
            }
            grants.network = true;
        } else if source.is_none() && !args[index].to_string_lossy().starts_with('-') {
            source = Some(PathBuf::from(&args[index]));
        } else {
            return Err(format!(
                "unknown option or extra path: {}",
                args[index].to_string_lossy()
            )
            .into());
        }
        index += 1;
    }
    let source = source.unwrap_or_else(|| PathBuf::from("package.toml"));
    let source = if source.is_absolute() {
        source
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(source)
    };
    let manifest = source
        .extension()
        .is_some_and(|extension| extension == "toml");
    if source
        .extension()
        .is_some_and(|extension| extension == "wasm")
    {
        if target.is_some()
            || locked
            || package_cache.is_some()
            || cache_directory.is_some()
            || runtime_checks.is_some()
            || profile != "iteration"
        {
            return Err(
                "prebuilt .wasm inputs accept runtime grants and program arguments only".into(),
            );
        }
        if !source.is_file() {
            return Err(format!("component {} does not exist", source.display()).into());
        }
        return run_component(
            &source,
            &program_args,
            &grants,
            serve.then_some(address.as_str()),
            shutdown_address.as_deref(),
        );
    }
    let selected_target;
    let artifact_kind;
    let output_name = if manifest {
        let package = config::Manifest::load(&source)?;
        selected_target = if let Some(name) = target.as_deref() {
            let selected = package.target(Some(name))?;
            if !matches!(
                selected.kind,
                config::ArtifactKind::Executable | config::ArtifactKind::Component
            ) {
                return Err(format!("target '{name}' is not runnable").into());
            }
            artifact_kind = selected.kind;
            if serve && !http_service_world(selected.world.as_deref()) {
                return Err("zeo serve requires a wasi:http/service@0.3.0 or @0.3.1 target".into());
            }
            name.to_owned()
        } else {
            let apps: Vec<_> = package
                .targets
                .iter()
                .filter(|(name, target)| {
                    !target.is_integration_test(name)
                        && matches!(
                            target.kind,
                            config::ArtifactKind::Executable | config::ArtifactKind::Component
                        )
                })
                .collect();
            if apps.len() != 1 {
                return Err("select a runnable manifest target with --target NAME".into());
            }
            artifact_kind = apps[0].1.kind;
            if serve && !http_service_world(apps[0].1.world.as_deref()) {
                return Err("zeo serve requires a wasi:http/service@0.3.0 or @0.3.1 target".into());
            }
            apps[0].0.clone()
        };
        let _ = package.profile(&profile)?;
        selected_target.clone()
    } else {
        if serve {
            return Err("zeo serve requires a component manifest or prebuilt .wasm".into());
        }
        if target.is_some() || locked || package_cache.is_some() {
            return Err("--target, --locked and --package-cache require a TOML manifest".into());
        }
        let _ = config::Profile::named(&profile)?;
        selected_target = String::new();
        artifact_kind = config::ArtifactKind::Executable;
        source
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("program")
            .to_owned()
    };
    if artifact_kind != config::ArtifactKind::Component
        && (!grants.directories.is_empty() || !grants.environment.is_empty() || grants.network)
    {
        return Err(
            "--allow-dir, --allow-env, and --allow-net require a WASI component target".into(),
        );
    }
    let executable = default_output(&source, &output_name, artifact_kind);
    let build_directory = executable.parent().unwrap();
    std::fs::create_dir_all(build_directory)
        .map_err(|error| format!("{}: {error}", build_directory.display()))?;
    let compiler = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut build = Command::new(compiler);
    build.arg("build").arg(&source).arg("-o").arg(&executable);
    if manifest {
        build.arg("--target").arg(&selected_target);
    }
    build.arg("--profile").arg(&profile);
    if let Some(checks) = runtime_checks {
        build.arg("--runtime-checks").arg(checks);
    }
    if locked {
        build.arg("--locked");
    }
    if let Some(cache) = package_cache {
        build.arg("--package-cache").arg(cache);
    }
    if let Some(cache) = cache_directory {
        build.arg("--cache-dir").arg(cache);
    }
    let build_status = build
        .status()
        .map_err(|error| format!("launch Zeo build: {error}"))?;
    if !build_status.success() {
        return Err("build failed; program was not run".into());
    }
    if artifact_kind == config::ArtifactKind::Component {
        return run_component(
            &executable,
            &program_args,
            &grants,
            serve.then_some(address.as_str()),
            shutdown_address.as_deref(),
        );
    }
    let status = Command::new(&executable)
        .args(program_args)
        .status()
        .map_err(|error| format!("launch {}: {error}", executable.display()))?;
    if let Some(code) = status.code() {
        if code != 0 {
            std::process::exit(code);
        }
        Ok(())
    } else {
        Err("program terminated without an exit code".into())
    }
}

pub(crate) fn default_output(source: &Path, name: &str, kind: config::ArtifactKind) -> PathBuf {
    let safe_name = if !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        name.to_owned()
    } else {
        project::symbol(name)
    };
    let filename = match kind {
        config::ArtifactKind::Executable if cfg!(windows) => format!("{safe_name}.exe"),
        config::ArtifactKind::Executable => safe_name,
        config::ArtifactKind::StaticLibrary if cfg!(windows) => format!("{safe_name}.lib"),
        config::ArtifactKind::StaticLibrary => format!("lib{safe_name}.a"),
        config::ArtifactKind::SharedLibrary if cfg!(windows) => format!("{safe_name}.dll"),
        config::ArtifactKind::SharedLibrary => format!("lib{safe_name}.so"),
        config::ArtifactKind::Component => format!("{safe_name}.wasm"),
    };
    source
        .parent()
        .unwrap_or(Path::new("."))
        .join("build")
        .join(filename)
}

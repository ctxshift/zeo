use crate::{config, diagnostics, project};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn run(args: &[OsString]) -> Result<(), diagnostics::Failure> {
    let mut source = None;
    let mut target = None;
    let mut profile = "iteration".to_owned();
    let mut runtime_checks = None;
    let mut package_cache = None;
    let mut cache_directory = None;
    let mut locked = false;
    let mut program_args = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--" {
            program_args.extend_from_slice(&args[index + 1..]);
            break;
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
    let selected_target;
    let output_name = if manifest {
        let package = config::Manifest::load(&source)?;
        selected_target = if let Some(name) = target.as_deref() {
            let selected = package.target(Some(name))?;
            if selected.kind != config::ArtifactKind::Executable {
                return Err(format!("target '{name}' is not executable").into());
            }
            name.to_owned()
        } else {
            let apps: Vec<_> = package
                .targets
                .iter()
                .filter(|(name, target)| {
                    !target.is_integration_test(name)
                        && target.kind == config::ArtifactKind::Executable
                })
                .collect();
            if apps.len() != 1 {
                return Err("select an executable manifest target with --target NAME".into());
            }
            apps[0].0.clone()
        };
        let _ = package.profile(&profile)?;
        selected_target.clone()
    } else {
        if target.is_some() || locked || package_cache.is_some() {
            return Err("--target, --locked and --package-cache require a TOML manifest".into());
        }
        let _ = config::Profile::named(&profile)?;
        selected_target = String::new();
        source
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("program")
            .to_owned()
    };
    let executable = default_output(&source, &output_name, config::ArtifactKind::Executable);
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

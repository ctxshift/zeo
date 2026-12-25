use crate::config;
use crate::diagnostics;
use std::ffi::OsString;
use std::path::PathBuf;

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

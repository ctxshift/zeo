use super::Binding;
#[cfg(windows)]
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn compile_adapter(
    source: &Path,
    object: &Path,
    binding: &Binding,
    optimized: bool,
) -> Result<(), String> {
    compile_source(
        source,
        object,
        &binding.standard,
        &binding.include_dirs,
        &binding.defines,
        optimized,
    )
    .map(|_| ())
    .map_err(|error| format!("{}: {error}", binding.header.display()))
}

pub fn compiler_identity() -> Result<String, String> {
    #[cfg(windows)]
    let environment = crate::toolchain_env::msvc()?;
    let compiler = std::env::var_os("CXX").unwrap_or_else(|| {
        #[cfg(windows)]
        {
            environment.compiler.clone().into_os_string()
        }
        #[cfg(not(windows))]
        {
            "c++".into()
        }
    });
    let path = PathBuf::from(&compiler);
    let resolved = if path.is_file() {
        std::path::absolute(&path).map_err(|error| error.to_string())?
    } else {
        #[cfg(windows)]
        let search = environment.value("PATH").unwrap_or_default();
        #[cfg(not(windows))]
        let search = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&search)
            .flat_map(|directory| {
                #[cfg(windows)]
                {
                    vec![
                        directory.join(&compiler),
                        directory.join(format!("{}.exe", path.display())),
                    ]
                }
                #[cfg(not(windows))]
                {
                    vec![directory.join(&compiler)]
                }
            })
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| format!("C++ compiler '{}' was not found", path.display()))?
    };
    let compiler_digest = crate::fingerprint::file(&resolved)?;
    #[cfg(windows)]
    let environment_digest = crate::fingerprint::bytes(
        &serde_json::to_vec(&environment).map_err(|error| error.to_string())?,
    );
    #[cfg(not(windows))]
    let environment_digest = crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            std::env::var_os("CPATH").map(|value| value.to_string_lossy().into_owned()),
            std::env::var_os("CPLUS_INCLUDE_PATH")
                .map(|value| value.to_string_lossy().into_owned()),
            std::env::var_os("LIBRARY_PATH").map(|value| value.to_string_lossy().into_owned()),
        ))
        .map_err(|error| error.to_string())?,
    );
    Ok(crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            resolved,
            compiler_digest,
            environment_digest,
            std::env::var_os("PATH").map(|value| value.to_string_lossy().into_owned()),
        ))
        .map_err(|error| error.to_string())?,
    ))
}

pub fn compile_source(
    source: &Path,
    object: &Path,
    standard: &str,
    include_dirs: &[PathBuf],
    defines: &BTreeMap<String, String>,
    optimized: bool,
) -> Result<Vec<PathBuf>, String> {
    let source = crate::project::lexical_key(source).map_err(|error| error.to_string())?;
    let include_dirs = include_dirs
        .iter()
        .map(|directory| crate::project::lexical_key(directory).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    #[cfg(windows)]
    let environment = crate::toolchain_env::msvc()?;
    let compiler = std::env::var_os("CXX").unwrap_or_else(|| {
        #[cfg(windows)]
        {
            environment.compiler.clone().into_os_string()
        }
        #[cfg(not(windows))]
        {
            "c++".into()
        }
    });
    let mut command = std::process::Command::new(&compiler);
    let dependency = object.with_extension(if cfg!(windows) { "deps.json" } else { "deps.d" });
    #[cfg(windows)]
    {
        let stem = Path::new(&compiler)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(stem.as_str(), "cl" | "clang-cl") {
            return Err("Windows C++ imports require MSVC cl or clang-cl in CXX".into());
        }
        environment.apply(&mut command);
        let standard = match standard {
            "c++17" => "c++17",
            "c++20" => "c++20",
            "c++23" => "c++latest",
            other => return Err(format!("unsupported C++ standard '{other}'")),
        };
        command
            .args(["/nologo", "/TP", "/EHsc", "/c"])
            .arg("/sourceDependencies")
            .arg(&dependency)
            .arg(format!("/std:{standard}"))
            .arg(if optimized { "/O2" } else { "/Od" })
            .arg(format!("/Fo{}", object.display()));
        for directory in &include_dirs {
            command.arg(format!("/I{}", directory.display()));
        }
        for (name, value) in defines {
            command.arg(format!("/D{name}={value}"));
        }
        command.arg(&source);
    }
    #[cfg(not(windows))]
    {
        command
            .arg(format!("-std={standard}"))
            .arg("-MD")
            .arg("-MF")
            .arg(&dependency)
            .arg(if optimized { "-O2" } else { "-O0" })
            .args(["-fPIC", "-c"])
            .arg(&source)
            .arg("-o")
            .arg(object);
        for directory in &include_dirs {
            command.arg("-I").arg(directory);
        }
        for (name, value) in defines {
            command.arg(format!("-D{name}={value}"));
        }
    }
    let output = command.output().map_err(|error| {
        format!(
            "cannot run C++ compiler '{}': {error}",
            compiler.to_string_lossy()
        )
    })?;
    if !output.status.success() {
        return Err(format!(
            "C++ compilation failed for {}:\n{}{}",
            source.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let bytes = std::fs::read(&dependency)
        .map_err(|error| format!("C++ dependency output {}: {error}", dependency.display()))?;
    #[cfg(windows)]
    let dependencies = {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Report {
            data: Data,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Data {
            source: PathBuf,
            includes: Vec<PathBuf>,
        }
        let report: Report = serde_json::from_slice(&bytes)
            .map_err(|error| format!("invalid C++ dependency output: {error}"))?;
        if report
            .data
            .source
            .canonicalize()
            .map_err(|e| e.to_string())?
            != source.canonicalize().map_err(|e| e.to_string())?
        {
            return Err("C++ dependency output names a different source".into());
        }
        report.data.includes
    };
    #[cfg(not(windows))]
    let dependencies = parse_depfile(&bytes)?;
    Ok(dependencies)
}

pub(crate) fn parse_depfile(bytes: &[u8]) -> Result<Vec<PathBuf>, String> {
    let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    let (_, rest) = text
        .split_once(':')
        .ok_or("invalid C++ dependency output: missing target")?;
    let mut paths = Vec::new();
    let mut current = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '$' if chars.next_if_eq(&'$').is_some() => current.push('$'),
            '\\' if cfg!(windows)
                && !matches!(chars.peek(), Some(' ' | '\t' | '#' | '\r' | '\n')) =>
            {
                current.push('\\');
            }
            '\\' => match chars.next() {
                Some('\n') => {}
                Some('\r') => {
                    if chars.next() != Some('\n') {
                        return Err("invalid C++ dependency output: bad continuation".into());
                    }
                }
                Some(escaped) => current.push(escaped),
                None => return Err("invalid C++ dependency output: trailing escape".into()),
            },
            ' ' | '\t' | '\n' | '\r' if !current.is_empty() => {
                paths.push(PathBuf::from(std::mem::take(&mut current)));
            }
            ' ' | '\t' | '\n' | '\r' => {}
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        paths.push(PathBuf::from(current));
    }
    if paths.is_empty() {
        return Err("invalid C++ dependency output: no files".into());
    }
    Ok(paths)
}

/// Resolves a quoted header first beside its Zeo source, then in declared
/// package include directories. Search order is part of the import contract.
pub fn resolve_header(
    package_root: &Path,
    source: &Path,
    header: &str,
    include_dirs: &[PathBuf],
) -> Result<PathBuf, String> {
    let relative = Path::new(header);
    if relative.as_os_str().is_empty()
        || relative.components().any(|component| {
            !matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err(format!("C++ header '{header}' must be a relative path"));
    }
    let candidates = std::iter::once(source.parent().unwrap_or(package_root).to_owned()).chain(
        include_dirs
            .iter()
            .map(|directory| package_root.join(directory)),
    );
    for directory in candidates {
        let path = directory.join(relative);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(format!(
        "C++ header '{header}' not found beside '{}' or in cpp.include-dirs",
        source.display()
    ))
}

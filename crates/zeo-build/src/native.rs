use crate::inputs::{lexical_key, parse_depfile};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Supported compiler drivers that emit `-MD`/`-MF` dependency files.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DriverKind {
    Clang,
    ClangCl,
    Gcc,
}

impl DriverKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clang => "clang",
            Self::ClangCl => "clang-cl",
            Self::Gcc => "gcc",
        }
    }
}

/// Probed compiler installation details for validated depfile object reuse.
#[derive(Clone, Debug)]
pub struct DriverProbe {
    pub kind: DriverKind,
    pub compiler: PathBuf,
    pub extra_components: Vec<PathBuf>,
    pub version: String,
    pub include_roots: Vec<PathBuf>,
}

/// Detect a supported depfile-capable driver from `--version` output.
#[must_use]
pub fn detect_driver_kind(version_output: &str, msvc_mode: bool) -> Option<DriverKind> {
    let lower = version_output.to_ascii_lowercase();
    if lower.contains("clang version") || lower.contains("apple clang version") {
        Some(if msvc_mode {
            DriverKind::ClangCl
        } else {
            DriverKind::Clang
        })
    } else if !msvc_mode && (lower.contains("free software foundation") || lower.contains("gcc")) {
        Some(DriverKind::Gcc)
    } else {
        None
    }
}

/// Parse system `#include <...>` search directories from GCC/Clang `-E -Wp,-v` stderr.
#[must_use]
pub fn parse_include_search_dirs(stderr: &[u8]) -> Vec<PathBuf> {
    let text = String::from_utf8_lossy(stderr);
    let mut in_angle_list = false;
    let mut dirs = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "#include <...> search starts here:" {
            in_angle_list = true;
            continue;
        }
        if !in_angle_list {
            continue;
        }
        if trimmed == "End of search list." {
            break;
        }
        let cleaned = trimmed
            .strip_suffix(" (framework directory)")
            .unwrap_or(trimmed)
            .trim();
        if !cleaned.is_empty() {
            dirs.push(PathBuf::from(cleaned));
        }
    }
    dirs
}

/// Probe a compiler binary for supported driver kind, sub-tools, version string,
/// and ordered angle-include search roots under `extra_env`.
pub fn probe_depfile_driver(
    compiler: &Path,
    msvc_mode: bool,
    extra_env: &[(&str, &OsStr)],
) -> Result<Option<DriverProbe>, String> {
    if !compiler.is_file() {
        return Ok(None);
    }

    let mut version_cmd = Command::new(compiler);
    version_cmd.arg("--version");
    apply_env(&mut version_cmd, extra_env);
    let version_out = match version_cmd.output() {
        Ok(output) if output.status.success() => output,
        Ok(_) | Err(_) => return Ok(None),
    };
    let mut version = String::from_utf8_lossy(&version_out.stdout).into_owned();
    if !version_out.stderr.is_empty() {
        version.push_str(&String::from_utf8_lossy(&version_out.stderr));
    }
    let Some(kind) = detect_driver_kind(&version, msvc_mode) else {
        return Ok(None);
    };

    let mut extra_components = Vec::new();
    if kind == DriverKind::Gcc {
        for subtool in ["cc1", "as"] {
            let mut sub_cmd = Command::new(compiler);
            sub_cmd.arg(format!("-print-prog-name={subtool}"));
            apply_env(&mut sub_cmd, extra_env);
            if let Ok(sub_out) = sub_cmd.output()
                && sub_out.status.success()
            {
                let path = PathBuf::from(String::from_utf8_lossy(&sub_out.stdout).trim());
                if path.is_file() && !extra_components.contains(&path) {
                    extra_components.push(path);
                }
            }
        }
    }

    let null_input = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut search_cmd = Command::new(compiler);
    if kind == DriverKind::ClangCl {
        search_cmd.args(["/nologo", "/TC", "/E", "/clang:-Wp,-v", null_input]);
    } else {
        search_cmd.args(["-E", "-Wp,-v", "-x", "c", null_input]);
    }
    apply_env(&mut search_cmd, extra_env);
    let search_out = match search_cmd.output() {
        Ok(output) if output.status.success() => output,
        Ok(_) | Err(_) => return Ok(None),
    };

    let mut include_roots = Vec::new();
    for dir in parse_include_search_dirs(&search_out.stderr) {
        if dir.is_dir() && !include_roots.contains(&dir) {
            include_roots.push(dir);
        }
    }

    Ok(Some(DriverProbe {
        kind,
        compiler: compiler.to_path_buf(),
        extra_components,
        version,
        include_roots,
    }))
}

/// Parse a Make depfile generated with `base_dir` as working directory and
/// normalize all dependency paths with `lexical_key`.
pub fn resolve_depfile_paths(
    depfile_bytes: &[u8],
    base_dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    let raw = parse_depfile(depfile_bytes)?;
    raw.into_iter()
        .map(|path| {
            let anchored = if path.is_relative() {
                base_dir.join(path)
            } else {
                path
            };
            lexical_key(&anchored).map_err(|error| error.to_string())
        })
        .collect()
}

fn apply_env(command: &mut Command, extra_env: &[(&str, &OsStr)]) {
    for &(key, value) in extra_env {
        if value.is_empty() {
            command.env_remove(key);
        } else {
            command.env(key, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_search_dirs_across_gcc_clang_and_macos() {
        let sample = concat!(
            "#include \"...\" search starts here:\n",
            "#include <...> search starts here:\r\n",
            " /usr/lib/gcc/x86_64-linux-gnu/11/include\n",
            " C:\\Program Files\\LLVM\\lib\\clang\\23\\include\r\n",
            " /Library/Frameworks (framework directory)\n",
            "End of search list.\n",
            " /ignored/after/end\n"
        );
        let parsed = parse_include_search_dirs(sample.as_bytes());
        assert_eq!(
            parsed,
            vec![
                PathBuf::from("/usr/lib/gcc/x86_64-linux-gnu/11/include"),
                PathBuf::from("C:\\Program Files\\LLVM\\lib\\clang\\23\\include"),
                PathBuf::from("/Library/Frameworks"),
            ]
        );
    }

    #[test]
    fn detects_known_drivers_and_rejects_unknown_wrappers() {
        assert_eq!(
            detect_driver_kind("clang version 23.1.2\nTarget: x86_64", false),
            Some(DriverKind::Clang)
        );
        assert_eq!(
            detect_driver_kind("Apple clang version 16.0.0", false),
            Some(DriverKind::Clang)
        );
        assert_eq!(
            detect_driver_kind("clang version 23.1.2", true),
            Some(DriverKind::ClangCl)
        );
        assert_eq!(
            detect_driver_kind(
                "gcc (Ubuntu 11.4.0-1ubuntu1~22.04) 11.4.0\nCopyright Free Software Foundation, Inc.",
                false
            ),
            Some(DriverKind::Gcc)
        );
        assert_eq!(
            detect_driver_kind("Copyright Free Software Foundation, Inc.", true),
            None
        );
        assert_eq!(detect_driver_kind("custom-wrapper 1.0", false), None);
    }

    #[test]
    fn resolves_relative_and_spaced_depfile_entries() {
        let base = std::env::temp_dir();
        let dep = b"zeo: unit.c \\\r\n  nested/val.h \\\r\n  folder/with\\ space.h\n";
        let resolved = resolve_depfile_paths(dep, &base).unwrap();
        assert_eq!(
            resolved,
            vec![
                lexical_key(&base.join("unit.c")).unwrap(),
                lexical_key(&base.join("nested/val.h")).unwrap(),
                lexical_key(&base.join("folder/with space.h")).unwrap(),
            ]
        );
    }
}

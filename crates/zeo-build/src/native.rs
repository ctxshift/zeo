use crate::inputs::{lexical_key, parse_depfile};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

mod apple_dependencies;
mod apple_include_search;
pub use apple_dependencies::{AppleLinkDependencies, parse_apple_link_dependencies};
pub use apple_include_search::parse_clang_dry_run_args;

/// Supported compiler drivers that emit `-MD`/`-MF` dependency files.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DriverKind {
    Clang,
    ClangCl,
    Gcc,
}

/// Native linker family selected for final image linking.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkerKind {
    #[default]
    System,
    Lld,
    Mold,
}

impl LinkerKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Lld => "lld",
            Self::Mold => "mold",
        }
    }
}

/// Resolved native linker executable and identity details.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ResolvedLinker {
    pub kind: LinkerKind,
    pub executable: Option<PathBuf>,
    pub version: Option<String>,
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
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DriverProbe {
    pub kind: DriverKind,
    pub compiler: PathBuf,
    pub extra_components: Vec<PathBuf>,
    pub version: String,
    pub include_roots: Vec<PathBuf>,
    pub ignored_include_roots: Vec<IgnoredIncludeRoot>,
    pub implicit_darwin_frameworks: bool,
    pub unsupported_include_roots: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IgnoredIncludeRoot {
    pub path: PathBuf,
    target: Option<PathBuf>,
}

impl IgnoredIncludeRoot {
    fn directory_target(path: &Path) -> std::io::Result<Option<PathBuf>> {
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => path.canonicalize().map(Some),
            Ok(_) => Ok(None),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    #[must_use]
    pub fn valid(&self) -> bool {
        Self::directory_target(&self.path).is_ok_and(|target| target == self.target)
    }
}

fn ignored_apple_roots(
    search: &apple_include_search::IncludeSearch,
) -> Option<Vec<IgnoredIncludeRoot>> {
    let active_targets = search
        .active
        .iter()
        .map(|root| IgnoredIncludeRoot::directory_target(root).ok().flatten())
        .collect::<Option<std::collections::BTreeSet<_>>>()?;
    let mut ignored = Vec::new();
    for path in &search.missing {
        let root = IgnoredIncludeRoot {
            path: path.clone(),
            target: None,
        };
        if !root.valid() {
            return None;
        }
        ignored.push(root);
    }
    for path in &search.duplicates {
        let target = IgnoredIncludeRoot::directory_target(path).ok()??;
        if !active_targets.contains(&target) {
            return None;
        }
        ignored.push(IgnoredIncludeRoot {
            path: path.clone(),
            target: Some(target),
        });
    }
    Some(ignored)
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

/// Probe a compiler executable's `--version` output under `extra_env` to determine its driver kind.
#[must_use]
pub fn probe_driver_kind(
    compiler: &Path,
    msvc_mode: bool,
    extra_env: &[(&str, &OsStr)],
) -> Option<DriverKind> {
    detect_driver_kind(&driver_version(compiler, extra_env)?, msvc_mode)
}

fn driver_version(compiler: &Path, extra_env: &[(&str, &OsStr)]) -> Option<String> {
    let mut version_cmd = Command::new(compiler);
    version_cmd.arg("--version");
    apply_env(&mut version_cmd, extra_env);
    let version_out = version_cmd.output().ok()?;
    if !version_out.status.success() {
        return None;
    }
    let mut version = String::from_utf8_lossy(&version_out.stdout).into_owned();
    if !version_out.stderr.is_empty() {
        version.push('\n');
        version.push_str(&String::from_utf8_lossy(&version_out.stderr));
    }
    Some(version)
}

/// Parse system `#include <...>` search directories from GCC/Clang `-E -Wp,-v` stderr.
/// Clang probing on macOS also requires the typed driver arguments to interpret
/// framework annotations and verify that the report is complete.
#[must_use]
pub fn parse_include_search_dirs(stderr: &[u8]) -> Vec<PathBuf> {
    let text = String::from_utf8_lossy(stderr);
    let mut in_angle_list = false;
    let mut dirs = Vec::new();
    for line in text.lines() {
        if line == "#include <...> search starts here:" {
            in_angle_list = true;
            continue;
        }
        if !in_angle_list {
            continue;
        }
        if line == "End of search list." {
            break;
        }
        // Both drivers indent each path with one space. Any other whitespace
        // belongs to the path, including the space before a framework suffix.
        let path = line.strip_prefix(' ').unwrap_or(line);
        let cleaned = path.strip_suffix(" (framework directory)").unwrap_or(path);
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

    let Some(version) = driver_version(compiler, extra_env) else {
        return Ok(None);
    };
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

    if cfg!(target_os = "macos") && kind == DriverKind::Clang {
        let mut dry_run = Command::new(compiler);
        dry_run.args(["-###", "-E", "-x", "c", null_input]);
        apply_env(&mut dry_run, extra_env);
        let Ok(output) = dry_run.output() else {
            return Ok(None);
        };
        if !output.status.success() {
            return Ok(None);
        }
        let Some(search) = apple_include_search::parse(&output.stderr, &search_out.stderr) else {
            return Ok(None);
        };
        let Some(ignored_include_roots) = ignored_apple_roots(&search) else {
            return Ok(None);
        };
        return Ok(Some(DriverProbe {
            kind,
            compiler: compiler.to_path_buf(),
            extra_components,
            version,
            include_roots: search.active,
            ignored_include_roots,
            implicit_darwin_frameworks: search.implicit_darwin_frameworks,
            unsupported_include_roots: false,
        }));
    }

    let mut include_roots = Vec::new();
    let mut unsupported_include_roots = std::str::from_utf8(&search_out.stderr).is_err();
    for dir in parse_include_search_dirs(&search_out.stderr) {
        let directory = dir.is_dir();
        unsupported_include_roots |= !dir.is_absolute() || !directory;
        if directory && !include_roots.contains(&dir) {
            include_roots.push(dir);
        }
    }

    Ok(Some(DriverProbe {
        kind,
        compiler: compiler.to_path_buf(),
        extra_components,
        version,
        include_roots,
        ignored_include_roots: Vec::new(),
        implicit_darwin_frameworks: false,
        unsupported_include_roots,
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

fn env_lookup<'a>(extra_env: &'a [(&'a str, &'a OsStr)], target: &str) -> Option<&'a OsStr> {
    extra_env
        .iter()
        .rev()
        .find(|(key, _)| {
            if cfg!(windows) {
                key.eq_ignore_ascii_case(target)
            } else {
                *key == target
            }
        })
        .map(|(_, value)| *value)
}

/// Search for an executable next to `compiler`, on `PATH` (respecting `extra_env`),
/// or in fallback directories.
pub fn find_tool_near_compiler(
    compiler: &Path,
    names: &[&str],
    extra_env: &[(&str, &OsStr)],
    extra_dirs: &[&Path],
) -> Option<PathBuf> {
    if let Some(parent) = compiler.parent()
        && !parent.as_os_str().is_empty()
    {
        for name in names {
            let candidate = parent.join(name);
            if candidate.is_file() {
                return lexical_key(&candidate).ok().or(Some(candidate));
            }
        }
    }
    let path_value = env_lookup(extra_env, "PATH")
        .map(ToOwned::to_owned)
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    for dir in std::env::split_paths(&path_value) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return lexical_key(&candidate).ok().or(Some(candidate));
            }
        }
    }
    for dir in extra_dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return lexical_key(&candidate).ok().or(Some(candidate));
            }
        }
    }
    None
}

fn first_nonempty_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(ToOwned::to_owned)
}

fn matches_gnu_linker_output(combined: &str, kind: LinkerKind) -> Option<String> {
    let needle = kind.as_str();
    let lower = combined.to_ascii_lowercase();
    if !lower.contains(needle) {
        return None;
    }
    combined
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && line.to_ascii_lowercase().contains(needle))
        .map(ToOwned::to_owned)
        .or_else(|| first_nonempty_line(combined))
}

/// Locate an `lld-link` executable adjacent to `compiler`, on `PATH`, or in
/// the standard Windows LLVM installation directory.
#[must_use]
pub fn find_lld_link(compiler: &Path, extra_env: &[(&str, &OsStr)]) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["lld-link.exe"]
    } else {
        &["lld-link"]
    };
    let fallback: &[&Path] = if cfg!(windows) {
        &[Path::new(r"C:\Program Files\LLVM\bin")]
    } else {
        &[]
    };
    find_tool_near_compiler(compiler, names, extra_env, fallback)
}

/// Probe `lld-link` by invoking `--version` with `extra_env`.
#[must_use]
pub fn probe_lld_link(compiler: &Path, extra_env: &[(&str, &OsStr)]) -> Option<ResolvedLinker> {
    let executable = find_lld_link(compiler, extra_env)?;
    let mut command = Command::new(&executable);
    command.arg("--version");
    apply_env(&mut command, extra_env);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        combined.push('\n');
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    Some(ResolvedLinker {
        kind: LinkerKind::Lld,
        executable: Some(executable),
        version: first_nonempty_line(&combined),
    })
}

/// Probe whether `compiler` supports `-fuse-ld=<kind>` for GNU/Clang drivers.
#[must_use]
pub fn probe_gnu_linker(
    compiler: &Path,
    kind: LinkerKind,
    extra_env: &[(&str, &OsStr)],
) -> Option<ResolvedLinker> {
    if kind == LinkerKind::System {
        return Some(ResolvedLinker::default());
    }
    let flag = match kind {
        LinkerKind::System => unreachable!(),
        LinkerKind::Lld => "-fuse-ld=lld",
        LinkerKind::Mold => "-fuse-ld=mold",
    };
    let mut command = Command::new(compiler);
    command.args([flag, "-Wl,--version"]);
    apply_env(&mut command, extra_env);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        combined.push('\n');
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    let version = matches_gnu_linker_output(&combined, kind)?;
    let tool_names: &[&str] = match kind {
        LinkerKind::System => &[],
        LinkerKind::Lld if cfg!(windows) => &["ld.lld.exe", "lld.exe"],
        LinkerKind::Lld => &["ld.lld", "lld"],
        LinkerKind::Mold if cfg!(windows) => &["mold.exe"],
        LinkerKind::Mold => &["mold"],
    };
    let executable = find_tool_near_compiler(compiler, tool_names, extra_env, &[]);
    Some(ResolvedLinker {
        kind,
        executable,
        version: Some(version),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_apple_include_roots_must_stay_ignored() {
        let root = std::env::temp_dir().join(format!("zeo-apple-search-{}", std::process::id()));
        let active = root.join("headers");
        let missing = root.join("Library/Frameworks");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&active).unwrap();
        let mut search = apple_include_search::IncludeSearch {
            active: vec![active.clone()],
            missing: vec![missing.clone()],
            duplicates: vec![active.clone()],
            implicit_darwin_frameworks: true,
        };
        let ignored = ignored_apple_roots(&search).unwrap();
        assert!(ignored.iter().all(IgnoredIncludeRoot::valid));

        std::fs::create_dir_all(&missing).unwrap();
        assert!(!ignored[0].valid());
        assert!(ignored_apple_roots(&search).is_none());
        search.missing.clear();
        search.duplicates.push(missing);
        assert!(ignored_apple_roots(&search).is_none());

        std::fs::remove_dir_all(root).unwrap();
        assert!(!ignored[1].valid());
    }

    #[cfg(unix)]
    #[test]
    fn duplicate_apple_include_root_rejects_alias_retargeting() {
        use std::os::unix::fs::symlink;

        let root =
            std::env::temp_dir().join(format!("zeo-apple-search-alias-{}", std::process::id()));
        let first = root.join("first");
        let second = root.join("second");
        let alias = root.join("alias");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        symlink(&first, &alias).unwrap();
        let search = apple_include_search::IncludeSearch {
            active: vec![first, second.clone()],
            missing: Vec::new(),
            duplicates: vec![alias.clone()],
            implicit_darwin_frameworks: true,
        };
        let original = ignored_apple_roots(&search).unwrap();
        assert!(original[0].valid());

        std::fs::remove_file(&alias).unwrap();
        symlink(second, alias).unwrap();
        assert!(!original[0].valid());
        assert!(ignored_apple_roots(&search).unwrap()[0].valid());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_search_dirs_across_gcc_clang_and_macos() {
        let sample = concat!(
            "#include \"...\" search starts here:\n",
            "#include <...> search starts here:\r\n",
            " /usr/lib/gcc/x86_64-linux-gnu/11/include\n",
            " C:\\Program Files\\LLVM\\lib\\clang\\23\\include\r\n",
            " /Library/Frameworks (framework directory)\n",
            " /sdk/include \n",
            " /sdk/frameworks  (framework directory)\n",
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
                PathBuf::from("/sdk/include "),
                PathBuf::from("/sdk/frameworks "),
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

    #[test]
    fn linker_kind_and_probe_helpers_behave_consistently() {
        assert_eq!(LinkerKind::System.as_str(), "system");
        assert_eq!(LinkerKind::Lld.as_str(), "lld");
        assert_eq!(LinkerKind::Mold.as_str(), "mold");
        assert_eq!(
            matches_gnu_linker_output(
                "Ubuntu LLD 14.0.0 (compatible with GNU linkers)\n",
                LinkerKind::Lld
            ),
            Some("Ubuntu LLD 14.0.0 (compatible with GNU linkers)".into())
        );
        assert_eq!(
            matches_gnu_linker_output("GNU ld (GNU Binutils) 2.38\n", LinkerKind::Lld),
            None
        );
        assert_eq!(
            matches_gnu_linker_output("mold 2.31.0 (compatible with GNU ld)\n", LinkerKind::Mold),
            Some("mold 2.31.0 (compatible with GNU ld)".into())
        );
        assert_eq!(
            probe_gnu_linker(Path::new("cc"), LinkerKind::System, &[]),
            Some(ResolvedLinker::default())
        );
    }

    #[test]
    fn probes_driver_kind_from_compiler_binary() {
        assert_eq!(
            probe_driver_kind(Path::new("nonexistent-zeo-cc"), false, &[]),
            None
        );
        let clang = if cfg!(windows) {
            PathBuf::from(r"C:\Program Files\LLVM\bin\clang.exe")
        } else if cfg!(target_os = "macos") {
            let output = Command::new("xcrun")
                .args(["--find", "clang"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
        } else {
            PathBuf::from("/usr/bin/clang")
        };
        if clang.is_file() {
            assert_eq!(
                probe_driver_kind(&clang, false, &[]),
                Some(DriverKind::Clang)
            );
            let temp = std::env::temp_dir().join(format!(
                "zeo-probe-driver-{} {}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&temp).unwrap();
            let copied = temp.join(format!("custom-cc{}", std::env::consts::EXE_SUFFIX));
            #[cfg(target_os = "macos")]
            std::os::unix::fs::symlink(&clang, &copied).unwrap();
            #[cfg(not(target_os = "macos"))]
            std::fs::copy(&clang, &copied).unwrap();
            assert_eq!(
                probe_driver_kind(&copied, false, &[]),
                Some(DriverKind::Clang)
            );
            let _ = std::fs::remove_dir_all(&temp);
        }
        if cfg!(windows) {
            let clang_cl = Path::new(r"C:\Program Files\LLVM\bin\clang-cl.exe");
            if clang_cl.is_file() {
                assert_eq!(
                    probe_driver_kind(clang_cl, true, &[]),
                    Some(DriverKind::ClangCl)
                );
            }
        }
    }
}

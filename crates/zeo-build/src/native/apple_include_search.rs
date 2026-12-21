use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const FRAMEWORK: &str = " (framework directory)";
const SEARCH_START: &str =
    "#include \"...\" search starts here:\n#include <...> search starts here:\n";
const SEARCH_END: &str = "End of search list.\n";

pub(super) struct IncludeSearch {
    pub(super) active: Vec<PathBuf>,
    pub(super) missing: Vec<PathBuf>,
    pub(super) duplicates: Vec<PathBuf>,
    pub(super) implicit_darwin_frameworks: bool,
}

/// Read a quoted command printed by Clang's `-###`.
pub fn parse_clang_dry_run_args(command: &str) -> Option<Vec<String>> {
    if command.contains(['\r', '\n']) {
        return None;
    }
    let mut chars = command.chars().peekable();
    let mut args = Vec::new();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_whitespace() {
            continue;
        }
        if ch != '"' {
            return None;
        }
        let mut arg = String::new();
        loop {
            match chars.next()? {
                '"' => break,
                '\\' => arg.push(chars.next()?),
                ch => arg.push(ch),
            }
        }
        if chars.peek().is_some_and(|ch| !ch.is_ascii_whitespace()) {
            return None;
        }
        args.push(arg);
    }
    Some(args)
}

pub(super) fn parse(dry_run: &[u8], verbose: &[u8]) -> Option<IncludeSearch> {
    let dry_run = std::str::from_utf8(dry_run).ok()?;
    let dry_run = dry_run.strip_suffix('\n')?;
    let (heading, command) = dry_run.split_at(dry_run.find("\n \"")?);
    if heading
        .lines()
        .any(|line| line.starts_with("Configuration file:"))
    {
        return None;
    }
    let command = command.strip_prefix('\n')?;
    let args = parse_clang_dry_run_args(command)?;
    if args.get(1)?.as_str() != "-cc1" {
        return None;
    }
    let verbose = std::str::from_utf8(verbose).ok()?;
    if verbose.contains('\r') {
        return None;
    }
    let (declared, implicit_darwin_frameworks) = declared_paths(&args[2..], verbose)?;
    let (preamble, search) = verbose.split_once(SEARCH_START)?;
    if !preamble.is_empty() && !preamble.ends_with('\n') {
        return None;
    }

    // The verbose report defines the effective order. The typed driver
    // arguments define what each displayed spelling actually means.
    let mut unaccounted = declared.keys().map(String::as_str).collect::<BTreeSet<_>>();
    let mut active = Vec::new();
    for line in search.strip_suffix(SEARCH_END)?.lines() {
        let displayed = line.strip_prefix(' ')?;
        let path = declared.get(displayed)?.as_str();
        if !unaccounted.remove(displayed) {
            return None;
        }
        if !active.contains(&path) {
            active.push(path);
        }
    }
    let mut missing = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for line in preamble.lines() {
        let (quoted, ignored) =
            if let Some(path) = line.strip_prefix("ignoring nonexistent directory \"") {
                (path, &mut missing)
            } else if let Some(path) = line.strip_prefix("ignoring duplicate directory \"") {
                (path, &mut duplicates)
            } else {
                continue;
            };
        let path = quoted.strip_suffix('"')?;
        if !declared.values().any(|candidate| candidate == path) {
            return None;
        }
        let mut remaining = unaccounted
            .iter()
            .copied()
            .filter(|displayed| declared[*displayed] == path);
        if let Some(displayed) = remaining.next() {
            if remaining.next().is_some() {
                return None;
            }
            unaccounted.remove(displayed);
        }
        ignored.insert(path);
    }
    (unaccounted.is_empty() && !active.is_empty()).then(|| IncludeSearch {
        active: active.into_iter().map(PathBuf::from).collect(),
        missing: missing.into_iter().map(PathBuf::from).collect(),
        duplicates: duplicates.into_iter().map(PathBuf::from).collect(),
        implicit_darwin_frameworks,
    })
}

fn declared_paths(args: &[String], verbose: &str) -> Option<(BTreeMap<String, String>, bool)> {
    let mut paths = BTreeMap::new();
    let mut triple = "";
    let mut sysroot = "/";
    let mut standard_system_includes = true;
    let mut explicit_system_frameworks = false;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (path, framework) = match arg {
            "-I"
            | "-c-isystem"
            | "-isystem"
            | "-internal-isystem"
            | "-internal-externc-isystem"
            | "-idirafter" => (args.next()?, false),
            "-F" | "-iframework" => (args.next()?, true),
            "-internal-iframework" => {
                explicit_system_frameworks = true;
                (args.next()?, true)
            }
            "-triple" => {
                triple = args.next()?;
                continue;
            }
            "-isysroot" => {
                sysroot = args.next()?;
                continue;
            }
            "-nostdsysteminc" => {
                standard_system_includes = false;
                continue;
            }
            arg if arg.starts_with("-I") => (&arg[2..], false),
            arg if arg.starts_with("-F") => (&arg[2..], true),
            arg if arg.starts_with("-i") || arg == "-vfsoverlay" => return None,
            _ => continue,
        };
        declare(&mut paths, path, framework)?;
    }
    // Older Darwin frontends add these in cc1 rather than receiving
    // -internal-iframework arguments. The verbose report still has to account
    // for the default roots, including any that the frontend ignored.
    let implicit_darwin_frameworks = standard_system_includes
        && !explicit_system_frameworks
        && triple
            .split_once("-apple-")
            .is_some_and(|(_, os)| os.starts_with("macosx") || os.starts_with("darwin"));
    if implicit_darwin_frameworks {
        if !Path::new(sysroot).is_absolute() {
            return None;
        }
        let sysroot = sysroot.trim_end_matches('/');
        for relative in ["System/Library/Frameworks", "Library/Frameworks"] {
            declare(&mut paths, &format!("{sysroot}/{relative}"), true)?;
        }
        // Apple Clang can add this third default without a cc1 argument.
        // Other Darwin frontends report only the two framework directories.
        let subframeworks = format!("{sysroot}/System/Library/SubFrameworks");
        let spellings = [
            format!(" {subframeworks}{FRAMEWORK}"),
            format!("ignoring nonexistent directory \"{subframeworks}\""),
            format!("ignoring duplicate directory \"{subframeworks}\""),
        ];
        if verbose
            .lines()
            .any(|line| spellings.iter().any(|spelling| spelling == line))
        {
            declare(&mut paths, &subframeworks, true)?;
        }
    }
    Some((paths, implicit_darwin_frameworks))
}

fn declare(paths: &mut BTreeMap<String, String>, path: &str, framework: bool) -> Option<()> {
    if !Path::new(path).is_absolute() {
        return None;
    }
    let displayed = if framework {
        format!("{path}{FRAMEWORK}")
    } else {
        path.to_owned()
    };
    if paths.get(&displayed).is_some_and(|other| other != path) {
        return None;
    }
    paths.insert(displayed, path.to_owned());
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const SDK: &str = "C:/sdk";
    #[cfg(not(windows))]
    const SDK: &str = "/sdk";

    #[test]
    fn reconciles_legacy_darwin_frontend_framework_defaults() {
        let dry_run = format!(
            "Apple clang version 17\n (in-process)\n \"clang\" \"-cc1\" \
             \"-triple\" \"arm64-apple-macosx15.0.0\" \"-isysroot\" \"{SDK}\" \
             \"-internal-isystem\" \"{SDK}/usr/include\"\n"
        );
        let report = format!(
            "ignoring nonexistent directory \"{SDK}/Library/Frameworks\"\n{SEARCH_START} \
             {SDK}/usr/include\n {SDK}/System/Library/Frameworks (framework directory)\n{SEARCH_END}"
        );
        let search = parse(dry_run.as_bytes(), report.as_bytes()).unwrap();
        assert!(search.implicit_darwin_frameworks);
        assert_eq!(
            search.active,
            [
                PathBuf::from(format!("{SDK}/usr/include")),
                PathBuf::from(format!("{SDK}/System/Library/Frameworks")),
            ]
        );
        assert_eq!(
            search.missing,
            [PathBuf::from(format!("{SDK}/Library/Frameworks"))]
        );

        let unknown = report.replace("/System/Library/Frameworks", "/Other/Frameworks");
        assert!(parse(dry_run.as_bytes(), unknown.as_bytes()).is_none());
        let missing = report.split_once('\n').unwrap().1;
        assert!(parse(dry_run.as_bytes(), missing.as_bytes()).is_none());
        let foreign = dry_run.replace("arm64-apple-macosx15.0.0", "aarch64-unknown-linux-gnu");
        assert!(parse(foreign.as_bytes(), report.as_bytes()).is_none());
        let disabled = dry_run.replace("\"-isysroot\"", "\"-nostdsysteminc\" \"-isysroot\"");
        assert!(parse(disabled.as_bytes(), report.as_bytes()).is_none());

        let explicit = dry_run.replace(
            "\"-internal-isystem\"",
            &format!(
                "\"-internal-iframework\" \"{SDK}/System/Library/Frameworks\" \"-internal-isystem\""
            ),
        );
        assert!(
            !parse(explicit.as_bytes(), missing.as_bytes())
                .unwrap()
                .implicit_darwin_frameworks
        );
        assert!(parse(explicit.as_bytes(), report.as_bytes()).is_none());

        let literal = format!("{SDK}/System/Library/Frameworks{FRAMEWORK}");
        let ambiguous = dry_run.replace(
            "\"-internal-isystem\"",
            &format!("\"-I{literal}\" \"-internal-isystem\""),
        );
        assert!(parse(ambiguous.as_bytes(), report.as_bytes()).is_none());

        let ordinary = dry_run.replace(
            "\"-internal-isystem\"",
            &format!("\"-I{SDK}/System/Library/Frameworks\" \"-internal-isystem\""),
        );
        let unreported_framework = report.replace(FRAMEWORK, "");
        assert!(parse(ordinary.as_bytes(), unreported_framework.as_bytes()).is_none());
    }

    #[test]
    fn reconciles_apple_clang_subframeworks_with_literal_cpath() {
        let literal = format!("{SDK}/cpath{FRAMEWORK}");
        let dry_run = format!(
            "Apple clang version 17.0.0\n (in-process)\n \"clang\" \"-cc1\" \
             \"-triple\" \"arm64-apple-macosx15.0.0\" \"-isysroot\" \"{SDK}\" \"-I{literal}\"\n"
        );
        let report = format!(
            "ignoring nonexistent directory \"{SDK}/System/Library/SubFrameworks\"\n\
             ignoring nonexistent directory \"{SDK}/Library/Frameworks\"\n{SEARCH_START} \
             {literal}\n {SDK}/System/Library/Frameworks{FRAMEWORK}\n{SEARCH_END}"
        );
        let search = parse(dry_run.as_bytes(), report.as_bytes()).unwrap();
        assert_eq!(
            search.active,
            [
                PathBuf::from(literal),
                PathBuf::from(format!("{SDK}/System/Library/Frameworks"))
            ]
        );
        assert!(search.missing.contains(&PathBuf::from(format!(
            "{SDK}/System/Library/SubFrameworks"
        ))));
        let unexpected = report.replace("SubFrameworks", "OtherFrameworks");
        assert!(parse(dry_run.as_bytes(), unexpected.as_bytes()).is_none());
    }

    #[test]
    fn distinguishes_driver_directory_types_and_preserves_search_order() {
        let dry_run = format!(
            "Apple clang version 21\n \"clang\" \"-cc1\" \
             \"-I{SDK}/include (framework directory)\" \"-I{SDK}/include \" \
             \"-internal-iframework\" \"{SDK}/Frameworks\" \"-I{SDK}/missing\"\n"
        );
        let report = format!(
            "ignoring nonexistent directory \"{SDK}/missing\"\n{SEARCH_START} \
             {SDK}/include \n {SDK}/Frameworks (framework directory)\n \
             {SDK}/include (framework directory)\n{SEARCH_END}"
        );
        let search = parse(dry_run.as_bytes(), report.as_bytes()).unwrap();
        assert_eq!(
            search.active,
            [
                PathBuf::from(format!("{SDK}/include ")),
                PathBuf::from(format!("{SDK}/Frameworks")),
                PathBuf::from(format!("{SDK}/include (framework directory)")),
            ]
        );
        assert_eq!(search.missing, [PathBuf::from(format!("{SDK}/missing"))]);
    }

    #[test]
    fn rejects_duplicate_display_spellings_and_unaccounted_roots() {
        let report = format!("{SEARCH_START} {SDK}/root (framework directory)\n{SEARCH_END}");
        for options in [
            format!("\"-I{SDK}/root (framework directory)\" \"-F{SDK}/root\""),
            format!("\"-F{SDK}/root\" \"-I{SDK}/unreported\""),
            format!("\"-I{SDK}/root\""),
        ] {
            let dry_run = format!("Apple clang version 21\n \"clang\" \"-cc1\" {options}\n");
            assert!(parse(dry_run.as_bytes(), report.as_bytes()).is_none());
        }
        let dry_run = format!("Apple clang version 21\n \"clang\" \"-cc1\" \"-F{SDK}/root\"\n");
        assert!(parse(dry_run.as_bytes(), report.as_bytes()).is_some());
        assert!(parse(dry_run.as_bytes(), report.trim_end().as_bytes()).is_none());
        let repeated = format!(
            "{SEARCH_START} {SDK}/root (framework directory)\n \
             {SDK}/root (framework directory)\n{SEARCH_END}"
        );
        assert!(parse(dry_run.as_bytes(), repeated.as_bytes()).is_none());
    }

    #[test]
    fn rejects_line_delimiters_inside_directory_names() {
        for delimiter in ["\r", "\n"] {
            let dry_run = format!(
                "Apple clang version 21\n \"clang\" \"-cc1\" \"-I{SDK}/root{delimiter} {SDK}/other\"\n"
            );
            let report = format!("{SEARCH_START} {SDK}/root{delimiter} {SDK}/other\n{SEARCH_END}");
            assert!(parse(dry_run.as_bytes(), report.as_bytes()).is_none());
        }
        let dry_run = format!("Apple clang version 21\n \"clang\" \"-cc1\" \"-I{SDK}/root\"\n");
        let report = format!("{SEARCH_START} {SDK}/root\r\n{SEARCH_END}");
        assert!(parse(dry_run.as_bytes(), report.as_bytes()).is_none());
    }
}

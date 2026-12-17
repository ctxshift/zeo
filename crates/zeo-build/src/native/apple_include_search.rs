use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const FRAMEWORK: &str = " (framework directory)";
const SEARCH_START: &str =
    "#include \"...\" search starts here:\n#include <...> search starts here:\n";
const SEARCH_END: &str = "End of search list.\n";

pub(super) struct IncludeSearch {
    pub(super) active: Vec<PathBuf>,
    pub(super) ignored: Vec<PathBuf>,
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
    let declared = declared_paths(&args[2..])?;
    let verbose = std::str::from_utf8(verbose).ok()?;
    if verbose.contains('\r') {
        return None;
    }
    let (preamble, search) = verbose.split_once(SEARCH_START)?;
    if !preamble.is_empty() && !preamble.ends_with('\n') {
        return None;
    }

    // The verbose report defines the effective order. The typed driver
    // arguments define what each displayed spelling actually means.
    let mut unaccounted = declared.values().copied().collect::<BTreeSet<_>>();
    let mut active = Vec::new();
    let mut seen = BTreeSet::new();
    for line in search.strip_suffix(SEARCH_END)?.lines() {
        if !seen.insert(line) {
            return None;
        }
        let path = *declared.get(line.strip_prefix(' ')?)?;
        unaccounted.remove(path);
        if !active.contains(&path) {
            active.push(path);
        }
    }
    let mut ignored = BTreeSet::new();
    for line in preamble.lines() {
        if let Some(quoted) = line
            .strip_prefix("ignoring nonexistent directory \"")
            .or_else(|| line.strip_prefix("ignoring duplicate directory \""))
        {
            let path = quoted.strip_suffix('"')?;
            if !declared.values().any(|candidate| *candidate == path) {
                return None;
            }
            unaccounted.remove(path);
            ignored.insert(path);
        }
    }
    (unaccounted.is_empty() && !active.is_empty()).then(|| IncludeSearch {
        active: active.into_iter().map(PathBuf::from).collect(),
        ignored: ignored.into_iter().map(PathBuf::from).collect(),
    })
}

fn declared_paths(args: &[String]) -> Option<BTreeMap<String, &str>> {
    let mut paths = BTreeMap::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (path, framework) = match arg {
            "-I"
            | "-c-isystem"
            | "-isystem"
            | "-internal-isystem"
            | "-internal-externc-isystem"
            | "-idirafter" => (args.next()?, false),
            "-F" | "-iframework" | "-internal-iframework" => (args.next()?, true),
            "-isysroot" => {
                args.next()?;
                continue;
            }
            arg if arg.starts_with("-I") => (&arg[2..], false),
            arg if arg.starts_with("-F") => (&arg[2..], true),
            arg if arg.starts_with("-i") || arg == "-vfsoverlay" => return None,
            _ => continue,
        };
        if !Path::new(path).is_absolute() {
            return None;
        }
        let displayed = if framework {
            format!("{path}{FRAMEWORK}")
        } else {
            path.to_owned()
        };
        if paths
            .insert(displayed, path)
            .is_some_and(|other| other != path)
        {
            return None;
        }
    }
    Some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const SDK: &str = "C:/sdk";
    #[cfg(not(windows))]
    const SDK: &str = "/sdk";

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
        assert_eq!(search.ignored, [PathBuf::from(format!("{SDK}/missing"))]);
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

use super::exec::{canonical, identity};
use super::{FileDependency, PathIdentity, SearchResolution};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(test)]
#[derive(Default)]
pub(super) struct IncludeTrace {
    pub(super) includes: BTreeSet<LiteralInclude>,
    pub(super) bindings: BTreeMap<(String, usize), IncludeBinding>,
}

#[cfg(test)]
#[derive(Clone, Eq, PartialEq)]
pub(super) struct IncludeBinding {
    pub(super) selected: PathBuf,
    pub(super) selected_marker: String,
    pub(super) quoted_directories: Vec<PathBuf>,
}

#[cfg(test)]
struct TraceFrame {
    path: PathBuf,
    marker: String,
}

#[cfg(test)]
fn marker_key(value: &str) -> String {
    if cfg!(windows) {
        let value = value.replace('/', "\\").to_ascii_lowercase();
        if let Some(value) = value.strip_prefix("\\\\?\\unc\\") {
            format!("\\\\{value}")
        } else {
            value.strip_prefix("\\\\?\\").unwrap_or(&value).to_owned()
        }
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
fn path_marker_key(path: &Path) -> Result<String, String> {
    let path = canonical(path)?;
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not Unicode", path.display()))?;
    Ok(marker_key(text))
}

#[cfg(test)]
pub(super) fn lexical_marker_key(path: &Path) -> Result<String, String> {
    let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not Unicode", path.display()))?;
    Ok(marker_key(text))
}

#[cfg(test)]
fn parse_output_marker(line: &str) -> Result<Option<(usize, String)>, String> {
    let line = line.trim_start();
    let Some(marker) = line.strip_prefix("#line") else {
        return Ok(None);
    };
    if !marker.starts_with(char::is_whitespace) {
        return Ok(None);
    }
    let marker = marker.trim_start();
    let digits = marker.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return Err("MSVC preprocessor emitted a malformed line marker".into());
    }
    let next_line = marker[..digits]
        .parse::<usize>()
        .map_err(|_| "MSVC preprocessor emitted an invalid line number")?;
    let encoded = marker[digits..].trim_start();
    let value = serde_json::from_str::<String>(encoded)
        .map_err(|_| "MSVC preprocessor emitted an invalid marker path")?;
    Ok(Some((next_line, marker_key(&value))))
}

#[cfg(test)]
pub(super) fn include_trace(
    path: &Path,
    source: &Path,
    dependencies: &BTreeSet<PathBuf>,
) -> Result<IncludeTrace, String> {
    let source_input = source.to_owned();
    let source = canonical(&source_input)?;
    let dependency_inputs = dependencies
        .iter()
        .map(|path| Ok((path.clone(), canonical(path)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let dependencies = dependency_inputs
        .iter()
        .map(|(_, target)| target.clone())
        .collect::<BTreeSet<_>>();
    let mut owners = BTreeMap::<String, PathBuf>::new();
    let mut trace = IncludeTrace::default();
    for (input, physical) in std::iter::once((&source_input, &source)).chain(
        dependency_inputs
            .iter()
            .map(|(input, target)| (input, target)),
    ) {
        let scan = scan_includes(input)?;
        let lexical = lexical_marker_key(input)?;
        if owners
            .insert(lexical, physical.clone())
            .is_some_and(|old| old != *physical)
        {
            return Err("MSVC line-marker name refers to multiple inputs".into());
        }
        for name in scan.marker_names {
            if owners
                .insert(name, physical.clone())
                .is_some_and(|old| old != *physical)
            {
                return Err("MSVC line-marker name refers to multiple inputs".into());
            }
        }
        trace.includes.extend(scan.includes);
    }
    let sites = trace
        .includes
        .iter()
        .map(|include| {
            (
                (include.marker_origin.clone(), include.marker_line),
                include,
            )
        })
        .collect::<BTreeMap<_, _>>();
    if sites.len() != trace.includes.len() {
        return Err("multiple literal includes share one MSVC line-marker coordinate".into());
    }

    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut stack = Vec::<TraceFrame>::new();
    let mut seen = BTreeSet::new();
    let mut markers = 0;
    for line in text.lines() {
        let Some((next_line, name)) = parse_output_marker(line)? else {
            if stack.is_empty() && !line.trim().is_empty() {
                return Err("MSVC preprocessor emitted content before its source marker".into());
            }
            continue;
        };
        markers += 1;
        let owner = owners
            .get(&name)
            .ok_or_else(|| format!("MSVC emitted an unrecognized line-marker path {name:?}"))?;
        if stack.is_empty() {
            if owner != &source {
                return Err("MSVC preprocessor trace did not start in the source file".into());
            }
            stack.push(TraceFrame {
                path: owner.clone(),
                marker: name,
            });
            continue;
        }
        if stack.last().is_some_and(|frame| frame.path == *owner) {
            continue;
        }
        if stack.len() >= 2
            && stack
                .get(stack.len() - 2)
                .is_some_and(|frame| frame.path == *owner)
        {
            let selected = stack.pop().unwrap();
            if next_line == 0 {
                return Err("MSVC preprocessor emitted a zero return line".into());
            }
            let coordinate = (name.clone(), next_line - 1);
            let include = sites.get(&coordinate).ok_or_else(|| {
                "MSVC include return could not be bound to a literal include site".to_owned()
            })?;
            if include.origin != *owner {
                return Err("MSVC include return was bound to the wrong physical input".into());
            }
            let quoted_directories = stack
                .iter()
                .rev()
                .filter_map(|frame| frame.path.parent().map(Path::to_path_buf))
                .collect();
            let binding = IncludeBinding {
                selected: selected.path,
                selected_marker: selected.marker,
                quoted_directories,
            };
            if trace
                .bindings
                .insert(coordinate, binding.clone())
                .is_some_and(|old| old != binding)
            {
                return Err("one literal include site selected multiple inputs".into());
            }
            continue;
        }
        if stack.iter().any(|frame| frame.path == *owner) || !dependencies.contains(owner) {
            return Err("MSVC preprocessor trace has an unsupported file transition".into());
        }
        seen.insert(owner.clone());
        stack.push(TraceFrame {
            path: owner.clone(),
            marker: name,
        });
    }
    if markers == 0 || stack.len() != 1 || stack[0].path != source || seen != dependencies {
        return Err("MSVC preprocessor trace is partial or incomplete".into());
    }
    Ok(trace)
}

#[cfg(test)]
pub(super) fn include_absence_witnesses(
    files: &[FileDependency],
    roots: &[PathIdentity],
    source: &Path,
    trace: Option<&IncludeTrace>,
) -> Result<Vec<PathBuf>, String> {
    let mut directories = BTreeSet::new();
    let source = identity(source)?;
    if let Some(parent) = source.path.parent() {
        directories.insert(parent.to_owned());
    }
    for file in files {
        if let Some(parent) = file.path.parent() {
            directories.insert(parent.to_owned());
        }
    }

    let includes = if let Some(trace) = trace {
        trace.includes.clone()
    } else {
        let mut includes = literal_includes(&source.path)?;
        for file in files {
            includes.extend(literal_includes(&file.path)?);
        }
        includes
    };

    let selected = files
        .iter()
        .map(super::FileDependency::identity)
        .collect::<BTreeSet<_>>();
    let mut absent = BTreeSet::<PathBuf>::new();
    for include in &includes {
        let relative = &include.path;
        let binding = trace.and_then(|trace| {
            trace
                .bindings
                .get(&(include.marker_origin.clone(), include.marker_line))
        });
        let local_candidates = if relative.is_absolute() {
            vec![normalize_path(relative)?]
        } else if include.quoted {
            let candidate_directories = binding.map_or_else(
                || directories.iter().collect(),
                |binding| binding.quoted_directories.iter().collect::<Vec<_>>(),
            );
            candidate_directories
                .into_iter()
                .map(|directory| normalize_path(&directory.join(relative)))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            Vec::new()
        };
        let root_candidates = if relative.is_absolute() {
            Vec::new()
        } else {
            roots
                .iter()
                .map(|root| normalize_path(&root.path.join(relative)))
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut first_candidate = None;
        for candidate in local_candidates.iter().chain(&root_candidates) {
            match std::fs::metadata(candidate) {
                Ok(metadata) if metadata.is_file() => {
                    let candidate = identity(candidate)?;
                    first_candidate.get_or_insert(candidate);
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("{}: {error}", candidate.display())),
            }
        }
        if let Some(binding) = binding {
            let binding_identity = identity(&binding.selected)?;
            let binding_matches_candidate = first_candidate.as_ref().is_some_and(|candidate| {
                binding_identity.target == candidate.target
                    && lexical_marker_key(&candidate.path)
                        .is_ok_and(|marker| marker == binding.selected_marker)
            });
            if !selected
                .iter()
                .any(|selected| selected.target == binding_identity.target)
                || !binding_matches_candidate
            {
                return Err(format!(
                    "literal include {} at {}:{} selected {} outside its proven search candidates",
                    relative.display(),
                    include.origin.display(),
                    include.marker_line,
                    binding_identity.path.display(),
                ));
            }
        } else {
            // A site can be active without a transition when include guards or
            // pragma once suppress a file that was already read. The spelling
            // can also have been rewritten by include_alias. Do not infer that
            // an unbound site is inactive: witness every possible earlier
            // resolution of every reported input below.
            if let Some(trace) = trace {
                let bases = unbound_include_bases(include, trace, files, roots, &source)?;
                absent.extend(alias_target_absence_witnesses(files, &bases)?);
            }
        }
        for candidate in local_candidates {
            match std::fs::metadata(&candidate) {
                Ok(metadata) if metadata.is_file() => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    absent.insert(candidate);
                }
                Ok(_) => {
                    // A directory, broken alias, or other non-file at an earlier
                    // candidate can later become a regular file and shadow the
                    // captured selection just as a currently absent path can.
                    absent.insert(candidate);
                }
                Err(error) => return Err(format!("{}: {error}", candidate.display())),
            }
        }
    }
    Ok(absent.into_iter().collect())
}

#[cfg(test)]
fn unbound_include_bases(
    include: &LiteralInclude,
    trace: &IncludeTrace,
    files: &[FileDependency],
    roots: &[PathIdentity],
    source: &PathIdentity,
) -> Result<BTreeSet<PathBuf>, String> {
    let mut physical = BTreeSet::new();
    if include.quoted {
        if let Some(parent) = include.origin.parent() {
            physical.insert(parent.to_owned());
        }
        for binding in trace.bindings.values() {
            if canonical(&binding.selected)? == include.origin {
                physical.extend(binding.quoted_directories.iter().cloned());
            }
        }
    }
    physical.extend(
        roots
            .iter()
            .flat_map(|root| [root.path.clone(), root.target.clone()]),
    );

    // Line markers identify physical files. Preserve every lexical directory
    // spelling reported for those files as well, so a junction/root alias is
    // validated at the path that MSVC actually searched.
    let mut aliases = BTreeMap::<PathBuf, BTreeSet<PathBuf>>::new();
    for identity in
        std::iter::once(source.clone()).chain(files.iter().map(FileDependency::identity))
    {
        let Some(target_parent) = identity.target.parent() else {
            continue;
        };
        let paths = aliases.entry(target_parent.to_owned()).or_default();
        paths.insert(target_parent.to_owned());
        if let Some(path_parent) = identity.path.parent() {
            paths.insert(path_parent.to_owned());
        }
    }
    let mut bases = BTreeSet::new();
    for directory in physical {
        let target = canonical(&directory).unwrap_or_else(|_| directory.clone());
        bases.insert(directory);
        bases.insert(target.clone());
        if let Some(paths) = aliases.get(&target) {
            bases.extend(paths.iter().cloned());
        }
    }
    Ok(bases)
}

#[cfg(test)]
fn alias_target_absence_witnesses(
    files: &[FileDependency],
    bases: &BTreeSet<PathBuf>,
) -> Result<BTreeSet<PathBuf>, String> {
    let mut relatives = BTreeSet::new();
    for file in files {
        for selected in [&file.path, &file.target] {
            for base in bases {
                if let Some(relative) = relative_path(base, selected)?
                    && !relative.as_os_str().is_empty()
                {
                    relatives.insert(relative);
                }
            }
        }
    }

    let mut absent = BTreeSet::new();
    for base in bases {
        for relative in &relatives {
            let candidate = normalize_search_candidate(&base.join(relative))?;
            match std::fs::metadata(&candidate) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => {
                    absent.insert(candidate);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    absent.insert(candidate);
                }
                Err(error) => return Err(format!("{}: {error}", candidate.display())),
            }
        }
    }
    Ok(absent)
}

#[cfg(test)]
fn normalize_search_candidate(path: &Path) -> Result<PathBuf, String> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if normalized.file_name().is_some() {
                    normalized.pop();
                } else if !normalized.has_root() {
                    return Err(format!(
                        "{} has unanchored parent traversal; resolution is unproven",
                        path.display()
                    ));
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    Ok(normalized)
}

#[cfg(test)]
fn relative_path(base: &Path, selected: &Path) -> Result<Option<PathBuf>, String> {
    let base = std::path::absolute(base).map_err(|e| format!("{}: {e}", base.display()))?;
    let selected =
        std::path::absolute(selected).map_err(|e| format!("{}: {e}", selected.display()))?;
    let base = base.components().collect::<Vec<_>>();
    let selected = selected.components().collect::<Vec<_>>();
    let same = |left: &std::path::Component<'_>, right: &std::path::Component<'_>| {
        if cfg!(windows) {
            left.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
        } else {
            left == right
        }
    };
    let common = base
        .iter()
        .zip(&selected)
        .take_while(|(left, right)| same(left, right))
        .count();
    if common == 0
        || base[common..].iter().any(|component| {
            !matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
        || selected[common..].iter().any(|component| {
            matches!(
                component,
                std::path::Component::Prefix(_) | std::path::Component::RootDir
            )
        })
    {
        return Ok(None);
    }
    let mut relative = PathBuf::new();
    for component in &base[common..] {
        if matches!(component, std::path::Component::Normal(_)) {
            relative.push("..");
        }
    }
    for component in &selected[common..] {
        relative.push(component.as_os_str());
    }
    Ok(Some(relative))
}

pub(super) fn normalize_path(path: &Path) -> Result<PathBuf, String> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if normalized.file_name().is_none() || !normalized.pop() {
                    return Err(format!(
                        "{} escapes the include search root; resolution is unproven",
                        path.display()
                    ));
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    Ok(normalized)
}

const SPECIAL_DIRECTIVE_IDENTS: [&str; 5] = [
    "__has_include",
    "__has_include_next",
    "__pragma",
    "_Pragma",
    "include_alias",
];

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct StaticInclude {
    pub(super) quoted: bool,
    pub(super) path: PathBuf,
}

#[derive(Clone, Debug)]
pub(super) struct PastePattern {
    first_fixed: Option<String>,
    last_fixed: Option<String>,
    fixed_parts: Vec<String>,
}

impl PastePattern {
    fn can_match(&self, target: &str) -> bool {
        if let Some(prefix) = &self.first_fixed
            && !target.starts_with(prefix.as_str())
        {
            return false;
        }
        if let Some(suffix) = &self.last_fixed
            && !target.ends_with(suffix.as_str())
        {
            return false;
        }
        let mut cursor = 0;
        for part in &self.fixed_parts {
            let Some(pos) = target[cursor..].find(part.as_str()) else {
                return false;
            };
            cursor += pos + part.len();
        }
        true
    }
}

#[derive(Clone, Debug)]
pub(super) enum FileStaticAnalysis {
    Dynamic,
    Static {
        includes: Vec<StaticInclude>,
        direct_tainted_macros: BTreeSet<String>,
        paste_chains: Vec<(String, PastePattern)>,
        macro_refs: Vec<(String, BTreeSet<String>)>,
        used_idents: BTreeSet<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PpTokenKind {
    Hash,
    Paste,
    Ident(String),
    StringLit(String),
    CharLit,
    LParen,
    RParen,
    Comma,
    Other(String),
}

#[derive(Clone, Debug)]
struct PpToken {
    kind: PpTokenKind,
    adjacent_prev: bool,
}

pub(super) fn analyze_file(path: &Path) -> Result<FileStaticAnalysis, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(FileStaticAnalysis::Dynamic);
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let spliced = join_line_splices(text);
    Ok(analyze_spliced(spliced.as_bytes()))
}

fn join_line_splices(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            if index + 1 < bytes.len() && bytes[index + 1] == b'\n' {
                index += 2;
                continue;
            }
            if index + 2 < bytes.len() && bytes[index + 1] == b'\r' && bytes[index + 2] == b'\n' {
                index += 3;
                continue;
            }
        }
        if bytes[index] == b'\r' {
            if index + 1 < bytes.len() && bytes[index + 1] == b'\n' {
                out.push(b'\n');
                index += 2;
                continue;
            }
            out.push(b'\n');
            index += 1;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out).expect("line-spliced UTF-8 remains valid")
}

fn is_trigraph_start(bytes: &[u8], index: usize) -> bool {
    index + 2 < bytes.len()
        && bytes[index] == b'?'
        && bytes[index + 1] == b'?'
        && matches!(
            bytes[index + 2],
            b'=' | b'/' | b'\'' | b'(' | b')' | b'!' | b'<' | b'>' | b'-'
        )
}

fn skip_ws_and_comments(
    bytes: &[u8],
    mut index: usize,
    in_block_comment: &mut bool,
) -> Result<(usize, bool), String> {
    let mut skipped = false;
    loop {
        if *in_block_comment {
            skipped = true;
            if let Some(rel) = bytes[index..].windows(2).position(|w| w == b"*/") {
                index += rel + 2;
                *in_block_comment = false;
                continue;
            }
            return Err("unterminated block comment".into());
        }
        if index < bytes.len() && matches!(bytes[index], b' ' | b'\t' | b'\x0b' | b'\x0c') {
            skipped = true;
            index += 1;
            continue;
        }
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'*' {
            *in_block_comment = true;
            skipped = true;
            index += 2;
            continue;
        }
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'/' {
            skipped = true;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            break;
        }
        break;
    }
    Ok((index, skipped))
}

fn normalize_static_include(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let path = Path::new(raw);
    if !path.is_absolute()
        && path.components().any(|component| {
            matches!(
                component,
                std::path::Component::Prefix(_) | std::path::Component::RootDir
            )
        })
    {
        return None;
    }
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        if !matches!(component, std::path::Component::CurDir) {
            normalized.push(component.as_os_str());
        }
    }
    if normalized.as_os_str().is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn scan_string_literal(bytes: &[u8], mut index: usize) -> (Option<String>, usize) {
    let start = index + 1;
    index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            return (None, index);
        }
        if byte == b'"' {
            let value = std::str::from_utf8(&bytes[start..index])
                .ok()
                .map(str::to_owned);
            return (value, index + 1);
        }
        if byte == b'\\' && index + 1 < bytes.len() {
            index += 2;
            continue;
        }
        index += 1;
    }
    (None, index)
}

fn scan_char_literal(bytes: &[u8], mut index: usize) -> usize {
    index += 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            return index;
        }
        if byte == b'\'' {
            return index + 1;
        }
        if byte == b'\\' && index + 1 < bytes.len() {
            index += 2;
            continue;
        }
        index += 1;
    }
    index
}

fn parse_include_rest(bytes: &[u8], mut index: usize) -> (Option<StaticInclude>, usize) {
    let mut in_block = false;
    let Ok((next, _)) = skip_ws_and_comments(bytes, index, &mut in_block) else {
        return (None, bytes.len());
    };
    index = next;
    if index >= bytes.len() || bytes[index] == b'\n' {
        return (None, index);
    }
    let (quoted, raw, after) = if bytes[index] == b'"' {
        let start = index + 1;
        let mut cursor = start;
        while cursor < bytes.len() && bytes[cursor] != b'"' && bytes[cursor] != b'\n' {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'"' {
            return (None, cursor);
        }
        let Ok(raw) = std::str::from_utf8(&bytes[start..cursor]) else {
            return (None, cursor + 1);
        };
        (true, raw.to_owned(), cursor + 1)
    } else if bytes[index] == b'<' {
        let start = index + 1;
        let mut cursor = start;
        while cursor < bytes.len() && bytes[cursor] != b'>' && bytes[cursor] != b'\n' {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'>' {
            return (None, cursor);
        }
        let Ok(raw) = std::str::from_utf8(&bytes[start..cursor]) else {
            return (None, cursor + 1);
        };
        (false, raw.to_owned(), cursor + 1)
    } else {
        while index < bytes.len() && bytes[index] != b'\n' {
            index += 1;
        }
        return (None, index);
    };
    let Ok((tail, _)) = skip_ws_and_comments(bytes, after, &mut in_block) else {
        return (None, bytes.len());
    };
    if tail < bytes.len() && bytes[tail] != b'\n' {
        let mut skip = tail;
        while skip < bytes.len() && bytes[skip] != b'\n' {
            skip += 1;
        }
        return (None, skip);
    }
    (
        normalize_static_include(&raw).map(|path| StaticInclude { quoted, path }),
        tail,
    )
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn scan_pp_number(bytes: &[u8], mut index: usize) -> (String, usize) {
    let start = index;
    if bytes[index] == b'.' {
        index += 1;
    }
    while index < bytes.len() {
        let byte = bytes[index];
        if matches!(byte, b'e' | b'E' | b'p' | b'P')
            && index + 1 < bytes.len()
            && matches!(bytes[index + 1], b'+' | b'-')
        {
            index += 2;
            continue;
        }
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$' | b'\'') {
            index += 1;
            continue;
        }
        break;
    }
    let slice = std::str::from_utf8(&bytes[start..index]).unwrap_or("");
    (slice.to_string(), index)
}

fn string_prefix_len(bytes: &[u8], index: usize) -> Option<usize> {
    if index + 1 < bytes.len()
        && matches!(bytes[index], b'L' | b'u' | b'U')
        && matches!(bytes[index + 1], b'"' | b'\'')
    {
        return Some(1);
    }
    if index + 2 < bytes.len()
        && bytes[index] == b'u'
        && bytes[index + 1] == b'8'
        && matches!(bytes[index + 2], b'"' | b'\'')
    {
        return Some(2);
    }
    None
}

fn decode_pragma_string(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next()? {
                escaped @ ('\\' | '"' | '\'' | '?') => out.push(escaped),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                _ => return None,
            }
            continue;
        }
        out.push(ch);
    }
    Some(out)
}

fn is_special_ident(ident: &str) -> bool {
    matches!(
        ident,
        "__has_include" | "__has_include_next" | "include_alias"
    )
}

fn check_pragma_call(
    tokens: &[PpToken],
    index: usize,
    params: Option<&BTreeSet<String>>,
    used: &mut BTreeSet<String>,
) -> Option<usize> {
    let PpTokenKind::Ident(ref name) = tokens[index].kind else {
        return None;
    };
    if name == "_Pragma" {
        if index + 3 >= tokens.len()
            || tokens[index + 1].kind != PpTokenKind::LParen
            || tokens[index + 3].kind != PpTokenKind::RParen
        {
            return None;
        }
        let PpTokenKind::StringLit(ref raw) = tokens[index + 2].kind else {
            return None;
        };
        let decoded = decode_pragma_string(raw)?;
        if decoded.contains("include_alias") {
            return None;
        }
        return Some(index + 4);
    }
    if name == "__pragma" {
        if index + 1 >= tokens.len() || tokens[index + 1].kind != PpTokenKind::LParen {
            return None;
        }
        let mut depth = 1usize;
        let mut cursor = index + 2;
        while cursor < tokens.len() && depth > 0 {
            match tokens[cursor].kind {
                PpTokenKind::LParen => depth += 1,
                PpTokenKind::RParen => depth -= 1,
                _ => {}
            }
            cursor += 1;
        }
        if depth != 0 {
            return None;
        }
        let inner = &tokens[index + 2..cursor - 1];
        let Some(PpToken {
            kind: PpTokenKind::Ident(first),
            ..
        }) = inner.first()
        else {
            return None;
        };
        if is_special_ident(first)
            || params.is_some_and(|p| p.contains(first))
            || inner.iter().any(|tok| match &tok.kind {
                PpTokenKind::Paste => true,
                PpTokenKind::Ident(id) => {
                    is_special_ident(id) || id == "_Pragma" || id == "__pragma"
                }
                _ => false,
            })
        {
            return None;
        }
        for tok in inner {
            if let PpTokenKind::Ident(id) = &tok.kind
                && !params.is_some_and(|p| p.contains(id))
            {
                used.insert(id.clone());
            }
        }
        return Some(cursor);
    }
    Some(index + 1)
}

fn scan_non_define_tokens(
    tokens: &[PpToken],
    is_if_expr: bool,
    used: &mut BTreeSet<String>,
) -> bool {
    let mut index = 0;
    let mut skip_defined_operand = false;
    while index < tokens.len() {
        match &tokens[index].kind {
            PpTokenKind::Paste => return false,
            PpTokenKind::Ident(id) => {
                if is_special_ident(id) {
                    return false;
                }
                if id == "_Pragma" || id == "__pragma" {
                    let Some(next) = check_pragma_call(tokens, index, None, used) else {
                        return false;
                    };
                    index = next;
                    skip_defined_operand = false;
                    continue;
                }
                if is_if_expr && id == "defined" {
                    skip_defined_operand = true;
                    index += 1;
                    continue;
                }
                if skip_defined_operand {
                    skip_defined_operand = false;
                    index += 1;
                    continue;
                }
                used.insert(id.clone());
            }
            PpTokenKind::LParen if skip_defined_operand => {}
            _ => {
                skip_defined_operand = false;
            }
        }
        index += 1;
    }
    true
}

fn fixed_paste_text<'a>(token: &'a PpToken, params: &BTreeSet<String>) -> Option<&'a str> {
    match &token.kind {
        PpTokenKind::Ident(id) if !params.contains(id) => Some(id.as_str()),
        PpTokenKind::Other(text) if !text.is_empty() => Some(text.as_str()),
        _ => None,
    }
}

fn paste_chain_pattern(chain: &[&PpToken], params: &BTreeSet<String>) -> Option<PastePattern> {
    if chain
        .first()
        .is_some_and(|tok| tok.kind == PpTokenKind::Comma)
    {
        return None;
    }
    let first_fixed = chain
        .first()
        .and_then(|tok| fixed_paste_text(tok, params))
        .map(str::to_owned);
    let last_fixed = chain
        .last()
        .and_then(|tok| fixed_paste_text(tok, params))
        .map(str::to_owned);
    let fixed_parts = chain
        .iter()
        .filter_map(|tok| fixed_paste_text(tok, params).map(str::to_owned))
        .collect();
    Some(PastePattern {
        first_fixed,
        last_fixed,
        fixed_parts,
    })
}

fn parse_macro_params(rest: &[PpToken]) -> Option<(BTreeSet<String>, usize)> {
    let mut params = BTreeSet::new();
    let mut body_start = 1;
    if rest
        .get(1)
        .is_some_and(|tok| tok.kind == PpTokenKind::LParen && tok.adjacent_prev)
    {
        let mut cursor = 2;
        while cursor < rest.len() {
            match &rest[cursor].kind {
                PpTokenKind::RParen => {
                    body_start = cursor + 1;
                    break;
                }
                PpTokenKind::Ident(param) => {
                    params.insert(param.clone());
                }
                PpTokenKind::Other(dots) if dots == "..." => {
                    params.insert("__VA_ARGS__".into());
                }
                PpTokenKind::Comma => {}
                _ => return None,
            }
            cursor += 1;
        }
        if body_start == 1 {
            return None;
        }
    }
    Some((params, body_start))
}

fn analyze_define(
    rest: &[PpToken],
    direct_tainted: &mut BTreeSet<String>,
    paste_chains: &mut Vec<(String, PastePattern)>,
    macro_refs: &mut Vec<(String, BTreeSet<String>)>,
) -> bool {
    let Some(PpToken {
        kind: PpTokenKind::Ident(name),
        ..
    }) = rest.first()
    else {
        return false;
    };
    if is_special_ident(name) {
        return false;
    }
    let Some((params, body_start)) = parse_macro_params(rest) else {
        return false;
    };
    let body = &rest[body_start..];
    let mut refs = BTreeSet::new();
    let mut i = 0;
    while i < body.len() {
        if let PpTokenKind::Ident(id) = &body[i].kind {
            if is_special_ident(id) {
                return false;
            }
            if id == "_Pragma" || id == "__pragma" {
                let Some(next) = check_pragma_call(body, i, Some(&params), &mut refs) else {
                    return false;
                };
                i = next;
                continue;
            }
            if !params.contains(id) {
                refs.insert(id.clone());
            }
        }
        i += 1;
    }
    let mut k = 0;
    let mut tainted = false;
    while k < body.len() {
        if k + 2 < body.len() && body[k + 1].kind == PpTokenKind::Paste {
            let mut chain = vec![&body[k], &body[k + 2]];
            k += 2;
            while k + 2 < body.len() && body[k + 1].kind == PpTokenKind::Paste {
                chain.push(&body[k + 2]);
                k += 2;
            }
            if let Some(pattern) = paste_chain_pattern(&chain, &params) {
                paste_chains.push((name.clone(), pattern));
            }
            k += 1;
        } else if body[k].kind == PpTokenKind::Paste {
            tainted = true;
            k += 1;
        } else {
            k += 1;
        }
    }
    if tainted {
        direct_tainted.insert(name.clone());
    }
    if !refs.is_empty() {
        macro_refs.push((name.clone(), refs));
    }
    true
}

enum ScannedStep {
    Token(PpTokenKind),
    IncludeDirective(StaticInclude),
}

fn scan_next_token(
    bytes: &[u8],
    index: usize,
    in_include_head: bool,
) -> Option<(ScannedStep, usize)> {
    if let Some(plen) = string_prefix_len(bytes, index) {
        let pos = index + plen;
        if bytes[pos] == b'"' {
            let (lit, next_idx) = scan_string_literal(bytes, pos);
            return Some((ScannedStep::Token(PpTokenKind::StringLit(lit?)), next_idx));
        }
        return Some((
            ScannedStep::Token(PpTokenKind::CharLit),
            scan_char_literal(bytes, pos),
        ));
    }
    let step = match bytes[index] {
        b'"' => {
            let (lit, next_idx) = scan_string_literal(bytes, index);
            (ScannedStep::Token(PpTokenKind::StringLit(lit?)), next_idx)
        }
        b'\'' => (
            ScannedStep::Token(PpTokenKind::CharLit),
            scan_char_literal(bytes, index),
        ),
        b'%' if index + 3 < bytes.len() && &bytes[index..index + 4] == b"%:%:" => {
            (ScannedStep::Token(PpTokenKind::Paste), index + 4)
        }
        b'%' if index + 1 < bytes.len() && bytes[index + 1] == b':' => {
            (ScannedStep::Token(PpTokenKind::Hash), index + 2)
        }
        b'#' if index + 1 < bytes.len() && bytes[index + 1] == b'#' => {
            (ScannedStep::Token(PpTokenKind::Paste), index + 2)
        }
        b'#' => (ScannedStep::Token(PpTokenKind::Hash), index + 1),
        b'(' => (ScannedStep::Token(PpTokenKind::LParen), index + 1),
        b')' => (ScannedStep::Token(PpTokenKind::RParen), index + 1),
        b',' => (ScannedStep::Token(PpTokenKind::Comma), index + 1),
        b'.' if index + 2 < bytes.len() && &bytes[index..index + 3] == b"..." => (
            ScannedStep::Token(PpTokenKind::Other("...".into())),
            index + 3,
        ),
        b'.' if index + 1 < bytes.len() && bytes[index + 1].is_ascii_digit() => {
            let (num, next_idx) = scan_pp_number(bytes, index);
            (ScannedStep::Token(PpTokenKind::Other(num)), next_idx)
        }
        b if b.is_ascii_digit() => {
            let (num, next_idx) = scan_pp_number(bytes, index);
            (ScannedStep::Token(PpTokenKind::Other(num)), next_idx)
        }
        b if is_ident_start(b) => {
            let start = index;
            let mut end = index + 1;
            while end < bytes.len() && is_ident_continue(bytes[end]) {
                end += 1;
            }
            let ident = std::str::from_utf8(&bytes[start..end]).unwrap_or("");
            if in_include_head && ident == "include" {
                let (parsed, next_idx) = parse_include_rest(bytes, end);
                return Some((ScannedStep::IncludeDirective(parsed?), next_idx));
            }
            (
                ScannedStep::Token(PpTokenKind::Ident(ident.to_owned())),
                end,
            )
        }
        b => (
            ScannedStep::Token(PpTokenKind::Other(String::from(char::from(b)))),
            index + 1,
        ),
    };
    Some(step)
}

fn analyze_spliced(bytes: &[u8]) -> FileStaticAnalysis {
    let mut includes = Vec::new();
    let mut direct_tainted_macros = BTreeSet::new();
    let mut paste_chains = Vec::new();
    let mut macro_refs = Vec::new();
    let mut used_idents = BTreeSet::new();
    let mut in_block = false;
    let mut index = 0;

    while index < bytes.len() {
        let mut line: Vec<PpToken> = Vec::new();
        let mut spaced = true;
        loop {
            let Ok((next, skipped)) = skip_ws_and_comments(bytes, index, &mut in_block) else {
                return FileStaticAnalysis::Dynamic;
            };
            index = next;
            if skipped {
                spaced = true;
            }
            if index >= bytes.len() {
                break;
            }
            if bytes[index] == b'\n' {
                index += 1;
                break;
            }
            if is_trigraph_start(bytes, index) {
                return FileStaticAnalysis::Dynamic;
            }
            let adjacent_prev = !spaced;
            spaced = false;
            let in_include_head = line.len() == 1 && line[0].kind == PpTokenKind::Hash;
            let Some((step, next_idx)) = scan_next_token(bytes, index, in_include_head) else {
                return FileStaticAnalysis::Dynamic;
            };
            index = next_idx;
            match step {
                ScannedStep::IncludeDirective(inc) => {
                    includes.push(inc);
                    if index < bytes.len() && bytes[index] == b'\n' {
                        index += 1;
                    }
                    line.clear();
                    break;
                }
                ScannedStep::Token(kind) => line.push(PpToken {
                    kind,
                    adjacent_prev,
                }),
            }
        }
        if !line.is_empty()
            && !process_logical_line(
                &line,
                &mut direct_tainted_macros,
                &mut paste_chains,
                &mut macro_refs,
                &mut used_idents,
            )
        {
            return FileStaticAnalysis::Dynamic;
        }
    }

    FileStaticAnalysis::Static {
        includes,
        direct_tainted_macros,
        paste_chains,
        macro_refs,
        used_idents,
    }
}

fn process_logical_line(
    line: &[PpToken],
    direct_tainted: &mut BTreeSet<String>,
    paste_chains: &mut Vec<(String, PastePattern)>,
    macro_refs: &mut Vec<(String, BTreeSet<String>)>,
    used_idents: &mut BTreeSet<String>,
) -> bool {
    if line[0].kind != PpTokenKind::Hash {
        return scan_non_define_tokens(line, false, used_idents);
    }
    if line.len() == 1 {
        return true;
    }
    let PpTokenKind::Ident(ref dir) = line[1].kind else {
        return false;
    };
    let rest = &line[2..];
    match dir.as_str() {
        "define" => analyze_define(rest, direct_tainted, paste_chains, macro_refs),
        "if" | "elif" => scan_non_define_tokens(rest, true, used_idents),
        "ifdef" | "ifndef" | "undef" => rest.first().is_none_or(|tok| match &tok.kind {
            PpTokenKind::Ident(id) => !is_special_ident(id),
            _ => false,
        }),
        "else" | "endif" | "error" | "warning" => true,
        "line" => {
            matches!(rest, [PpToken { kind: PpTokenKind::Other(n), .. }] if n.bytes().all(|b| b.is_ascii_digit()))
                || matches!(
                    rest,
                    [
                        PpToken { kind: PpTokenKind::Other(n), .. },
                        PpToken { kind: PpTokenKind::StringLit(_), .. }
                    ] if n.bytes().all(|b| b.is_ascii_digit())
                )
        }
        "pragma" => !rest.iter().any(|tok| match &tok.kind {
            PpTokenKind::Paste => true,
            PpTokenKind::Ident(id) => is_special_ident(id) || id == "_Pragma" || id == "__pragma",
            _ => false,
        }),
        _ => false,
    }
}

pub(super) fn cached_path_is_file(
    path: &Path,
    file_exists_cache: &mut BTreeMap<PathBuf, bool>,
) -> Result<bool, String> {
    if let Some(&exists) = file_exists_cache.get(path) {
        return Ok(exists);
    }
    crate::metrics::count("fingerprint_paths", 1);
    let exists = match std::fs::metadata(path) {
        Ok(metadata) => metadata.is_file(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    file_exists_cache.insert(path.to_path_buf(), exists);
    Ok(exists)
}

pub(super) fn cached_resolve(
    roots: &[PathIdentity],
    relative: &Path,
    search_cache: &mut BTreeMap<PathBuf, Option<PathIdentity>>,
    file_exists_cache: &mut BTreeMap<PathBuf, bool>,
) -> Result<Option<PathIdentity>, String> {
    if let Some(cached) = search_cache.get(relative) {
        return Ok(cached.clone());
    }
    let mut found = None;
    for root in roots {
        let candidate = root.path.join(relative);
        if cached_path_is_file(&candidate, file_exists_cache)? {
            found = Some(identity(&candidate)?);
            break;
        }
    }
    search_cache.insert(relative.to_path_buf(), found.clone());
    Ok(found)
}

pub(super) fn closure_has_tainted_uses<'a>(analyses: &[&'a FileStaticAnalysis]) -> bool {
    let mut tainted: BTreeSet<&'a str> = BTreeSet::new();
    let mut rev_edges: BTreeMap<&'a str, Vec<&'a str>> = BTreeMap::new();
    let mut all_paste_chains: Vec<(&'a str, &'a PastePattern)> = Vec::new();
    for analysis in analyses {
        let FileStaticAnalysis::Static {
            direct_tainted_macros,
            paste_chains,
            macro_refs,
            ..
        } = analysis
        else {
            return true;
        };
        for name in direct_tainted_macros {
            tainted.insert(name.as_str());
        }
        for (name, pattern) in paste_chains {
            if SPECIAL_DIRECTIVE_IDENTS
                .iter()
                .any(|kw| pattern.can_match(kw))
            {
                tainted.insert(name.as_str());
            } else {
                all_paste_chains.push((name.as_str(), pattern));
            }
        }
        for (name, refs) in macro_refs {
            for r in refs {
                rev_edges.entry(r.as_str()).or_default().push(name.as_str());
            }
        }
    }
    if tainted.is_empty() {
        return false;
    }
    let mut worklist: Vec<&'a str> = tainted.iter().copied().collect();
    while !worklist.is_empty() {
        while let Some(item) = worklist.pop() {
            if let Some(dependents) = rev_edges.get(item) {
                for &dep in dependents {
                    if tainted.insert(dep) {
                        worklist.push(dep);
                    }
                }
            }
        }
        for &(name, pattern) in &all_paste_chains {
            if !tainted.contains(name) && tainted.iter().any(|t| pattern.can_match(t)) {
                tainted.insert(name);
                worklist.push(name);
            }
        }
    }
    analyses.iter().any(|analysis| match analysis {
        FileStaticAnalysis::Dynamic => true,
        FileStaticAnalysis::Static { used_idents, .. } => {
            tainted.iter().any(|name| used_idents.contains(*name))
        }
    })
}

struct ResolveCtx<'a> {
    roots: &'a [PathIdentity],
    all_dirs: &'a BTreeSet<PathBuf>,
    selected_targets: &'a BTreeSet<&'a PathBuf>,
    search_cache: &'a mut BTreeMap<PathBuf, Option<PathIdentity>>,
    file_exists_cache: &'a mut BTreeMap<PathBuf, bool>,
    searches_map: &'a mut BTreeMap<PathBuf, SearchResolution>,
    absent_set: &'a mut BTreeSet<PathBuf>,
    accounted_targets: &'a mut BTreeSet<PathBuf>,
}

fn resolve_static_include(
    origin_dir: Option<&Path>,
    inc: &StaticInclude,
    ctx: &mut ResolveCtx<'_>,
) -> Result<(), String> {
    if inc.path.is_absolute() {
        if cached_path_is_file(&inc.path, ctx.file_exists_cache)?
            && let Ok(canon) = canonical(&inc.path)
            && ctx.selected_targets.contains(&canon)
        {
            ctx.accounted_targets.insert(canon);
        }
        return Ok(());
    }
    if !inc.quoted {
        if let Some(selected) = cached_resolve(
            ctx.roots,
            &inc.path,
            ctx.search_cache,
            ctx.file_exists_cache,
        )? && ctx.selected_targets.contains(&selected.target)
        {
            ctx.accounted_targets.insert(selected.target.clone());
            ctx.searches_map
                .entry(inc.path.clone())
                .or_insert_with(|| SearchResolution {
                    roots: ctx.roots.to_vec(),
                    relative: inc.path.clone(),
                    selected,
                });
        }
        return Ok(());
    }
    if let Some(dir) = origin_dir {
        let candidate = normalize_path(&dir.join(&inc.path))?;
        if cached_path_is_file(&candidate, ctx.file_exists_cache)?
            && let Ok(canon) = canonical(&candidate)
            && ctx.selected_targets.contains(&canon)
        {
            ctx.accounted_targets.insert(canon);
            return Ok(());
        }
    }
    let mut matched_dir_targets = Vec::new();
    let mut potential_absent = Vec::new();
    for dir in ctx.all_dirs {
        let candidate = normalize_path(&dir.join(&inc.path))?;
        if cached_path_is_file(&candidate, ctx.file_exists_cache)? {
            if let Ok(canon) = canonical(&candidate)
                && ctx.selected_targets.contains(&canon)
            {
                matched_dir_targets.push(canon);
            }
        } else {
            potential_absent.push(candidate);
        }
    }
    let root_selected = cached_resolve(
        ctx.roots,
        &inc.path,
        ctx.search_cache,
        ctx.file_exists_cache,
    )?;
    let matched_in_roots = root_selected
        .as_ref()
        .is_some_and(|sel| ctx.selected_targets.contains(&sel.target));
    if matched_dir_targets.is_empty() && !matched_in_roots {
        return Ok(());
    }
    ctx.absent_set.extend(potential_absent);
    for canon in &matched_dir_targets {
        ctx.accounted_targets.insert(canon.clone());
    }
    if matched_dir_targets.is_empty()
        && let Some(selected) = root_selected
        && ctx.selected_targets.contains(&selected.target)
    {
        ctx.accounted_targets.insert(selected.target.clone());
        ctx.searches_map
            .entry(inc.path.clone())
            .or_insert_with(|| SearchResolution {
                roots: ctx.roots.to_vec(),
                relative: inc.path.clone(),
                selected,
            });
    }
    Ok(())
}

pub(super) fn prove_depfile_closure(
    source: &FileDependency,
    files: &[FileDependency],
    roots: &[PathIdentity],
    scan_cache: &mut BTreeMap<PathBuf, FileStaticAnalysis>,
    file_exists_cache: &mut BTreeMap<PathBuf, bool>,
) -> Result<Option<DepfileClosureWitness>, String> {
    let is_under_roots = |file: &FileDependency| {
        roots.iter().any(|root| {
            file.path.strip_prefix(&root.path).is_ok()
                || file.target.strip_prefix(&root.target).is_ok()
        })
    };

    let mut local_files = Vec::new();
    let mut system_files = Vec::new();
    for file in files {
        if is_under_roots(file) {
            system_files.push(file);
        } else {
            local_files.push(file);
        }
    }

    let mut ordered_local = Vec::with_capacity(1 + local_files.len());
    ordered_local.push((source.path.as_path(), source.target.clone()));
    for file in &local_files {
        ordered_local.push((file.path.as_path(), file.target.clone()));
    }
    for (disk_path, target_key) in &ordered_local {
        if !scan_cache.contains_key(target_key) {
            let parsed = analyze_file(disk_path)?;
            scan_cache.insert(target_key.clone(), parsed);
        }
    }
    let analyses: Vec<&FileStaticAnalysis> = ordered_local
        .iter()
        .map(|(_, key)| &scan_cache[key])
        .collect();
    if analyses
        .iter()
        .any(|analysis| matches!(analysis, FileStaticAnalysis::Dynamic))
        || closure_has_tainted_uses(&analyses)
    {
        return Ok(None);
    }
    if files.is_empty() {
        let FileStaticAnalysis::Static { includes, .. } = analyses[0] else {
            return Ok(None);
        };
        if !includes.is_empty() {
            return Ok(None);
        }
        return Ok(Some((Vec::new(), Vec::new())));
    }

    let selected_targets: BTreeSet<&PathBuf> = files.iter().map(|file| &file.target).collect();
    let local_targets: BTreeSet<&PathBuf> = local_files.iter().map(|file| &file.target).collect();
    let mut local_dirs = BTreeSet::new();
    for (disk_path, target_key) in &ordered_local {
        if let Some(parent) = disk_path.parent() {
            local_dirs.insert(parent.to_path_buf());
        }
        if let Some(parent) = target_key.parent() {
            local_dirs.insert(parent.to_path_buf());
        }
    }

    let mut searches_map: BTreeMap<(usize, PathBuf), SearchResolution> = BTreeMap::new();
    let mut absent_set = BTreeSet::new();
    let mut accounted_local_targets = BTreeSet::new();
    let mut root_search_cache: BTreeMap<(usize, PathBuf), Option<PathIdentity>> = BTreeMap::new();

    for selected in system_files {
        let mut matches = Vec::new();
        for (root_index, root) in roots.iter().enumerate() {
            let candidate = selected
                .path
                .strip_prefix(&root.path)
                .or_else(|_| selected.target.strip_prefix(&root.target));
            if let Ok(relative) = candidate {
                matches.push((root_index, relative.to_owned()));
            }
        }
        for (root_index, relative) in matches {
            let zero_match = resolve_from_offset(
                roots,
                0,
                &relative,
                &mut root_search_cache,
                file_exists_cache,
            )?;
            let start_index = if zero_match
                .as_ref()
                .is_some_and(|resolved| resolved.target == selected.target)
            {
                Some(0)
            } else {
                let mut previous_match = None;
                for (prev, prev_root) in roots.iter().enumerate().take(root_index) {
                    let probe = normalize_path(&prev_root.path.join(&relative))?;
                    if cached_path_is_file(&probe, file_exists_cache)?
                        && let Ok(canon) = canonical(&probe)
                        && selected_targets.contains(&canon)
                    {
                        previous_match = Some(prev + 1);
                    }
                }
                previous_match.filter(|&start| {
                    resolve_from_offset(
                        roots,
                        start,
                        &relative,
                        &mut root_search_cache,
                        file_exists_cache,
                    )
                    .ok()
                    .flatten()
                    .is_some_and(|resolved| resolved.target == selected.target)
                })
            };
            if let Some(start) = start_index {
                let resolved = resolve_from_offset(
                    roots,
                    start,
                    &relative,
                    &mut root_search_cache,
                    file_exists_cache,
                )?
                .unwrap();
                let search_roots = roots[start..].to_vec();
                searches_map
                    .entry((search_roots.len(), relative.clone()))
                    .or_insert_with(|| SearchResolution {
                        roots: search_roots,
                        relative,
                        selected: resolved,
                    });
                break;
            }
        }
    }

    let mut flat_search_cache = BTreeMap::new();
    let mut seen_quoted = BTreeSet::new();
    for ((disk_path, _), analysis) in ordered_local.iter().zip(analyses.iter()) {
        let FileStaticAnalysis::Static { includes, .. } = analysis else {
            return Ok(None);
        };
        let origin_dir = disk_path.parent();
        for inc in includes {
            if !inc.quoted {
                continue;
            }
            if !seen_quoted.insert((origin_dir, inc.path.as_path())) {
                continue;
            }
            if inc.path.is_absolute() {
                if cached_path_is_file(&inc.path, file_exists_cache)?
                    && let Ok(canon) = canonical(&inc.path)
                    && local_targets.contains(&canon)
                {
                    accounted_local_targets.insert(canon);
                }
                continue;
            }
            if let Some(dir) = origin_dir {
                let candidate = normalize_path(&dir.join(&inc.path))?;
                if cached_path_is_file(&candidate, file_exists_cache)?
                    && let Ok(canon) = canonical(&candidate)
                    && selected_targets.contains(&canon)
                {
                    if local_targets.contains(&canon) {
                        accounted_local_targets.insert(canon);
                    }
                    continue;
                }
            }
            let mut matched_local = false;
            let mut potential_absent = Vec::new();
            for dir in &local_dirs {
                let candidate = normalize_path(&dir.join(&inc.path))?;
                if cached_path_is_file(&candidate, file_exists_cache)? {
                    if let Ok(canon) = canonical(&candidate)
                        && selected_targets.contains(&canon)
                    {
                        matched_local = true;
                        if local_targets.contains(&canon) {
                            accounted_local_targets.insert(canon);
                        }
                    }
                } else {
                    potential_absent.push(candidate);
                }
            }
            let root_selected =
                cached_resolve(roots, &inc.path, &mut flat_search_cache, file_exists_cache)?;
            let matched_in_roots = root_selected
                .as_ref()
                .is_some_and(|sel| selected_targets.contains(&sel.target));
            if !matched_local && !matched_in_roots {
                continue;
            }
            absent_set.extend(potential_absent);
            if !matched_local
                && let Some(selected) = root_selected
                && selected_targets.contains(&selected.target)
            {
                let search_roots = roots.to_vec();
                searches_map
                    .entry((search_roots.len(), inc.path.clone()))
                    .or_insert_with(|| SearchResolution {
                        roots: search_roots,
                        relative: inc.path.clone(),
                        selected,
                    });
            }
        }
    }

    if accounted_local_targets.len() != local_targets.len() {
        return Ok(None);
    }

    Ok(Some((
        searches_map.into_values().collect(),
        absent_set.into_iter().collect(),
    )))
}

fn resolve_from_offset(
    roots: &[PathIdentity],
    start: usize,
    relative: &Path,
    cache: &mut BTreeMap<(usize, PathBuf), Option<PathIdentity>>,
    file_exists_cache: &mut BTreeMap<PathBuf, bool>,
) -> Result<Option<PathIdentity>, String> {
    let key = (start, relative.to_path_buf());
    if let Some(cached) = cache.get(&key) {
        return Ok(cached.clone());
    }
    let mut found = None;
    for root in &roots[start..] {
        let candidate = root.path.join(relative);
        if cached_path_is_file(&candidate, file_exists_cache)? {
            found = Some(identity(&candidate)?);
            break;
        }
    }
    cache.insert(key, found.clone());
    Ok(found)
}

pub(super) type DepfileClosureWitness = (Vec<SearchResolution>, Vec<PathBuf>);
pub(super) type StaticClosureWitness = (Vec<SearchResolution>, Vec<PathBuf>);

pub(super) fn prove_static_closure(
    source: &FileDependency,
    files: &[FileDependency],
    roots: &[PathIdentity],
    scan_cache: &mut BTreeMap<PathBuf, FileStaticAnalysis>,
    search_cache: &mut BTreeMap<PathBuf, Option<PathIdentity>>,
    file_exists_cache: &mut BTreeMap<PathBuf, bool>,
) -> Result<Option<StaticClosureWitness>, String> {
    let mut ordered_keys = Vec::with_capacity(1 + files.len());
    ordered_keys.push((source.path.as_path(), source.target.clone()));
    for file in files {
        ordered_keys.push((file.path.as_path(), file.target.clone()));
    }
    for (disk_path, target_key) in &ordered_keys {
        if !scan_cache.contains_key(target_key) {
            let parsed = analyze_file(disk_path)?;
            scan_cache.insert(target_key.clone(), parsed);
        }
    }
    let analyses: Vec<&FileStaticAnalysis> = ordered_keys
        .iter()
        .map(|(_, key)| &scan_cache[key])
        .collect();
    if analyses
        .iter()
        .any(|analysis| matches!(analysis, FileStaticAnalysis::Dynamic))
        || closure_has_tainted_uses(&analyses)
    {
        return Ok(None);
    }
    if files.is_empty() {
        let FileStaticAnalysis::Static { includes, .. } = analyses[0] else {
            return Ok(None);
        };
        if !includes.is_empty() {
            return Ok(None);
        }
        return Ok(Some((Vec::new(), Vec::new())));
    }

    let selected_targets: BTreeSet<&PathBuf> = files.iter().map(|file| &file.target).collect();
    let mut all_dirs = BTreeSet::new();
    for (disk_path, target_key) in &ordered_keys {
        if let Some(parent) = disk_path.parent() {
            all_dirs.insert(parent.to_path_buf());
        }
        if let Some(parent) = target_key.parent() {
            all_dirs.insert(parent.to_path_buf());
        }
    }

    let mut searches_map = BTreeMap::new();
    let mut absent_set = BTreeSet::new();
    let mut accounted_targets = BTreeSet::new();
    let mut seen_angled = BTreeSet::new();
    let mut seen_quoted = BTreeSet::new();
    let mut ctx = ResolveCtx {
        roots,
        all_dirs: &all_dirs,
        selected_targets: &selected_targets,
        search_cache,
        file_exists_cache,
        searches_map: &mut searches_map,
        absent_set: &mut absent_set,
        accounted_targets: &mut accounted_targets,
    };

    for ((disk_path, _), analysis) in ordered_keys.iter().zip(analyses.iter()) {
        let FileStaticAnalysis::Static { includes, .. } = analysis else {
            return Ok(None);
        };
        let origin_dir = disk_path.parent();
        for inc in includes {
            let fresh = if inc.quoted {
                seen_quoted.insert((origin_dir, inc.path.as_path()))
            } else {
                seen_angled.insert(inc.path.as_path())
            };
            if fresh {
                resolve_static_include(origin_dir, inc, &mut ctx)?;
            }
        }
    }

    if accounted_targets.len() != selected_targets.len() {
        return Ok(None);
    }

    Ok(Some((
        searches_map.into_values().collect(),
        absent_set.into_iter().collect(),
    )))
}

#[cfg(test)]
fn preprocess_directives(text: &str) -> Result<(String, Vec<usize>), String> {
    let input = text.as_bytes();
    let mut spliced = Vec::with_capacity(input.len());
    let mut physical_lines = Vec::new();
    let mut physical_line = 1;
    let mut index = 0;
    while index < input.len() {
        if input[index..].starts_with(b"\\\r\n") {
            physical_line += 1;
            index += 3;
            continue;
        }
        if input[index..].starts_with(b"\\\n") {
            physical_line += 1;
            index += 2;
            continue;
        }
        spliced.push(input[index]);
        if input[index] == b'\n' {
            physical_lines.push(physical_line);
            physical_line += 1;
        }
        index += 1;
    }
    physical_lines.push(physical_line);
    let bytes = spliced.as_slice();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    let mut quote = None;
    while index < bytes.len() {
        if let Some(delimiter) = quote {
            output.push(bytes[index]);
            if bytes[index] == b'\\' && index + 1 < bytes.len() {
                index += 1;
                output.push(bytes[index]);
            } else if bytes[index] == delimiter || bytes[index] == b'\n' {
                quote = None;
            }
            index += 1;
            continue;
        }
        if matches!(bytes[index], b'"' | b'\'') {
            quote = Some(bytes[index]);
            output.push(bytes[index]);
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(b"//") {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            output.push(b' ');
            continue;
        }
        if bytes[index..].starts_with(b"/*") {
            index += 2;
            let Some(end) = bytes[index..].windows(2).position(|window| window == b"*/") else {
                return Err("unterminated block comment".into());
            };
            output.push(b' ');
            output.extend(
                bytes[index..index + end]
                    .iter()
                    .copied()
                    .filter(|byte| matches!(byte, b'\r' | b'\n')),
            );
            index += end + 2;
            continue;
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(output)
        .map(|text| (text, physical_lines))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct LiteralInclude {
    pub(super) origin: PathBuf,
    pub(super) marker_origin: String,
    pub(super) marker_line: usize,
    pub(super) path: PathBuf,
    pub(super) quoted: bool,
}

#[cfg(test)]
pub(super) struct IncludeScan {
    pub(super) includes: BTreeSet<LiteralInclude>,
    pub(super) marker_names: BTreeSet<String>,
}

#[cfg(test)]
pub(super) fn scan_includes(path: &Path) -> Result<IncludeScan, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        format!(
            "{} is not UTF-8; include resolution is unproven",
            path.display()
        )
    })?;
    let (text, physical_lines) =
        preprocess_directives(text).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if text.contains("__has_include") {
        return Err(format!(
            "{} uses conditional include probing; include resolution is unproven",
            path.display()
        ));
    }
    let origin = canonical(path)?;
    let mut marker_origin = path_marker_key(&origin)?;
    let mut marker_names = BTreeSet::from([marker_origin.clone()]);
    let mut mapping_physical_line = 1usize;
    let mut mapping_logical_line = 1usize;
    let mut includes = BTreeSet::new();
    for (line_index, line) in text.lines().enumerate() {
        let physical_line = physical_lines[line_index];
        let marker_line = mapping_logical_line
            .checked_add(physical_line.saturating_sub(mapping_physical_line))
            .ok_or("MSVC line mapping overflow")?;
        let line = line.trim_start();
        let after_hash = if let Some(value) = line.strip_prefix('#') {
            value
        } else if let Some(value) = line.strip_prefix("%:") {
            value
        } else {
            if line.starts_with("??=") {
                return Err(format!(
                    "{} uses an unsupported trigraph directive",
                    path.display()
                ));
            }
            continue;
        };
        let after_hash = after_hash.trim_start();
        let directive_len = after_hash
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        let directive = &after_hash[..directive_len];
        let argument = after_hash[directive_len..].trim_start();
        if directive == "line" {
            let argument = argument.trim_start();
            let digits = argument.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return Err(format!(
                    "{} uses a nonliteral line directive; marker mapping is unproven",
                    path.display()
                ));
            }
            let next_line = argument[..digits]
                .parse::<usize>()
                .map_err(|_| format!("{} has an invalid line directive", path.display()))?;
            if next_line == 0 {
                return Err(format!("{} has a zero line directive", path.display()));
            }
            let encoded = argument[digits..].trim_start();
            if !encoded.is_empty() {
                let value = serde_json::from_str::<String>(encoded).map_err(|_| {
                    format!(
                        "{} has an unsupported line-directive filename",
                        path.display()
                    )
                })?;
                marker_origin = marker_key(&value);
                marker_names.insert(marker_origin.clone());
            }
            mapping_physical_line = physical_line + 1;
            mapping_logical_line = next_line;
            continue;
        }
        if directive != "include" {
            continue;
        }
        let (relative, quoted) = if let Some(argument) = argument.strip_prefix('"') {
            let Some((relative, _)) = argument.split_once('"') else {
                return Err(format!(
                    "{} has an incomplete include directive",
                    path.display()
                ));
            };
            (relative, true)
        } else if let Some(argument) = argument.strip_prefix('<') {
            let Some((relative, _)) = argument.split_once('>') else {
                return Err(format!(
                    "{} has an incomplete include directive",
                    path.display()
                ));
            };
            (relative, false)
        } else {
            return Err(format!(
                "{} uses a nonliteral include; include resolution is unproven",
                path.display()
            ));
        };
        let relative = Path::new(relative);
        if relative
            .components()
            .any(|component| component == std::path::Component::ParentDir)
        {
            return Err(format!(
                "{} uses parent traversal in a literal include; ordered include resolution is unproven",
                path.display()
            ));
        }
        if relative.as_os_str().is_empty() {
            continue;
        }
        if !relative.is_absolute()
            && relative.components().any(|component| {
                matches!(
                    component,
                    std::path::Component::Prefix(_) | std::path::Component::RootDir
                )
            })
        {
            return Err(format!(
                "{} uses a drive-relative include; resolution is unproven",
                path.display()
            ));
        }
        includes.insert(LiteralInclude {
            origin: origin.clone(),
            marker_origin: marker_origin.clone(),
            marker_line,
            path: relative.to_owned(),
            quoted,
        });
    }
    Ok(IncludeScan {
        includes,
        marker_names,
    })
}

#[cfg(test)]
pub(super) fn literal_includes(path: &Path) -> Result<BTreeSet<LiteralInclude>, String> {
    Ok(scan_includes(path)?.includes)
}

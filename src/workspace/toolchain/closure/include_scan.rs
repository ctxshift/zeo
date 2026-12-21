use super::exec::{canonical, identity};
use super::{FileDependency, PathIdentity, SearchResolution};
use std::cell::RefCell;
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
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) => {}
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
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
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
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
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

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct StaticInclude {
    pub(super) quoted: bool,
    pub(super) path: PathBuf,
    pub(super) include_next: bool,
    simple_spelling: bool,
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
pub(super) struct HelperPasteCall {
    caller: String,
    callee: String,
    args: Vec<Option<String>>,
    unary_parameters: BTreeSet<usize>,
}

#[derive(Clone, Debug)]
pub(super) enum PrefixPasteDef {
    Base,
    Forward {
        callee: String,
        extra_refs: BTreeSet<String>,
        operand_refs: Option<BTreeSet<String>>,
    },
}

#[derive(Clone, Debug)]
enum RawPasteOperand {
    Fixed(String),
    Parameter(usize),
}

#[derive(Clone, Debug)]
struct RawPasteDefinition {
    arity: usize,
    chains: Vec<Vec<RawPasteOperand>>,
}

#[derive(Clone, Debug)]
pub(super) struct StaticAnalysisData {
    pub(super) includes: Vec<StaticInclude>,
    has_include_nexts: Vec<PathBuf>,
    has_includes: Vec<StaticInclude>,
    defined_macros: BTreeMap<String, usize>,
    single_token_object_defs: Vec<(String, Option<String>)>,
    pure_paste_helpers: Vec<(String, usize)>,
    helper_paste_calls: Vec<HelperPasteCall>,
    prefix_paste_defs: Vec<(String, PrefixPasteDef)>,
    direct_tainted_macros: BTreeSet<String>,
    paste_chains: Vec<(String, PastePattern)>,
    raw_paste_defs: Vec<(String, RawPasteDefinition)>,
    macro_refs: Vec<(String, BTreeSet<String>)>,
    numeric_arg_macro_refs: Vec<(String, String)>,
    directive_used_idents: BTreeSet<String>,
    code_used_idents: BTreeSet<String>,
    numeric_directive_used: BTreeSet<String>,
    identifier_directive_calls: BTreeSet<(String, String)>,
    numeric_code_used: BTreeSet<String>,
    raw_code_calls: BTreeSet<(String, Vec<Option<String>>)>,
}

#[derive(Clone, Debug)]
pub(super) enum FileStaticAnalysis {
    Dynamic,
    Static(Box<StaticAnalysisData>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PpTokenKind {
    Hash,
    Paste,
    Ident(String),
    HasIncludeNext(PathBuf),
    HasInclude(StaticInclude),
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
    analyze_dependency_file(path, false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanDialect {
    Generic,
    Apple,
    Msvc,
}

impl ScanDialect {
    fn for_dependency(apple: bool) -> Self {
        if apple { Self::Apple } else { Self::Generic }
    }

    fn accepts_dollar(self, byte: u8) -> bool {
        self == Self::Msvc && byte == b'$'
    }
}

pub(super) fn analyze_dependency_file(
    path: &Path,
    apple: bool,
) -> Result<FileStaticAnalysis, String> {
    analyze_file_for_dialect(path, ScanDialect::for_dependency(apple))
}

fn analyze_file_for_dialect(
    path: &Path,
    dialect: ScanDialect,
) -> Result<FileStaticAnalysis, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(analyze_bytes_for_dialect(&bytes, dialect))
}

pub(super) fn analyze_dependency_bytes(bytes: &[u8], apple: bool) -> FileStaticAnalysis {
    analyze_bytes_for_dialect(bytes, ScanDialect::for_dependency(apple))
}

fn analyze_bytes_for_dialect(bytes: &[u8], dialect: ScanDialect) -> FileStaticAnalysis {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return FileStaticAnalysis::Dynamic;
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let bytes = text.as_bytes();
    if contains_trigraph(bytes)
        || has_bare_carriage_return(bytes)
        || (dialect == ScanDialect::Apple
            && (text.contains('\0')
                || bytes.windows(2).any(|pair| {
                    pair[0] == b'\\'
                        && matches!(pair[1], b' ' | b'\t' | 0x0b | 0x0c | b'u' | b'U' | b'N')
                })))
    {
        return FileStaticAnalysis::Dynamic;
    }
    let spliced = join_line_splices(text);
    analyze_spliced(spliced.as_bytes(), false, dialect)
}

pub(super) fn supports_relocation(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let bytes = text.as_bytes();
    if !bytes
        .iter()
        .all(|&byte| byte.is_ascii_graphic() || matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        || contains_trigraph(bytes)
        || has_bare_carriage_return(bytes)
        || bytes
            .windows(2)
            .any(|pair| pair[0] == b'\\' && matches!(pair[1], b' ' | b'\t' | b'u' | b'U'))
    {
        return false;
    }
    let spliced = join_line_splices(text);
    // Some preprocessors support juxtaposing macro tokens across a block
    // comment. Avoid depending on how those tokens were formed.
    if spliced.as_bytes().windows(3).any(|triplet| {
        (is_ident_continue(triplet[0]) && &triplet[1..] == b"/*")
            || (&triplet[..2] == b"*/" && is_ident_continue(triplet[2]))
    }) {
        return false;
    }
    matches!(
        analyze_spliced(spliced.as_bytes(), true, ScanDialect::Generic),
        FileStaticAnalysis::Static(_)
    )
}

fn has_bare_carriage_return(bytes: &[u8]) -> bool {
    // Clang treats a bare CR as a physical line break, including after a
    // backslash. Let the compiler replay inputs outside our LF/CRLF model.
    bytes.last() == Some(&b'\r')
        || bytes
            .windows(2)
            .any(|pair| pair[0] == b'\r' && pair[1] != b'\n')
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

fn contains_trigraph(bytes: &[u8]) -> bool {
    (0..bytes.len()).any(|index| is_trigraph_start(bytes, index))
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

fn scan_char_literal(bytes: &[u8], mut index: usize) -> Option<usize> {
    index += 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            return None;
        }
        if byte == b'\'' {
            return Some(index + 1);
        }
        if byte == b'\\' && index + 1 < bytes.len() {
            index += 2;
            continue;
        }
        index += 1;
    }
    None
}

fn parse_include_rest(
    bytes: &[u8],
    mut index: usize,
    include_next: bool,
) -> (Option<StaticInclude>, usize) {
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
        normalize_static_include(&raw).map(|path| StaticInclude {
            quoted,
            path,
            include_next,
            simple_spelling: simple_header_name(&raw),
        }),
        tail,
    )
}

fn simple_header_name(raw: &str) -> bool {
    raw.split('/').all(|part| {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    })
}

fn parse_has_include_arg(
    bytes: &[u8],
    mut index: usize,
    include_next: bool,
    apple: bool,
) -> Option<(StaticInclude, usize)> {
    let mut in_block = false;
    let (next, _) = skip_ws_and_comments(bytes, index, &mut in_block).ok()?;
    index = next;
    if index >= bytes.len() || bytes[index] != b'(' {
        return None;
    }
    index += 1;
    let (next, _) = skip_ws_and_comments(bytes, index, &mut in_block).ok()?;
    index = next;
    let (quoted, closing) = match *bytes.get(index)? {
        b'<' => (false, b'>'),
        b'"' if apple && !include_next => (true, b'"'),
        _ => return None,
    };
    let start = index + 1;
    let mut cursor = start;
    while cursor < bytes.len() && bytes[cursor] != closing && bytes[cursor] != b'\n' {
        cursor += 1;
    }
    if cursor >= bytes.len() || bytes[cursor] != closing {
        return None;
    }
    let raw = std::str::from_utf8(&bytes[start..cursor]).ok()?;
    let simple_spelling = simple_header_name(raw);
    if apple && !simple_spelling {
        return None;
    }
    let normalized = normalize_static_include(raw)?;
    if normalized.is_absolute() {
        return None;
    }
    let (after, _) = skip_ws_and_comments(bytes, cursor + 1, &mut in_block).ok()?;
    if after >= bytes.len() || bytes[after] != b')' {
        return None;
    }
    Some((
        StaticInclude {
            quoted,
            path: normalized,
            include_next,
            simple_spelling,
        },
        after + 1,
    ))
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_operand_identifier_start(byte: u8) -> bool {
    is_ident_start(byte) || byte == b'$'
}

fn scan_pp_number(bytes: &[u8], mut index: usize) -> Option<(String, usize)> {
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
        // The apostrophe can introduce a character literal or extend a
        // preprocessing number, depending on the driver's language mode.
        if matches!(byte, b'\'' | b'$') {
            return None;
        }
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.') {
            index += 1;
            continue;
        }
        break;
    }
    let slice = std::str::from_utf8(&bytes[start..index]).ok()?;
    Some((slice.to_owned(), index))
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
        "__TIMESTAMP__" | "__has_include" | "__has_include_next" | "include_alias"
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
                PpTokenKind::Paste
                | PpTokenKind::HasIncludeNext(_)
                | PpTokenKind::HasInclude(_) => true,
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

fn is_numeric_single_arg_call(tokens: &[PpToken], index: usize) -> bool {
    index + 3 < tokens.len()
        && tokens[index + 1].kind == PpTokenKind::LParen
        && matches!(
            &tokens[index + 2].kind,
            PpTokenKind::Other(num) if num.as_bytes().first().is_some_and(u8::is_ascii_digit)
        )
        && tokens[index + 3].kind == PpTokenKind::RParen
}

fn raw_call_arguments(tokens: &[PpToken]) -> Option<Vec<Option<String>>> {
    if tokens.first()?.kind != PpTokenKind::LParen {
        return None;
    }
    let mut arguments = Vec::new();
    for pair in tokens[1..].chunks_exact(2) {
        let argument = match &pair[0].kind {
            PpTokenKind::Ident(text) => Some(text.clone()),
            PpTokenKind::Other(text) if is_numeric_token(&pair[0]) => Some(text.clone()),
            PpTokenKind::StringLit(_) | PpTokenKind::CharLit => None,
            _ => return None,
        };
        arguments.push(argument);
        match pair[1].kind {
            PpTokenKind::RParen => return Some(arguments),
            PpTokenKind::Comma => {}
            _ => return None,
        }
    }
    None
}

struct NonDefineScanOut<'a> {
    directive_used: &'a mut BTreeSet<String>,
    code_used: &'a mut BTreeSet<String>,
    numeric_directive_used: &'a mut BTreeSet<String>,
    identifier_directive_calls: &'a mut BTreeSet<(String, String)>,
    numeric_code_used: &'a mut BTreeSet<String>,
    raw_code_calls: &'a mut BTreeSet<(String, Vec<Option<String>>)>,
    has_include_nexts: &'a mut Vec<PathBuf>,
    has_includes: &'a mut Vec<StaticInclude>,
    apple: bool,
}

fn scan_non_define_tokens(
    tokens: &[PpToken],
    is_if_expr: bool,
    out: &mut NonDefineScanOut<'_>,
) -> bool {
    let mut index = 0;
    let mut skip_defined_operand = false;
    while index < tokens.len() {
        match &tokens[index].kind {
            PpTokenKind::Paste => return false,
            PpTokenKind::Other(text) if text == "\\" => return false,
            PpTokenKind::HasIncludeNext(path) => {
                if !is_if_expr {
                    return false;
                }
                out.has_include_nexts.push(path.clone());
                skip_defined_operand = false;
            }
            PpTokenKind::HasInclude(include) => {
                if !is_if_expr {
                    return false;
                }
                out.has_includes.push(include.clone());
                skip_defined_operand = false;
            }
            PpTokenKind::Ident(id) => {
                if out.apple && id == "__has_include" && skip_defined_operand {
                    skip_defined_operand = false;
                    index += 1;
                    continue;
                }
                if is_special_ident(id) {
                    return false;
                }
                if id == "_Pragma" || id == "__pragma" {
                    let Some(next) = check_pragma_call(tokens, index, None, out.directive_used)
                    else {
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
                if is_numeric_single_arg_call(tokens, index) {
                    if is_if_expr {
                        out.numeric_directive_used.insert(id.clone());
                    } else {
                        out.numeric_code_used.insert(id.clone());
                    }
                    index += 4;
                    continue;
                }
                if is_if_expr {
                    if let [
                        open,
                        PpToken {
                            kind: PpTokenKind::Ident(operand),
                            ..
                        },
                        close,
                        ..,
                    ] = &tokens[index + 1..]
                        && open.kind == PpTokenKind::LParen
                        && close.kind == PpTokenKind::RParen
                    {
                        out.identifier_directive_calls
                            .insert((id.clone(), operand.clone()));
                    } else {
                        out.directive_used.insert(id.clone());
                    }
                } else if let Some(arguments) = raw_call_arguments(&tokens[index + 1..]) {
                    // Scan the arguments normally as well because unpasted uses
                    // can expand their macros.
                    out.raw_code_calls.insert((id.clone(), arguments));
                } else {
                    out.code_used.insert(id.clone());
                }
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

#[derive(Clone, Copy)]
enum PasteOperand<'a> {
    Fixed(&'a str),
    Single,
    Unbounded,
}

fn paste_patterns(operands: &[PasteOperand<'_>]) -> Vec<PastePattern> {
    let fixed = |operand| match operand {
        PasteOperand::Fixed(text) => Some(text),
        PasteOperand::Single | PasteOperand::Unbounded => None,
    };
    let mut start = 0;
    let mut patterns = Vec::new();
    // A multi-token operand can paste its first and last tokens separately.
    // Cover each boundary without relying on fixed text across a possible split.
    for end in 1..operands.len() {
        if end + 1 == operands.len() || matches!(operands[end], PasteOperand::Unbounded) {
            let segment = &operands[start..=end];
            patterns.push(PastePattern {
                first_fixed: fixed(operands[start]).map(str::to_owned),
                last_fixed: fixed(operands[end]).map(str::to_owned),
                fixed_parts: segment
                    .iter()
                    .copied()
                    .filter_map(fixed)
                    .map(str::to_owned)
                    .collect(),
            });
            start = end;
        }
    }
    patterns
}

struct ParsedMacroParams {
    params: BTreeSet<String>,
    ordered_params: Vec<String>,
    has_variadic: bool,
    function_like: bool,
    body_start: usize,
}

fn parse_macro_params(rest: &[PpToken]) -> Option<ParsedMacroParams> {
    let mut params = BTreeSet::new();
    let mut ordered_params = Vec::new();
    let mut has_variadic = false;
    let mut function_like = false;
    let mut body_start = 1;
    if rest
        .get(1)
        .is_some_and(|tok| tok.kind == PpTokenKind::LParen && tok.adjacent_prev)
    {
        function_like = true;
        let mut cursor = 2;
        while cursor < rest.len() {
            match &rest[cursor].kind {
                PpTokenKind::RParen => {
                    body_start = cursor + 1;
                    break;
                }
                PpTokenKind::Ident(param) => {
                    params.insert(param.clone());
                    ordered_params.push(param.clone());
                }
                PpTokenKind::Other(dots) if dots == "..." => {
                    has_variadic = true;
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
    Some(ParsedMacroParams {
        params,
        ordered_params,
        has_variadic,
        function_like,
        body_start,
    })
}

fn is_pure_paste_helper(parsed: &ParsedMacroParams, body: &[PpToken]) -> Option<usize> {
    let arity = parsed.ordered_params.len();
    if !parsed.function_like
        || parsed.has_variadic
        || arity < 2
        || parsed.params.len() != arity
        || body.len() != 2 * arity - 1
    {
        return None;
    }
    for (index, param) in parsed.ordered_params.iter().enumerate() {
        let PpTokenKind::Ident(id) = &body[2 * index].kind else {
            return None;
        };
        if id != param {
            return None;
        }
        if index + 1 < arity && body[2 * index + 1].kind != PpTokenKind::Paste {
            return None;
        }
    }
    Some(arity)
}

fn detect_helper_paste_call(
    caller: &str,
    body: &[PpToken],
    parsed: &ParsedMacroParams,
) -> Option<HelperPasteCall> {
    let params = &parsed.params;

    if body.len() < 4 {
        return None;
    }
    let PpTokenKind::Ident(callee) = &body[0].kind else {
        return None;
    };
    if params.contains(callee)
        || body[1].kind != PpTokenKind::LParen
        || body.last()?.kind != PpTokenKind::RParen
    {
        return None;
    }
    let inner = &body[2..body.len() - 1];
    let mut depth = 0usize;
    let mut args = Vec::new();
    let mut start = 0usize;
    for (index, tok) in inner.iter().enumerate() {
        match tok.kind {
            PpTokenKind::LParen => depth += 1,
            PpTokenKind::RParen => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            PpTokenKind::Comma if depth == 0 => {
                args.push(&inner[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    args.push(&inner[start..]);
    if args.len() < 2 {
        return None;
    }
    let unary_parameters =
        if parsed.function_like && !parsed.has_variadic && params.len() == 1 {
            args.iter().enumerate().filter_map(|(index, arg)| {
            matches!(arg, [PpToken { kind: PpTokenKind::Ident(id), .. }] if params.contains(id))
                .then_some(index)
        }).collect()
        } else {
            BTreeSet::new()
        };
    let resolved_args = args
        .into_iter()
        .map(|slice| {
            if slice.len() != 1 {
                return None;
            }
            match &slice[0].kind {
                PpTokenKind::Ident(id) if !params.contains(id) => Some(id.clone()),
                PpTokenKind::Other(text) if !text.is_empty() => Some(text.clone()),
                _ => None,
            }
        })
        .collect();
    Some(HelperPasteCall {
        caller: caller.to_owned(),
        callee: callee.clone(),
        args: resolved_args,
        unary_parameters,
    })
}

fn is_prefix_paste_chain(tokens: &[PpToken], first_param: &str) -> bool {
    if tokens.is_empty() || tokens.len().is_multiple_of(2) {
        return false;
    }
    let PpTokenKind::Ident(first) = &tokens[0].kind else {
        return false;
    };
    if first != first_param {
        return false;
    }
    for (idx, tok) in tokens.iter().enumerate().skip(1) {
        if !idx.is_multiple_of(2) {
            if tok.kind != PpTokenKind::Paste {
                return false;
            }
        } else if !is_paste_operand(tok) {
            return false;
        }
    }
    true
}

fn is_numeric_token(token: &PpToken) -> bool {
    matches!(&token.kind, PpTokenKind::Other(text)
        if text.as_bytes().first().is_some_and(u8::is_ascii_digit))
}

fn is_paste_operand(token: &PpToken) -> bool {
    matches!(token.kind, PpTokenKind::Ident(_)) || is_numeric_token(token)
}

fn is_numeric_replacement(body: &[PpToken], first_param: &str) -> bool {
    let mut tokens = body.iter().peekable();
    let mut depth = 0usize;
    while let Some(token) = tokens.next() {
        match &token.kind {
            PpTokenKind::LParen => depth += 1,
            PpTokenKind::RParen if depth > 0 => depth -= 1,
            PpTokenKind::Ident(name) if name == first_param => {
                while tokens
                    .next_if(|next| next.kind == PpTokenKind::Paste)
                    .is_some()
                {
                    if !tokens.next().is_some_and(is_paste_operand) {
                        return false;
                    }
                }
            }
            PpTokenKind::Other(op)
                if is_numeric_token(token) || matches!(op.as_str(), "=" | "?" | ":") => {}
            _ => return false,
        }
    }
    depth == 0 && !body.is_empty()
}

fn detect_prefix_paste_def(
    parsed: &ParsedMacroParams,
    mut body: &[PpToken],
    tainted: bool,
) -> Option<PrefixPasteDef> {
    if tainted || !parsed.function_like || parsed.has_variadic || parsed.ordered_params.is_empty() {
        return None;
    }
    if body.iter().any(
        |tok| matches!(&tok.kind, PpTokenKind::Ident(id) if id == "_Pragma" || id == "__pragma"),
    ) {
        return None;
    }
    // A numeric result stays numeric when the replacement encloses it in
    // parentheses. The shape checks below still reject any other tokens.
    while let [open, inner @ .., close] = body {
        if open.kind != PpTokenKind::LParen || close.kind != PpTokenKind::RParen {
            break;
        }
        body = inner;
    }
    let p0 = &parsed.ordered_params[0];
    if is_numeric_replacement(body, p0) {
        return Some(PrefixPasteDef::Base);
    }
    if body.len() < 4 {
        return None;
    }
    let PpTokenKind::Ident(callee) = &body[0].kind else {
        return None;
    };
    if parsed.params.contains(callee)
        || body[1].kind != PpTokenKind::LParen
        || body.last()?.kind != PpTokenKind::RParen
    {
        return None;
    }
    let inner = &body[2..body.len() - 1];
    let mut depth = 0usize;
    let mut args = Vec::new();
    let mut start = 0usize;
    for (index, tok) in inner.iter().enumerate() {
        match tok.kind {
            PpTokenKind::LParen => depth += 1,
            PpTokenKind::RParen => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            PpTokenKind::Comma if depth == 0 => {
                args.push(&inner[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    args.push(&inner[start..]);
    if !is_prefix_paste_chain(args[0], p0) {
        return None;
    }
    let mut extra_refs = BTreeSet::new();
    for tok in args[0].iter().skip(1) {
        if let PpTokenKind::Ident(id) = &tok.kind
            && !parsed.params.contains(id)
        {
            extra_refs.insert(id.clone());
        }
    }
    let mut operand_refs = Some(BTreeSet::new());
    for arg in args.iter().skip(1) {
        // A multi-token argument can leave tokens outside the numeric paste
        // and create a second, independent paste between adjacent arguments.
        match *arg {
            [] => {}
            [tok] if is_numeric_token(tok) => {}
            [
                PpToken {
                    kind: PpTokenKind::Ident(id),
                    ..
                },
            ] => {
                if !parsed.params.contains(id) {
                    if let Some(operand_refs) = &mut operand_refs {
                        operand_refs.insert(id.clone());
                    }
                    extra_refs.insert(id.clone());
                }
            }
            _ => operand_refs = None,
        }
    }
    Some(PrefixPasteDef::Forward {
        callee: callee.clone(),
        extra_refs,
        operand_refs,
    })
}

struct DefineAnalysisOut<'a> {
    defined_macros: &'a mut BTreeMap<String, usize>,
    single_token_object_defs: &'a mut Vec<(String, Option<String>)>,
    pure_paste_helpers: &'a mut Vec<(String, usize)>,
    helper_paste_calls: &'a mut Vec<HelperPasteCall>,
    prefix_paste_defs: &'a mut Vec<(String, PrefixPasteDef)>,
    direct_tainted: &'a mut BTreeSet<String>,
    paste_chains: &'a mut Vec<(String, PastePattern)>,
    raw_paste_defs: &'a mut Vec<(String, RawPasteDefinition)>,
    macro_refs: &'a mut Vec<(String, BTreeSet<String>)>,
    numeric_arg_macro_refs: &'a mut Vec<(String, String)>,
}

fn analyze_define(rest: &[PpToken], out: &mut DefineAnalysisOut<'_>) -> bool {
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
    let Some(parsed) = parse_macro_params(rest) else {
        return false;
    };
    *out.defined_macros.entry(name.clone()).or_insert(0) += 1;
    let params = &parsed.params;
    let body = &rest[parsed.body_start..];
    if !parsed.function_like {
        match body {
            [] => out.single_token_object_defs.push((name.clone(), None)),
            [tok] if is_numeric_token(tok) => {
                out.single_token_object_defs.push((name.clone(), None));
            }
            [
                PpToken {
                    kind: PpTokenKind::Ident(alias),
                    ..
                },
            ] => {
                out.single_token_object_defs
                    .push((name.clone(), Some(alias.clone())));
            }
            _ => {}
        }
    }
    if let Some(arity) = is_pure_paste_helper(&parsed, body) {
        out.pure_paste_helpers.push((name.clone(), arity));
    }
    let helper_call = detect_helper_paste_call(name, body, &parsed);
    let skip_leading_callee = helper_call.is_some();
    if let Some(call) = helper_call {
        out.helper_paste_calls.push(call);
    }
    let mut refs = BTreeSet::new();
    let mut tainted = false;
    let mut raw_paste = !body.iter().any(|tok| tok.kind == PpTokenKind::Hash)
        && parsed.function_like
        && !parsed.has_variadic
        && !skip_leading_callee;
    let mut i = 0;
    while i < body.len() {
        match &body[i].kind {
            PpTokenKind::HasIncludeNext(_) | PpTokenKind::HasInclude(_) => return false,
            PpTokenKind::Other(text) if text == "\\" => {
                // Some headers store escapes as preprocessing tokens in
                // dormant annotation macros. Their expansion is unproven.
                tainted = true;
            }
            PpTokenKind::Ident(id) => {
                if is_special_ident(id) {
                    return false;
                }
                if id == "_Pragma" || id == "__pragma" {
                    if let Some(next) = check_pragma_call(body, i, Some(params), &mut refs) {
                        i = next;
                        continue;
                    }
                    // Non-literal _Pragma/__pragma in a macro body (such as glibc
                    // diagnostic helpers) only triggers fallback if that macro is
                    // expanded directly or via token pasting.
                    tainted = true;
                    i += 1;
                    continue;
                }
                if !(params.contains(id) || skip_leading_callee && i == 0) {
                    if is_numeric_single_arg_call(body, i) {
                        raw_paste = false;
                        out.numeric_arg_macro_refs.push((name.clone(), id.clone()));
                        i += 4;
                        continue;
                    }
                    refs.insert(id.clone());
                }
            }
            _ => {}
        }
        i += 1;
    }
    let mut raw_chains = Vec::new();
    let mut k = 0;
    while k < body.len() {
        if k + 2 < body.len() && body[k + 1].kind == PpTokenKind::Paste {
            let mut chain = vec![&body[k], &body[k + 2]];
            k += 2;
            while k + 2 < body.len() && body[k + 1].kind == PpTokenKind::Paste {
                chain.push(&body[k + 2]);
                k += 2;
            }
            if chain[0].kind == PpTokenKind::Comma {
                raw_paste = false;
            } else {
                let operands: Vec<_> = chain
                    .iter()
                    .map(|tok| {
                        if let Some(text) = fixed_paste_text(tok, params) {
                            PasteOperand::Fixed(text)
                        } else if matches!(&tok.kind, PpTokenKind::Ident(id) if params.contains(id))
                        {
                            PasteOperand::Unbounded
                        } else {
                            PasteOperand::Single
                        }
                    })
                    .collect();
                if raw_paste {
                    let raw_chain = chain
                        .iter()
                        .zip(&operands)
                        .map(|(token, operand)| match (operand, &token.kind) {
                            (PasteOperand::Fixed(text), _) if is_paste_operand(token) => {
                                Some(RawPasteOperand::Fixed((*text).to_owned()))
                            }
                            (PasteOperand::Unbounded, PpTokenKind::Ident(parameter)) => parsed
                                .ordered_params
                                .iter()
                                .position(|name| name == parameter)
                                .map(RawPasteOperand::Parameter),
                            _ => None,
                        })
                        .collect::<Option<Vec<_>>>();
                    if let Some(raw_chain) = raw_chain {
                        raw_chains.push(raw_chain);
                    } else {
                        raw_paste = false;
                    }
                }
                out.paste_chains.extend(
                    paste_patterns(&operands)
                        .into_iter()
                        .map(|pattern| (name.clone(), pattern)),
                );
            }
            k += 1;
        } else if body[k].kind == PpTokenKind::Paste {
            tainted = true;
            k += 1;
        } else {
            k += 1;
        }
    }
    if raw_paste && !tainted {
        out.raw_paste_defs.push((
            name.clone(),
            RawPasteDefinition {
                arity: parsed.ordered_params.len(),
                chains: raw_chains,
            },
        ));
    }
    if let Some(prefix_def) = detect_prefix_paste_def(&parsed, body, tainted) {
        out.prefix_paste_defs.push((name.clone(), prefix_def));
    }
    if tainted {
        out.direct_tainted.insert(name.clone());
    }
    if !refs.is_empty() {
        out.macro_refs.push((name.clone(), refs));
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
    dialect: ScanDialect,
) -> Option<(ScannedStep, usize)> {
    let apple = dialect == ScanDialect::Apple;
    if let Some(plen) = string_prefix_len(bytes, index) {
        let pos = index + plen;
        if bytes[pos] == b'"' {
            let (lit, next_idx) = scan_string_literal(bytes, pos);
            return Some((ScannedStep::Token(PpTokenKind::StringLit(lit?)), next_idx));
        }
        // u8 character literals and an identifier followed by an ordinary
        // character literal are distinct tokenizations across C modes.
        if plen == 2 {
            return None;
        }
        return Some((
            ScannedStep::Token(PpTokenKind::CharLit),
            scan_char_literal(bytes, pos)?,
        ));
    }
    let step = match bytes[index] {
        b'"' => {
            let (lit, next_idx) = scan_string_literal(bytes, index);
            (ScannedStep::Token(PpTokenKind::StringLit(lit?)), next_idx)
        }
        b'\'' => (
            ScannedStep::Token(PpTokenKind::CharLit),
            scan_char_literal(bytes, index)?,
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
            let (num, next_idx) = scan_pp_number(bytes, index)?;
            (ScannedStep::Token(PpTokenKind::Other(num)), next_idx)
        }
        b if b.is_ascii_digit() => {
            let (num, next_idx) = scan_pp_number(bytes, index)?;
            (ScannedStep::Token(PpTokenKind::Other(num)), next_idx)
        }
        b if is_ident_start(b) || dialect.accepts_dollar(b) => {
            let start = index;
            let mut end = index + 1;
            while end < bytes.len()
                && (is_ident_continue(bytes[end]) || dialect.accepts_dollar(bytes[end]))
            {
                end += 1;
            }
            let ident = std::str::from_utf8(&bytes[start..end]).unwrap_or("");
            if in_include_head && (ident == "include" || ident == "include_next") {
                let (parsed, next_idx) = parse_include_rest(bytes, end, ident == "include_next");
                return Some((ScannedStep::IncludeDirective(parsed?), next_idx));
            }
            let include_next = ident == "__has_include_next";
            if (include_next || (apple && ident == "__has_include"))
                && let Some((include, next_idx)) =
                    parse_has_include_arg(bytes, end, include_next, apple)
            {
                return Some((
                    ScannedStep::Token(if include_next {
                        PpTokenKind::HasIncludeNext(include.path)
                    } else {
                        PpTokenKind::HasInclude(include)
                    }),
                    next_idx,
                ));
            }
            (
                ScannedStep::Token(PpTokenKind::Ident(ident.to_owned())),
                end,
            )
        }
        // A Unicode character, UCN or dollar extension may belong to an
        // identifier or pp-number we just scanned. Never split it off as
        // punctuation when proving exact token pastes.
        b'\\'
            if bytes.get(index + 1).is_some_and(|next| {
                matches!(next, b'u' | b'U' | b'N' | b' ' | b'\t' | 0x0b | 0x0c)
            }) =>
        {
            return None;
        }
        b if !b.is_ascii_graphic() || b == b'$' => return None,
        b => (
            ScannedStep::Token(PpTokenKind::Other(String::from(char::from(b)))),
            index + 1,
        ),
    };
    Some(step)
}

fn analyze_spliced(bytes: &[u8], relocating: bool, dialect: ScanDialect) -> FileStaticAnalysis {
    let apple = dialect == ScanDialect::Apple;
    let mut includes = Vec::new();
    let mut has_include_nexts = Vec::new();
    let mut has_includes = Vec::new();
    let mut defined_macros = BTreeMap::new();
    let mut single_token_object_defs = Vec::new();
    let mut pure_paste_helpers = Vec::new();
    let mut helper_paste_calls = Vec::new();
    let mut prefix_paste_defs = Vec::new();
    let mut direct_tainted_macros = BTreeSet::new();
    let mut paste_chains = Vec::new();
    let mut raw_paste_defs = Vec::new();
    let mut macro_refs = Vec::new();
    let mut numeric_arg_macro_refs = Vec::new();
    let mut directive_used_idents = BTreeSet::new();
    let mut code_used_idents = BTreeSet::new();
    let mut numeric_directive_used = BTreeSet::new();
    let mut identifier_directive_calls = BTreeSet::new();
    let mut numeric_code_used = BTreeSet::new();
    let mut raw_code_calls = BTreeSet::new();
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
            let Some((step, next_idx)) = scan_next_token(bytes, index, in_include_head, dialect)
            else {
                return FileStaticAnalysis::Dynamic;
            };
            index = next_idx;
            match step {
                ScannedStep::IncludeDirective(inc) => {
                    if apple && !inc.simple_spelling {
                        return FileStaticAnalysis::Dynamic;
                    }
                    if relocating
                        && (inc.include_next
                            || !super::relocation::is_unambiguous_include_path(&inc.path))
                    {
                        return FileStaticAnalysis::Dynamic;
                    }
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
        if !line.is_empty() {
            if relocating && !relocatable_line(&line) {
                return FileStaticAnalysis::Dynamic;
            }
            let mut define_out = DefineAnalysisOut {
                defined_macros: &mut defined_macros,
                single_token_object_defs: &mut single_token_object_defs,
                pure_paste_helpers: &mut pure_paste_helpers,
                helper_paste_calls: &mut helper_paste_calls,
                prefix_paste_defs: &mut prefix_paste_defs,
                direct_tainted: &mut direct_tainted_macros,
                paste_chains: &mut paste_chains,
                raw_paste_defs: &mut raw_paste_defs,
                macro_refs: &mut macro_refs,
                numeric_arg_macro_refs: &mut numeric_arg_macro_refs,
            };
            let mut scan_out = NonDefineScanOut {
                directive_used: &mut directive_used_idents,
                code_used: &mut code_used_idents,
                numeric_directive_used: &mut numeric_directive_used,
                identifier_directive_calls: &mut identifier_directive_calls,
                numeric_code_used: &mut numeric_code_used,
                raw_code_calls: &mut raw_code_calls,
                has_include_nexts: &mut has_include_nexts,
                has_includes: &mut has_includes,
                apple,
            };
            if !process_logical_line(&line, &mut define_out, &mut scan_out) {
                return FileStaticAnalysis::Dynamic;
            }
        }
    }

    FileStaticAnalysis::Static(Box::new(StaticAnalysisData {
        includes,
        has_include_nexts,
        has_includes,
        defined_macros,
        single_token_object_defs,
        pure_paste_helpers,
        helper_paste_calls,
        prefix_paste_defs,
        direct_tainted_macros,
        paste_chains,
        raw_paste_defs,
        macro_refs,
        numeric_arg_macro_refs,
        directive_used_idents,
        code_used_idents,
        numeric_directive_used,
        identifier_directive_calls,
        numeric_code_used,
        raw_code_calls,
    }))
}

fn relocatable_line(line: &[PpToken]) -> bool {
    // Allow directives and tokens that cannot observe the physical filename or
    // load an untracked file during code generation. Includes are checked
    // separately, using the same parser as the dependency-closure proof.
    if line[0].kind == PpTokenKind::Hash
        && line.get(1).is_some_and(|token| {
            !matches!(&token.kind, PpTokenKind::Ident(dir) if matches!(
                dir.as_str(),
                "define" | "undef" | "if" | "ifdef" | "ifndef" | "elif" | "else" | "endif"
            ))
        })
    {
        return false;
    }
    line.iter().all(|token| match &token.kind {
        PpTokenKind::Paste | PpTokenKind::HasIncludeNext(_) | PpTokenKind::HasInclude(_) => false,
        PpTokenKind::Ident(name) if name.starts_with('_') => {
            let name = name.trim_matches('_');
            !name.starts_with("builtin_")
                && !name.starts_with("has_")
                && !matches!(
                    name,
                    "FILE"
                        | "FILEW"
                        | "FILE_NAME"
                        | "BASE_FILE"
                        | "DATE"
                        | "TIME"
                        | "TIMESTAMP"
                        | "asm"
                        | "attribute"
                        | "declspec"
                        | "identifier"
                        | "Pragma"
                        | "pragma"
                )
        }
        PpTokenKind::Ident(name) => name != "asm",
        _ => true,
    })
}

fn process_logical_line(
    line: &[PpToken],
    define_out: &mut DefineAnalysisOut<'_>,
    scan_out: &mut NonDefineScanOut<'_>,
) -> bool {
    if line[0].kind != PpTokenKind::Hash {
        return scan_non_define_tokens(line, false, scan_out);
    }
    if line.len() == 1 {
        return true;
    }
    let PpTokenKind::Ident(ref dir) = line[1].kind else {
        return false;
    };
    let rest = &line[2..];
    match dir.as_str() {
        "define" => {
            // Darwin's cdefs.h defines an inert fallback for compilers without
            // this builtin. Other definitions can change the meaning of a query.
            (scan_out.apple && inert_has_include_definition(rest))
                || analyze_define(rest, define_out)
        }
        "if" | "elif" => scan_non_define_tokens(rest, true, scan_out),
        "ifdef" | "ifndef" | "undef" => rest.first().is_none_or(|tok| match &tok.kind {
            PpTokenKind::Ident(id) => {
                !is_special_ident(id) || (scan_out.apple && dir != "undef" && id == "__has_include")
            }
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
        "pragma" => {
            for tok in rest {
                match &tok.kind {
                    PpTokenKind::Paste
                    | PpTokenKind::HasIncludeNext(_)
                    | PpTokenKind::HasInclude(_) => return false,
                    PpTokenKind::Ident(id) => {
                        if is_special_ident(id) || id == "_Pragma" || id == "__pragma" {
                            return false;
                        }
                        scan_out.directive_used.insert(id.clone());
                    }
                    _ => {}
                }
            }
            true
        }
        _ => false,
    }
}

fn inert_has_include_definition(tokens: &[PpToken]) -> bool {
    matches!(
        tokens,
        [
            PpToken { kind: PpTokenKind::Ident(name), .. },
            PpToken { kind: PpTokenKind::LParen, adjacent_prev: true },
            PpToken { kind: PpTokenKind::Ident(_), .. },
            PpToken { kind: PpTokenKind::RParen, .. },
            PpToken { kind: PpTokenKind::Other(value), .. },
        ] if name == "__has_include" && value == "0"
    )
}

impl StaticAnalysisData {
    pub(super) fn includes_and_queries(&self) -> impl Iterator<Item = &StaticInclude> {
        self.includes.iter().chain(&self.has_includes)
    }

    pub(super) fn include_next_queries(&self) -> &[PathBuf] {
        &self.has_include_nexts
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
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            false
        }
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

fn propagate_taint<'a>(
    tainted: &mut BTreeSet<&'a str>,
    rev_edges: &BTreeMap<&'a str, Vec<&'a str>>,
    paste_patterns: &[(&'a str, PastePattern)],
) {
    if tainted.is_empty() {
        return;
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
        for (name, pattern) in paste_patterns {
            if !tainted.contains(name) && tainted.iter().any(|t| pattern.can_match(t)) {
                tainted.insert(name);
                worklist.push(name);
            }
        }
    }
}

fn specialize_helper_paste_patterns(
    call: &HelperPasteCall,
    proofs: &MacroOperandProofs,
    bounded_unary_argument: bool,
) -> Vec<PastePattern> {
    let operands: Vec<_> = call
        .args
        .iter()
        .enumerate()
        .map(|(index, arg)| match arg.as_deref() {
            None if bounded_unary_argument && call.unary_parameters.contains(&index) => {
                PasteOperand::Single
            }
            Some(text)
                if !text
                    .as_bytes()
                    .first()
                    .is_some_and(|&b| is_operand_identifier_start(b))
                    || proofs.is_unexpanded(text) =>
            {
                PasteOperand::Fixed(text)
            }
            Some(name) if proofs.is_single_token(name) => PasteOperand::Single,
            _ => PasteOperand::Unbounded,
        })
        .collect();
    paste_patterns(&operands)
}

fn compute_prefix_paste_safe<'a>(
    all_prefix_only: &BTreeSet<&'a str>,
    prefix_defs_map: &BTreeMap<&'a str, Vec<&'a PrefixPasteDef>>,
    proofs: &MacroOperandProofs,
    banned: &BTreeSet<&'a str>,
) -> BTreeSet<&'a str> {
    let mut safe = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for &name in all_prefix_only {
            if safe.contains(name) || banned.contains(name) {
                continue;
            }
            let Some(defs) = prefix_defs_map.get(name) else {
                continue;
            };
            if defs.iter().all(|def| match def {
                PrefixPasteDef::Base => true,
                PrefixPasteDef::Forward {
                    callee,
                    operand_refs,
                    ..
                } => {
                    safe.contains(callee.as_str())
                        && operand_refs.as_ref().is_some_and(|refs| {
                            refs.iter().all(|name| proofs.is_single_token(name))
                        })
                }
            }) {
                safe.insert(name);
                changed = true;
            }
        }
    }
    safe
}

enum PredefinedOperand {
    Atomic,
    Alias(String),
    Unproven,
}

type OperandProbe<'a> = dyn Fn(&[&str]) -> BTreeSet<String> + 'a;

pub(in crate::workspace::toolchain) struct MacroOperands<'a> {
    definitions: BTreeMap<String, PredefinedOperand>,
    probe: Option<&'a OperandProbe<'a>>,
    unexpanded: RefCell<BTreeMap<String, bool>>,
}

impl MacroOperands<'_> {
    pub(in crate::workspace::toolchain) fn from_dump(bytes: &[u8]) -> Option<Self> {
        let mut macros = BTreeMap::new();
        for line in std::str::from_utf8(bytes).ok()?.lines() {
            let definition = line.strip_prefix("#define ")?;
            let end = definition
                .bytes()
                .take_while(|&b| is_ident_continue(b))
                .count();
            let (name, body) = definition.split_at(end);
            if !name.as_bytes().first().is_some_and(|&b| is_ident_start(b))
                || !body
                    .bytes()
                    .next()
                    .is_none_or(|b| b.is_ascii_whitespace() || b == b'(')
            {
                return None;
            }
            let value = body.trim_ascii();
            let atom = if value.is_empty() {
                PredefinedOperand::Atomic
            } else if value.bytes().next().is_some_and(is_ident_start)
                && value.bytes().all(is_ident_continue)
            {
                PredefinedOperand::Alias(value.to_owned())
            } else if value.as_bytes()[0].is_ascii_digit()
                && scan_pp_number(value.as_bytes(), 0).is_some_and(|(_, end)| end == value.len())
            {
                PredefinedOperand::Atomic
            } else {
                PredefinedOperand::Unproven
            };
            if macros.insert(name.to_owned(), atom).is_some() {
                return None;
            }
        }
        (!macros.is_empty()).then_some(Self {
            definitions: macros,
            probe: None,
            unexpanded: RefCell::new(BTreeMap::new()),
        })
    }

    pub(in crate::workspace::toolchain) fn with_probe<'b>(
        self,
        probe: &'b OperandProbe<'b>,
    ) -> MacroOperands<'b> {
        MacroOperands {
            definitions: self.definitions,
            probe: Some(probe),
            unexpanded: self.unexpanded,
        }
    }

    pub(in crate::workspace::toolchain) fn probe_only<'a>(
        probe: &'a OperandProbe<'a>,
    ) -> MacroOperands<'a> {
        MacroOperands {
            definitions: BTreeMap::new(),
            probe: Some(probe),
            unexpanded: RefCell::new(BTreeMap::new()),
        }
    }

    fn observe_unexpanded(&self, operands: &BTreeSet<&str>) {
        let Some(probe) = self.probe else {
            return;
        };
        let mut observed = self.unexpanded.borrow_mut();
        let missing = operands
            .iter()
            .copied()
            .filter(|name| !observed.contains_key(*name))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            let verified = probe(&missing);
            for name in missing {
                observed.insert(name.to_owned(), verified.contains(name));
            }
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum OperandProof {
    SingleToken,
    Unexpanded,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct MacroOperandProofs(BTreeMap<String, OperandProof>);

impl MacroOperandProofs {
    fn is_single_token(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    fn is_unexpanded(&self, name: &str) -> bool {
        matches!(self.0.get(name), Some(OperandProof::Unexpanded))
    }
}

pub(super) fn prove_macro_operands(
    analyses: &[&FileStaticAnalysis],
    predefined: Option<&MacroOperands<'_>>,
) -> MacroOperandProofs {
    let mut def_counts = BTreeMap::new();
    let mut defs = BTreeMap::<_, Vec<_>>::new();
    let mut operands = BTreeSet::new();
    if let Some(predefined) = predefined {
        for (name, body) in &predefined.definitions {
            def_counts.insert(name.as_str(), 1);
            match body {
                PredefinedOperand::Atomic => defs.entry(name.as_str()).or_default().push(None),
                PredefinedOperand::Alias(alias) => {
                    defs.entry(name.as_str())
                        .or_default()
                        .push(Some(alias.as_str()));
                }
                PredefinedOperand::Unproven => {}
            }
        }
    }
    for analysis in analyses {
        let FileStaticAnalysis::Static(data) = analysis else {
            return MacroOperandProofs::default();
        };
        for (name, count) in &data.defined_macros {
            *def_counts.entry(name.as_str()).or_default() += count;
        }
        for (name, body) in &data.single_token_object_defs {
            defs.entry(name.as_str()).or_default().push(body.as_deref());
        }
        for (_, def) in &data.prefix_paste_defs {
            if let PrefixPasteDef::Forward {
                operand_refs: Some(operand_refs),
                ..
            } = def
            {
                operands.extend(operand_refs.iter().map(String::as_str));
            }
        }
    }
    let helpers: BTreeSet<_> = analyses
        .iter()
        .filter_map(|analysis| match analysis {
            FileStaticAnalysis::Static(data) => Some(data),
            FileStaticAnalysis::Dynamic => None,
        })
        .flat_map(|data| {
            data.pure_paste_helpers
                .iter()
                .map(|(name, _)| name.as_str())
        })
        .collect();
    let mut unary_helpers = BTreeSet::new();
    for analysis in analyses {
        if let FileStaticAnalysis::Static(data) = analysis {
            for call in &data.helper_paste_calls {
                if helpers.contains(call.callee.as_str()) {
                    if !call.unary_parameters.is_empty() {
                        unary_helpers.insert(call.caller.as_str());
                    }
                    operands.extend(
                        call.args
                            .iter()
                            .flatten()
                            .filter(|name| {
                                name.as_bytes()
                                    .first()
                                    .is_some_and(|&b| is_operand_identifier_start(b))
                            })
                            .map(String::as_str),
                    );
                }
            }
        }
    }
    // Only bounded paste wrappers consume facts about invocation arguments.
    // An unrelated intrinsic can fail when emitted bare by the compiler probe.
    for analysis in analyses {
        if let FileStaticAnalysis::Static(data) = analysis {
            operands.extend(data.identifier_directive_calls.iter().filter_map(
                |(name, operand)| {
                    unary_helpers
                        .contains(name.as_str())
                        .then_some(operand.as_str())
                },
            ));
        }
    }
    if let Some(predefined) = predefined {
        let mut reachable = BTreeSet::new();
        let mut missing = BTreeSet::new();
        let mut pending: Vec<_> = operands.iter().copied().collect();
        while let Some(name) = pending.pop() {
            if !reachable.insert(name) {
                continue;
            }
            if let Some(bodies) = defs.get(name) {
                pending.extend(bodies.iter().flatten().copied());
            }
            if !predefined.definitions.contains_key(name) {
                // A compiler intrinsic can expand even when omitted by -dM.
                missing.insert(name);
            }
        }
        predefined.observe_unexpanded(&missing);
    }
    let observed = predefined.map(|facts| facts.unexpanded.borrow());
    let unexpanded =
        |name: &str| observed.as_ref().and_then(|facts| facts.get(name)) == Some(&true);
    let mut safe = BTreeSet::new();
    loop {
        let previous = safe.len();
        for (&name, bodies) in &defs {
            if def_counts.get(name) == Some(&bodies.len())
                && (unexpanded(name)
                    || predefined
                        .is_some_and(|predefined| predefined.definitions.contains_key(name)))
                && bodies.iter().all(|body| {
                    body.is_none_or(|name| {
                        safe.contains(name) || (!def_counts.contains_key(name) && unexpanded(name))
                    })
                })
            {
                safe.insert(name);
            }
        }
        if safe.len() == previous {
            break;
        }
    }
    MacroOperandProofs(
        operands
            .into_iter()
            .filter_map(|name| {
                let proof = if !def_counts.contains_key(name) && unexpanded(name) {
                    OperandProof::Unexpanded
                } else if safe.contains(name) {
                    OperandProof::SingleToken
                } else {
                    return None;
                };
                Some((name.to_owned(), proof))
            })
            .collect(),
    )
}

pub(super) fn closure_has_tainted_uses(
    analyses: &[&FileStaticAnalysis],
    msvc_extensions: bool,
    predefined: Option<&MacroOperands<'_>>,
) -> bool {
    let proofs = prove_macro_operands(analyses, predefined);
    has_tainted_uses(analyses, msvc_extensions, &[], &proofs)
}

pub(super) fn apple_closure_has_tainted_uses(
    analyses: &[&FileStaticAnalysis],
    proofs: &MacroOperandProofs,
) -> bool {
    has_tainted_uses(analyses, false, &["__has_embed"], proofs)
}

pub(super) fn apple_closure_has_path_sensitive_uses(
    analyses: &[&FileStaticAnalysis],
    proofs: &MacroOperandProofs,
) -> bool {
    has_tainted_uses(
        analyses,
        false,
        &[
            "__FILE__",
            "__FILE_NAME__",
            "__BASE_FILE__",
            "__builtin_FILE",
            "__builtin_FILE_NAME",
            "__builtin_source_location",
        ],
        proofs,
    )
}

fn has_tainted_uses<'a>(
    analyses: &[&'a FileStaticAnalysis],
    msvc_extensions: bool,
    extra_anywhere_targets: &[&'a str],
    proofs: &MacroOperandProofs,
) -> bool {
    let mut pure_helper_arity: BTreeMap<&'a str, Option<usize>> = BTreeMap::new();
    let mut pure_counts: BTreeMap<&'a str, usize> = BTreeMap::new();
    let mut def_counts: BTreeMap<&'a str, usize> = BTreeMap::new();
    let mut raw_definitions = BTreeMap::<&str, Vec<&RawPasteDefinition>>::new();
    let mut prefix_defs_map: BTreeMap<&'a str, Vec<&'a PrefixPasteDef>> = BTreeMap::new();
    for analysis in analyses {
        let FileStaticAnalysis::Static(data) = analysis else {
            return true;
        };
        let StaticAnalysisData {
            defined_macros,
            raw_paste_defs,
            pure_paste_helpers,
            prefix_paste_defs,
            ..
        } = &**data;
        for (name, &count) in defined_macros {
            *def_counts.entry(name.as_str()).or_insert(0) += count;
        }
        for (name, definition) in raw_paste_defs {
            raw_definitions
                .entry(name.as_str())
                .or_default()
                .push(definition);
        }
        for (name, arity) in pure_paste_helpers {
            *pure_counts.entry(name.as_str()).or_insert(0) += 1;
            match pure_helper_arity.get(name.as_str()) {
                None => {
                    pure_helper_arity.insert(name.as_str(), Some(*arity));
                }
                Some(Some(existing)) if existing == arity => {}
                Some(_) => {
                    pure_helper_arity.insert(name.as_str(), None);
                }
            }
        }
        for (name, def) in prefix_paste_defs {
            prefix_defs_map.entry(name.as_str()).or_default().push(def);
        }
    }
    for (name, def_count) in &def_counts {
        if pure_counts.get(name).copied().unwrap_or(0) != *def_count {
            pure_helper_arity.insert(name, None);
        }
    }
    let all_prefix_only: BTreeSet<&'a str> = def_counts
        .iter()
        .filter_map(|(&name, &def_count)| {
            (prefix_defs_map.get(name).map_or(0, Vec::len) == def_count).then_some(name)
        })
        .collect();

    let volatile_macros = ["__TIMESTAMP__", "__DATE__", "__TIME__"];
    let anywhere_targets: BTreeSet<_> = ["_Pragma"]
        .into_iter()
        .chain(msvc_extensions.then_some("__pragma"))
        .chain(volatile_macros)
        .chain(extra_anywhere_targets.iter().copied())
        .collect();
    let directive_targets: &[&str] = if msvc_extensions {
        &["__has_include", "__has_include_next", "include_alias"]
    } else {
        &["__has_include", "__has_include_next"]
    };

    let mut base_anywhere_tainted: BTreeSet<&'a str> = extra_anywhere_targets
        .iter()
        .copied()
        .chain(volatile_macros)
        .collect();
    let mut base_directive_tainted: BTreeSet<&'a str> = BTreeSet::new();
    let mut base_rev_edges: BTreeMap<&'a str, Vec<&'a str>> = BTreeMap::new();
    let mut all_paste_patterns: Vec<(&'a str, PastePattern)> = Vec::new();
    let mut all_numeric_refs: Vec<(&'a str, &'a str)> = Vec::new();
    let mut bounded_helpers = BTreeMap::<&str, Vec<PastePattern>>::new();
    let mut raw_references = BTreeMap::<&str, BTreeSet<&str>>::new();
    raw_definitions.retain(|name, definitions| {
        def_counts.get(name) == Some(&definitions.len())
            && definitions
                .iter()
                .any(|definition| !definition.chains.is_empty())
    });

    for analysis in analyses {
        let FileStaticAnalysis::Static(data) = analysis else {
            return true;
        };
        let StaticAnalysisData {
            direct_tainted_macros,
            paste_chains,
            helper_paste_calls,
            macro_refs,
            numeric_arg_macro_refs,
            ..
        } = &**data;
        for name in direct_tainted_macros {
            base_anywhere_tainted.insert(name.as_str());
        }
        for (name, refs) in macro_refs {
            if raw_definitions.contains_key(name.as_str()) {
                raw_references
                    .entry(name.as_str())
                    .or_default()
                    .extend(refs.iter().map(String::as_str));
            }
            for r in refs {
                base_rev_edges
                    .entry(r.as_str())
                    .or_default()
                    .push(name.as_str());
            }
        }
        for (caller, callee) in numeric_arg_macro_refs {
            all_numeric_refs.push((caller.as_str(), callee.as_str()));
        }
        let mut classify_pattern = |name: &'a str, pattern: PastePattern| {
            let matches_anywhere = anywhere_targets.iter().any(|kw| pattern.can_match(kw));
            let matches_directive = directive_targets.iter().any(|kw| pattern.can_match(kw));
            if matches_anywhere {
                base_anywhere_tainted.insert(name);
            } else {
                if matches_directive {
                    base_directive_tainted.insert(name);
                }
                all_paste_patterns.push((name, pattern));
            }
        };
        for (name, pattern) in paste_chains {
            classify_pattern(name.as_str(), pattern.clone());
        }
        for call in helper_paste_calls {
            let unproven_forward_operands =
                prefix_defs_map
                    .get(call.caller.as_str())
                    .is_some_and(|defs| {
                        defs.iter().any(|def| {
                            matches!(
                                def,
                                PrefixPasteDef::Forward { callee, operand_refs, .. }
                                    if *callee == call.callee
                                        && operand_refs.as_ref().is_none_or(|refs| {
                                            refs.iter().any(|name| !proofs.is_single_token(name))
                                        })
                            )
                        })
                    });
            if pure_helper_arity.get(call.callee.as_str()) == Some(&Some(call.args.len()))
                && !unproven_forward_operands
            {
                for pattern in specialize_helper_paste_patterns(call, proofs, false) {
                    classify_pattern(call.caller.as_str(), pattern);
                }
                if !call.unary_parameters.is_empty()
                    && def_counts.get(call.caller.as_str()) == Some(&1)
                    && call.args.iter().enumerate().all(|(index, arg)| {
                        call.unary_parameters.contains(&index)
                            || arg.as_deref().is_some_and(|arg| {
                                !arg.as_bytes()
                                    .first()
                                    .is_some_and(|&b| is_operand_identifier_start(b))
                                    || proofs.is_unexpanded(arg)
                            })
                    })
                {
                    bounded_helpers.insert(
                        call.caller.as_str(),
                        specialize_helper_paste_patterns(call, proofs, true),
                    );
                }
            } else {
                base_rev_edges
                    .entry(call.callee.as_str())
                    .or_default()
                    .push(call.caller.as_str());
            }
        }
    }

    let mut banned: BTreeSet<&'a str> = BTreeSet::new();
    let (prefix_paste_safe, anywhere_tainted, directive_tainted) = loop {
        let safe = compute_prefix_paste_safe(&all_prefix_only, &prefix_defs_map, proofs, &banned);
        let mut rev_edges = base_rev_edges.clone();
        for &(caller, callee) in &all_numeric_refs {
            if !safe.contains(callee) {
                rev_edges.entry(callee).or_default().push(caller);
            }
        }
        let mut anywhere_tainted = base_anywhere_tainted.clone();
        propagate_taint(&mut anywhere_tainted, &rev_edges, &all_paste_patterns);
        let mut directive_tainted = base_directive_tainted.clone();
        directive_tainted.extend(anywhere_tainted.iter().copied());
        propagate_taint(&mut directive_tainted, &rev_edges, &all_paste_patterns);

        let newly_banned: Vec<&'a str> = safe
            .iter()
            .copied()
            .filter(|name| {
                prefix_defs_map.get(name).is_some_and(|defs| {
                    defs.iter().any(|def| match def {
                        PrefixPasteDef::Base => false,
                        PrefixPasteDef::Forward { extra_refs, .. } => extra_refs
                            .iter()
                            .any(|r| directive_tainted.contains(r.as_str())),
                    })
                })
            })
            .collect();
        if newly_banned.is_empty() {
            break (safe, anywhere_tainted, directive_tainted);
        }
        banned.extend(newly_banned);
    };

    // A unary helper used with a proven single-token argument cannot split
    // at that argument. Its bounded pattern must still exclude tainted names.
    let bounded_safe = |name: &str| {
        bounded_helpers.get(name).is_some_and(|patterns| {
            patterns.iter().all(|pattern| {
                !anywhere_targets
                    .iter()
                    .chain(directive_targets)
                    .any(|target| pattern.can_match(target))
                    && !directive_tainted
                        .iter()
                        // The wrapper stays disabled while its replacement is rescanned.
                        .any(|target| *target != name && pattern.can_match(target))
            })
        })
    };
    // The pasted occurrence uses the raw argument token. The normal scan
    // still accounts for expansion of the argument and other references.
    // Indirect calls retain the general taint.
    let raw_pastes_safe = |name: &str, arguments: &[Option<String>]| {
        raw_definitions.get(name).is_some_and(|definitions| {
            let safe = |target: &str| {
                !anywhere_targets.contains(&target)
                    && !directive_targets.contains(&target)
                    && !directive_tainted.contains(target)
            };
            raw_references
                .get(name)
                .is_none_or(|refs| refs.iter().all(|target| safe(target)))
                && definitions.iter().all(|definition| {
                    definition.arity == arguments.len()
                        && definition.chains.iter().all(|chain| {
                            let mut text = String::new();
                            chain.iter().all(|operand| {
                                let token = match operand {
                                    RawPasteOperand::Fixed(token) => token.as_str(),
                                    RawPasteOperand::Parameter(index) => {
                                        let Some(token) = arguments[*index].as_deref() else {
                                            return false;
                                        };
                                        token
                                    }
                                };
                                text.push_str(token);
                                true
                            }) && safe(&text)
                        })
                })
        })
    };
    analyses.iter().any(|analysis| match analysis {
        FileStaticAnalysis::Dynamic => true,
        FileStaticAnalysis::Static(data) => {
            anywhere_tainted.iter().any(|name| {
                data.directive_used_idents.contains(*name) || data.code_used_idents.contains(*name)
            }) || directive_tainted
                .iter()
                .any(|name| data.directive_used_idents.contains(*name))
                || data
                    .identifier_directive_calls
                    .iter()
                    .any(|(name, operand)| {
                        directive_tainted.contains(name.as_str())
                            && !(proofs.is_single_token(operand) && bounded_safe(name))
                    })
                || data.raw_code_calls.iter().any(|(name, arguments)| {
                    anywhere_tainted.contains(name.as_str()) && !raw_pastes_safe(name, arguments)
                })
                || data.numeric_directive_used.iter().any(|name| {
                    !prefix_paste_safe.contains(name.as_str())
                        && !bounded_safe(name)
                        && directive_tainted.contains(name.as_str())
                })
                || data.numeric_code_used.iter().any(|name| {
                    !prefix_paste_safe.contains(name.as_str())
                        && anywhere_tainted.contains(name.as_str())
                })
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
    if let Some(selected) = root_selected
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

#[derive(Clone, Copy, Default)]
pub(super) struct DepfilePreprocessor<'a> {
    pub msvc_extensions: bool,
    pub predefined: Option<&'a MacroOperands<'a>>,
}

pub(super) fn prove_depfile_closure(
    source: &FileDependency,
    files: &[FileDependency],
    roots: &[PathIdentity],
    preprocessor: DepfilePreprocessor<'_>,
    scan_cache: &mut BTreeMap<PathBuf, FileStaticAnalysis>,
    file_exists_cache: &mut BTreeMap<PathBuf, bool>,
    implicit_sdk_settings: Option<&FileDependency>,
) -> Result<Option<DepfileClosureWitness>, String> {
    // Framework and subframework lookups can translate include spellings into
    // different depfile paths. Replay Clang's lookup before reusing these objects.
    if cfg!(target_os = "macos")
        && files
            .iter()
            .flat_map(|file| [&file.path, &file.target])
            .any(|path| {
                path.iter().any(|part| {
                    Path::new(part)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("framework"))
                })
            })
    {
        return Ok(None);
    }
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

    let mut ordered_all = Vec::with_capacity(1 + files.len());
    ordered_all.push((source.path.as_path(), source.target.clone()));
    let implicit_sdk_settings = implicit_sdk_settings.and_then(|sdk| {
        files
            .iter()
            .find(|file| file.path == sdk.path && file.target == sdk.target)
    });
    for file in files {
        if implicit_sdk_settings.is_some_and(|sdk| file.path == sdk.path) {
            continue;
        }
        ordered_all.push((file.path.as_path(), file.target.clone()));
    }
    for (disk_path, target_key) in &ordered_all {
        if !scan_cache.contains_key(target_key) {
            let parsed = analyze_file(disk_path)?;
            scan_cache.insert(target_key.clone(), parsed);
        }
    }
    let analyses: Vec<&FileStaticAnalysis> = ordered_all
        .iter()
        .map(|(_, key)| &scan_cache[key])
        .collect();
    if analyses.iter().any(|analysis| match analysis {
        FileStaticAnalysis::Dynamic => true,
        FileStaticAnalysis::Static(data) => {
            // The SDK metadata is an implicit driver input. Restrict this
            // proof to quoted includes, which are resolved below even when
            // one spells an alias for that input.
            implicit_sdk_settings.is_some()
                && (!data.has_include_nexts.is_empty()
                    || data
                        .includes
                        .iter()
                        .any(|inc| !inc.quoted || inc.include_next))
        }
    }) || closure_has_tainted_uses(
        &analyses,
        preprocessor.msvc_extensions,
        preprocessor.predefined,
    ) {
        return Ok(None);
    }
    if files.is_empty() {
        let FileStaticAnalysis::Static(data) = analyses[0] else {
            return Ok(None);
        };
        if !data.includes.is_empty() || !data.has_include_nexts.is_empty() {
            return Ok(None);
        }
        return Ok(Some((Vec::new(), Vec::new(), Vec::new())));
    }

    let selected_targets: BTreeSet<&PathBuf> = files.iter().map(|file| &file.target).collect();
    let local_targets: BTreeSet<&PathBuf> = local_files.iter().map(|file| &file.target).collect();
    let mut all_dirs = BTreeSet::new();
    for (disk_path, target_key) in &ordered_all {
        if let Some(parent) = disk_path.parent() {
            all_dirs.insert(parent.to_path_buf());
        }
        if let Some(parent) = target_key.parent() {
            all_dirs.insert(parent.to_path_buf());
        }
    }

    let mut searches_map: BTreeMap<(usize, PathBuf), SearchResolution> = BTreeMap::new();
    let mut absent_set = BTreeSet::new();
    let mut present_set = BTreeSet::new();
    // The driver opened this file independently of C includes. Keep it in
    // the depfile snapshot and in search resolution along with every header.
    let mut accounted_local_targets = implicit_sdk_settings
        .filter(|sdk| local_targets.contains(&sdk.target))
        .map(|sdk| &sdk.target)
        .into_iter()
        .cloned()
        .collect::<BTreeSet<_>>();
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
                // Nested roots can make the same header reachable under several
                // spellings. Each lookup guards a different set of earlier candidates.
                searches_map
                    .entry((search_roots.len(), relative.clone()))
                    .or_insert_with(|| SearchResolution {
                        roots: search_roots,
                        relative,
                        selected: resolved,
                    });
            }
        }
    }

    let mut flat_search_cache = BTreeMap::new();
    let mut seen_quoted = BTreeSet::new();
    let mut seen_has_include_next = BTreeSet::new();
    for ((disk_path, target_key), analysis) in ordered_all.iter().zip(analyses.iter()) {
        let FileStaticAnalysis::Static(data) = analysis else {
            return Ok(None);
        };
        let includes = &data.includes;
        let has_include_nexts = &data.has_include_nexts;
        let matching_root_indices: Vec<usize> = roots
            .iter()
            .enumerate()
            .filter_map(|(root_index, root)| {
                (disk_path.strip_prefix(&root.path).is_ok()
                    || target_key.strip_prefix(&root.target).is_ok())
                .then_some(root_index)
            })
            .collect();
        for rel in has_include_nexts {
            if !seen_has_include_next.insert((*disk_path, rel.as_path())) {
                continue;
            }
            if matching_root_indices.is_empty() {
                return Ok(None);
            }
            for &root_index in &matching_root_indices {
                let next_roots = &roots[root_index + 1..];
                if let Some(found) = resolve_from_offset(
                    roots,
                    root_index + 1,
                    rel,
                    &mut root_search_cache,
                    file_exists_cache,
                )? {
                    present_set.insert(found.path.clone());
                    if selected_targets.contains(&found.target) {
                        let search_roots = next_roots.to_vec();
                        searches_map
                            .entry((search_roots.len(), rel.clone()))
                            .or_insert_with(|| SearchResolution {
                                roots: search_roots,
                                relative: rel.clone(),
                                selected: found,
                            });
                    }
                } else {
                    for root in next_roots {
                        absent_set.insert(normalize_path(&root.path.join(rel))?);
                    }
                }
            }
        }
        let origin_dir = disk_path.parent();
        for inc in includes {
            if inc.include_next {
                if inc.quoted || matching_root_indices.is_empty() {
                    return Ok(None);
                }
                for &root_index in &matching_root_indices {
                    if let Some(selected) = resolve_from_offset(
                        roots,
                        root_index + 1,
                        &inc.path,
                        &mut root_search_cache,
                        file_exists_cache,
                    )? && selected_targets.contains(&selected.target)
                    {
                        let search_roots = roots[root_index + 1..].to_vec();
                        searches_map
                            .entry((search_roots.len(), inc.path.clone()))
                            .or_insert_with(|| SearchResolution {
                                roots: search_roots,
                                relative: inc.path.clone(),
                                selected,
                            });
                    }
                }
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
            if !inc.quoted {
                continue;
            }
            if !seen_quoted.insert((origin_dir, inc.path.as_path())) {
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
            let mut matched_dir = false;
            let mut potential_absent = Vec::new();
            for dir in &all_dirs {
                let candidate = normalize_path(&dir.join(&inc.path))?;
                if cached_path_is_file(&candidate, file_exists_cache)? {
                    if let Ok(canon) = canonical(&candidate)
                        && selected_targets.contains(&canon)
                    {
                        matched_dir = true;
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
            if !matched_dir && !matched_in_roots {
                continue;
            }
            absent_set.extend(potential_absent);
            if let Some(selected) = root_selected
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
        present_set.into_iter().collect(),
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

pub(super) type DepfileClosureWitness = (Vec<SearchResolution>, Vec<PathBuf>, Vec<PathBuf>);
pub(super) type StaticClosureWitness = (Vec<SearchResolution>, Vec<PathBuf>, Vec<PathBuf>);

pub(super) fn prove_static_closure(
    source: &FileDependency,
    files: &[FileDependency],
    roots: &[PathIdentity],
    scan_cache: &mut BTreeMap<PathBuf, FileStaticAnalysis>,
    search_cache: &mut BTreeMap<PathBuf, Option<PathIdentity>>,
    file_exists_cache: &mut BTreeMap<PathBuf, bool>,
    predefined: Option<&MacroOperands<'_>>,
) -> Result<Option<StaticClosureWitness>, String> {
    let mut ordered_keys = Vec::with_capacity(1 + files.len());
    ordered_keys.push((source.path.as_path(), source.target.clone()));
    for file in files {
        ordered_keys.push((file.path.as_path(), file.target.clone()));
    }
    for (disk_path, target_key) in &ordered_keys {
        if !scan_cache.contains_key(target_key) {
            // MSVC's dependency-report path has a fixed identifier dialect.
            let parsed = analyze_file_for_dialect(disk_path, ScanDialect::Msvc)?;
            scan_cache.insert(target_key.clone(), parsed);
        }
    }
    let analyses: Vec<&FileStaticAnalysis> = ordered_keys
        .iter()
        .map(|(_, key)| &scan_cache[key])
        .collect();
    if analyses.iter().any(|analysis| match analysis {
        FileStaticAnalysis::Dynamic => true,
        FileStaticAnalysis::Static(data) => {
            !data.has_include_nexts.is_empty() || data.includes.iter().any(|inc| inc.include_next)
        }
    }) || closure_has_tainted_uses(&analyses, true, predefined)
    {
        return Ok(None);
    }
    if files.is_empty() {
        let FileStaticAnalysis::Static(data) = analyses[0] else {
            return Ok(None);
        };
        if !data.includes.is_empty() {
            return Ok(None);
        }
        return Ok(Some((Vec::new(), Vec::new(), Vec::new())));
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
        let FileStaticAnalysis::Static(data) = analysis else {
            return Ok(None);
        };
        let includes = &data.includes;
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
        Vec::new(),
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

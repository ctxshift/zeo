use super::exec::{canonical, identity};
use super::{FileDependency, PathIdentity};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct IncludeTrace {
    pub(super) includes: BTreeSet<LiteralInclude>,
    pub(super) bindings: BTreeMap<(String, usize), IncludeBinding>,
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct IncludeBinding {
    pub(super) selected: PathBuf,
    pub(super) selected_marker: String,
    pub(super) quoted_directories: Vec<PathBuf>,
}

struct TraceFrame {
    path: PathBuf,
    marker: String,
}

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

fn path_marker_key(path: &Path) -> Result<String, String> {
    let path = canonical(path)?;
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not Unicode", path.display()))?;
    Ok(marker_key(text))
}

pub(super) fn lexical_marker_key(path: &Path) -> Result<String, String> {
    let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not Unicode", path.display()))?;
    Ok(marker_key(text))
}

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
        .map(|file| file.identity())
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
            let candidate_directories = binding
                .map(|binding| binding.quoted_directories.iter().collect::<Vec<_>>())
                .unwrap_or_else(|| directories.iter().collect());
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
                Ok(metadata) if metadata.is_file() => {
                    if binding.is_none() {
                        continue;
                    }
                    if let Ok(found) = identity(&candidate)
                        && (binding.is_some_and(|binding| {
                            identity(&binding.selected)
                                .is_ok_and(|binding| binding.target == found.target)
                        }) || (trace.is_none() && selected.contains(&found)))
                    {
                        continue;
                    }
                }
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

fn normalize_path(path: &Path) -> Result<PathBuf, String> {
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
            } else if bytes[index] == delimiter {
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

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct LiteralInclude {
    pub(super) origin: PathBuf,
    pub(super) marker_origin: String,
    pub(super) marker_line: usize,
    pub(super) path: PathBuf,
    pub(super) quoted: bool,
}

pub(super) struct IncludeScan {
    pub(super) includes: BTreeSet<LiteralInclude>,
    pub(super) marker_names: BTreeSet<String>,
}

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

pub(super) fn literal_includes(path: &Path) -> Result<BTreeSet<LiteralInclude>, String> {
    Ok(scan_includes(path)?.includes)
}

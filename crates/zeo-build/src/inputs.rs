use std::path::{Path, PathBuf};

// Normalize Windows verbatim paths without consulting the filesystem.
pub fn lexical_key(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = absolute.components();
        let prefix = match components.next() {
            Some(Component::Prefix(prefix)) => prefix.kind(),
            _ => return Ok(absolute),
        };
        let mut normalized = match prefix {
            Prefix::VerbatimDisk(letter) => PathBuf::from(format!("{}:", char::from(letter))),
            Prefix::VerbatimUNC(server, share) => {
                let mut prefix = std::ffi::OsString::from("\\\\");
                prefix.push(server);
                prefix.push("\\");
                prefix.push(share);
                PathBuf::from(prefix)
            }
            _ => return Ok(absolute),
        };
        for component in components {
            normalized.push(component.as_os_str());
        }
        Ok(normalized)
    }
    #[cfg(not(windows))]
    Ok(absolute)
}

pub fn parse_depfile(bytes: &[u8]) -> Result<Vec<PathBuf>, String> {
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

pub fn source_language(path: &Path) -> [&'static str; 3] {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("cpp" | "cc" | "cxx") => ["-x", "c++", "-std=c++20"],
        _ => ["-x", "c", "-std=c17"],
    }
}

use crate::{config, diagnostics, syntax};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(crate) fn run(args: &[OsString]) -> Result<(), diagnostics::Failure> {
    let mut check = false;
    let mut input = None;
    for arg in args {
        if arg == "--check" {
            check = true;
        } else if input.is_none() && !arg.to_string_lossy().starts_with('-') {
            input = Some(PathBuf::from(arg));
        } else {
            return Err(format!("unknown option or extra path: {}", arg.to_string_lossy()).into());
        }
    }
    let input = input.unwrap_or_else(|| PathBuf::from("package.toml"));
    let root = if input
        .extension()
        .is_some_and(|extension| extension == "toml")
    {
        let manifest = config::Manifest::load(&input)?;
        input
            .parent()
            .unwrap_or(Path::new("."))
            .join(manifest.package.source_root)
    } else {
        input
    };
    let mut files = Vec::new();
    collect(&root, &mut files)?;
    if files.is_empty() {
        return Err(format!("{} has no .zeo source files", root.display()).into());
    }
    files.sort();
    let mut changed = Vec::new();
    for path in files {
        let before = std::fs::read_to_string(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let after = format_source(&before);
        let old_tokens = syntax::lex(&before)
            .map_err(|error| diagnostics::Failure::source(error, &path, &before))?;
        let new_tokens = syntax::lex(&after)
            .map_err(|error| diagnostics::Failure::source(error, &path, &after))?;
        if old_tokens
            .iter()
            .map(|token| &token.text)
            .collect::<Vec<_>>()
            != new_tokens
                .iter()
                .map(|token| &token.text)
                .collect::<Vec<_>>()
        {
            return Err(format!("{}: formatting would change Zeo tokens", path.display()).into());
        }
        if before != after {
            if !check {
                std::fs::write(&path, after)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
            }
            changed.push(path);
        }
    }
    if check && !changed.is_empty() {
        for path in &changed {
            println!("{}", path.display());
        }
        return Err(format!("{} Zeo source file(s) need formatting", changed.len()).into());
    }
    Ok(())
}

fn collect(path: &Path, files: &mut Vec<PathBuf>) -> Result<(), diagnostics::Failure> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() {
        return Err(format!("{}: formatter does not follow symlinks", path.display()).into());
    }
    if metadata.is_file() {
        if path.extension().is_some_and(|extension| extension == "zeo") {
            files.push(path.to_owned());
        }
        return Ok(());
    }
    if !metadata.is_dir() {
        return Err(format!("{}: expected a Zeo file or directory", path.display()).into());
    }
    for entry in std::fs::read_dir(path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        collect(&entry.path(), files)?;
    }
    Ok(())
}

fn format_source(source: &str) -> String {
    if source.is_empty() {
        return String::new();
    }
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut output = String::with_capacity(source.len() + 1);
    for line in source.split_inclusive('\n') {
        let (body, ending) = if let Some(body) = line.strip_suffix("\r\n") {
            (body, "\r\n")
        } else if let Some(body) = line.strip_suffix('\n') {
            (body, "\n")
        } else {
            (line, "")
        };
        let indent = body
            .bytes()
            .take_while(|byte| *byte == b' ' || *byte == b'\t')
            .count();
        let content = body[indent..].trim_end_matches([' ', '\t']);
        if !content.is_empty() {
            for byte in body[..indent].bytes() {
                if byte == b'\t' {
                    output.push_str("    ");
                } else {
                    output.push(' ');
                }
            }
            output.push_str(content);
        }
        output.push_str(ending);
    }
    if !output.ends_with('\n') {
        output.push_str(newline);
    }
    output
}

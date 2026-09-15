use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

pub fn bytes(value: &[u8]) -> String {
    hex(&Sha256::digest(value))
}

pub fn file(path: &Path) -> Result<String, String> {
    let mut digest = Sha256::new();
    hash_file(path, &mut digest)?;
    Ok(hex(&digest.finalize()))
}

fn hash_file(path: &Path, digest: &mut Sha256) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(())
}

pub fn trees(roots: &[PathBuf]) -> Result<String, String> {
    let mut paths = std::collections::BTreeSet::new();
    let mut seen = std::collections::BTreeSet::new();
    for root in roots {
        collect(root, &mut paths, &mut seen)?;
    }
    let mut digest = Sha256::new();
    for path in paths {
        // Length-framed names and content digests include directory membership.
        let name = path.to_string_lossy();
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(name.as_bytes());
        let resolved = path.canonicalize().map_err(|e| e.to_string())?;
        let resolved = resolved.to_string_lossy();
        digest.update((resolved.len() as u64).to_le_bytes());
        digest.update(resolved.as_bytes());
        if path.is_file() {
            digest.update(b"file");
            digest.update(file(&path)?.as_bytes());
        } else {
            digest.update(b"directory");
        }
    }
    Ok(hex(&digest.finalize()))
}

fn collect(
    path: &Path,
    files: &mut std::collections::BTreeSet<PathBuf>,
    seen: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<(), String> {
    let canonical = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // Record lexical membership even for aliases to an already visited target.
    // Deduplication prevents directory cycles, not observable name changes.
    files.insert(path.to_owned());
    if !seen.insert(canonical) {
        return Ok(());
    }
    if path.is_file() {
        return Ok(());
    }
    let mut entries = std::fs::read_dir(path)
        .map_err(|e| e.to_string())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort();
    for entry in entries {
        collect(&entry, files, seen)?;
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

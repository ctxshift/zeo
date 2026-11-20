use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

#[cfg(test)]
mod tests;

pub fn bytes(value: &[u8]) -> String {
    hex(&Sha256::digest(value))
}

pub fn file(path: &Path) -> Result<String, String> {
    file_with_bytes(path).map(|(digest, _)| digest)
}

pub fn file_with_bytes(path: &Path) -> Result<(String, u64), String> {
    let mut digest = Sha256::new();
    let bytes = hash_file(path, &mut digest)?;
    Ok((hex(&digest.finalize()), bytes))
}

fn hash_file(path: &Path, digest: &mut Sha256) -> Result<u64, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buffer = vec![0u8; 65_536];
    let mut bytes = 0;
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
        bytes += count as u64;
    }
    Ok(bytes)
}

#[cfg(test)]
pub fn trees(roots: &[PathBuf]) -> Result<String, String> {
    let collect_phase = crate::metrics::phase("fingerprint_collect");
    let mut paths = std::collections::BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    for root in roots {
        collect(root, None, &mut paths, &mut seen)?;
    }
    drop(collect_phase);
    crate::metrics::count("fingerprint_paths", paths.len() as u64);
    let mut digest = Sha256::new();
    let _hash_phase = crate::metrics::phase("fingerprint_hash");
    let paths: Vec<_> = paths.into_iter().collect();
    let contents = hash_files(&paths)?;
    for ((path, entry), content) in paths.into_iter().zip(contents) {
        // Length-framed names and content digests include directory membership.
        let name = path.to_string_lossy();
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(name.as_bytes());
        let resolved = entry.canonical.to_string_lossy();
        digest.update((resolved.len() as u64).to_le_bytes());
        digest.update(resolved.as_bytes());
        if let Some(content) = content {
            digest.update(b"file");
            digest.update(content.as_bytes());
        } else {
            digest.update(b"directory");
        }
    }
    Ok(hex(&digest.finalize()))
}

#[cfg(test)]
struct Entry {
    canonical: PathBuf,
    is_file: bool,
}

#[cfg(test)]
fn hash_files(entries: &[(PathBuf, Entry)]) -> Result<Vec<Option<String>>, String> {
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(8)
        .min(entries.len().div_ceil(64))
        .max(1);
    if workers == 1 {
        return entries
            .iter()
            .map(|(path, entry)| entry.is_file.then(|| file(path)).transpose())
            .collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut results = Vec::new();
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((path, entry)) = entries.get(index) else {
                            break;
                        };
                        if entry.is_file {
                            results.push((index, file(path)?));
                        }
                    }
                    Ok::<_, String>(results)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(std::thread::ScopedJoinHandle::join)
            .collect::<Vec<_>>()
    });
    let mut contents = vec![None; entries.len()];
    for result in results {
        for (index, hash) in result.map_err(|_| "file hashing worker panicked")?? {
            contents[index] = Some(hash);
        }
    }
    Ok(contents)
}

#[cfg(test)]
fn collect(
    path: &Path,
    regular_file: Option<PathBuf>,
    files: &mut std::collections::BTreeMap<PathBuf, Entry>,
    seen: &mut std::collections::BTreeSet<PathBuf>,
) -> Result<(), String> {
    let (canonical, is_file) = if let Some(canonical) = regular_file {
        (canonical, true)
    } else {
        (
            path.canonicalize()
                .map_err(|e| format!("{}: {e}", path.display()))?,
            path.metadata().map_err(|e| e.to_string())?.is_file(),
        )
    };
    // Record lexical membership even for aliases to an already visited target.
    // Deduplication prevents directory cycles, not observable name changes.
    files.insert(
        path.to_owned(),
        Entry {
            canonical: canonical.clone(),
            is_file,
        },
    );
    if !seen.insert(canonical.clone()) {
        return Ok(());
    }
    if is_file {
        return Ok(());
    }
    let mut entries = std::fs::read_dir(path)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        // Directory enumeration supplies regular-file type and spelling without
        // reopening each file. Resolve directories and links through the OS.
        let regular_file = entry
            .file_type()
            .map_err(|e| e.to_string())?
            .is_file()
            .then(|| canonical.join(entry.file_name()));
        collect(&entry.path(), regular_file, files, seen)?;
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

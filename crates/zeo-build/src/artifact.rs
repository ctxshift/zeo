use crate::fingerprint;
use std::fs::OpenOptions;
use std::path::Path;

pub fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None, Publication::Output)
}

const CACHE_ENVELOPE: &[u8] = b"zeo-cache-envelope-v1\n";

pub fn encode_envelope(schema: &str, payload: &[u8]) -> Vec<u8> {
    let digest = fingerprint::bytes(payload);
    let mut encoded =
        Vec::with_capacity(CACHE_ENVELOPE.len() + schema.len() + digest.len() + payload.len() + 2);
    encoded.extend_from_slice(CACHE_ENVELOPE);
    encoded.extend_from_slice(schema.as_bytes());
    encoded.push(b'\n');
    encoded.extend_from_slice(digest.as_bytes());
    encoded.push(b'\n');
    encoded.extend_from_slice(payload);
    encoded
}

pub fn decode_envelope(bytes: &[u8]) -> Option<(&str, &str, &[u8])> {
    let rest = bytes.strip_prefix(CACHE_ENVELOPE)?;
    let schema_end = rest.iter().position(|byte| *byte == b'\n')?;
    let schema = std::str::from_utf8(&rest[..schema_end]).ok()?;
    let rest = &rest[schema_end + 1..];
    let digest_end = rest.iter().position(|byte| *byte == b'\n')?;
    let digest = std::str::from_utf8(&rest[..digest_end]).ok()?;
    Some((schema, digest, &rest[digest_end + 1..]))
}

#[derive(Clone, Copy)]
pub enum Publication {
    Cache,
    Output,
}

pub fn publish_cached(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None, Publication::Cache)
}

pub fn publish_with_permissions(
    path: &Path,
    bytes: &[u8],
    permissions: Option<std::fs::Permissions>,
    publication: Publication,
) -> Result<(), String> {
    use std::io::Write as _;
    static NEXT_PUBLISH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path.parent().ok_or("artifact needs a parent directory")?;
    let temporary = parent.join(format!(
        ".zeo-publish-{}-{}",
        std::process::id(),
        NEXT_PUBLISH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(bytes).map_err(|e| e.to_string())?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)
                .map_err(|e| e.to_string())?;
        }
        // Cache entries can be rebuilt after loss or failed integrity checks.
        // Keep atomic replacement, without a disk flush for every cache file.
        if matches!(publication, Publication::Output) {
            file.sync_all().map_err(|e| e.to_string())?;
        }
        drop(file);
        std::fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

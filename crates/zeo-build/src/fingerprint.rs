use sha2::{Digest, Sha256};
use std::fmt::Write as _;
#[cfg(feature = "host")]
use std::io::Read;
#[cfg(feature = "host")]
use std::path::Path;

pub fn bytes(value: &[u8]) -> String {
    hex(&Sha256::digest(value))
}

#[cfg(feature = "host")]
pub fn file(path: &Path) -> Result<String, String> {
    file_with_bytes(path).map(|(digest, _)| digest)
}

#[cfg(feature = "host")]
pub fn file_with_bytes(path: &Path) -> Result<(String, u64), String> {
    let mut digest = Sha256::new();
    let bytes = hash_file(path, &mut digest)?;
    Ok((hex(&digest.finalize()), bytes))
}

#[cfg(feature = "host")]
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

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

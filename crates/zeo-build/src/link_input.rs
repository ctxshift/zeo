use crate::fingerprint;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Stream-validated and hashed external object or archive passed to a native link.
#[derive(Debug)]
pub struct ValidatedLinkInput {
    pub path: PathBuf,
    pub digest: String,
    pub bytes: u64,
    pub extension: String,
    locked: bool,
    #[cfg(windows)]
    _read_lock: Option<File>,
}

impl ValidatedLinkInput {
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.locked
    }
}

/// Validate magic bytes and SHA-256 digest of a native `.obj`/`.o`/`.lib`/`.a`
/// link input by streaming it once without loading or copying the whole file.
/// On Windows, retains a `FILE_SHARE_READ` lock while `is_locked()` is true.
pub fn validate_and_hash(path: &Path, objects_only: bool) -> Result<ValidatedLinkInput, String> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "obj" | "o" | "lib" | "a") {
        return Err(
            "--link-input requires an object (.obj/.o) or static/import library (.lib/.a)".into(),
        );
    }
    if objects_only && !matches!(extension.as_str(), "obj" | "o") {
        return Err(
            "static-library builds accept object link inputs; link dependent libraries into the consuming image"
                .into(),
        );
    }

    let (mut file, locked) = open_for_read(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 65_536];
    let mut header = [0u8; 32];
    let mut header_len = 0usize;
    let mut bytes = 0u64;

    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        if header_len < header.len() {
            let copy = count.min(header.len() - header_len);
            header[header_len..header_len + copy].copy_from_slice(&buffer[..copy]);
            header_len += copy;
        }
        hasher.update(&buffer[..count]);
        bytes += count as u64;
    }

    let head = &header[..header_len];
    if matches!(extension.as_str(), "lib" | "a") && !head.starts_with(b"!<arch>\n") {
        return Err(
            "native archives must be regular self-contained archives; thin archives and linker scripts are unsupported"
                .into(),
        );
    }
    if matches!(extension.as_str(), "obj" | "o")
        && !(head.starts_with(b"\x7fELF")
            || head.starts_with(&[0x64, 0x86])
            || head.starts_with(&[0x64, 0xaa])
            || head.starts_with(&[0, 0, 0xff, 0xff])
            || head.starts_with(b"BC\xc0\xde")
            || head.starts_with(&[0xde, 0xc0, 0x17, 0x0b])
            || is_mach_object(head, bytes))
    {
        return Err(
            "native objects must be ELF, x64 or Arm64 COFF, LLVM bitcode, or thin Mach-O relocatable objects; linker scripts are unsupported"
                .into(),
        );
    }

    let normalized = crate::inputs::lexical_key(path).unwrap_or_else(|_| path.to_path_buf());
    let digest = fingerprint::hex(&hasher.finalize());
    Ok(ValidatedLinkInput {
        path: normalized,
        digest,
        bytes,
        extension,
        locked,
        #[cfg(windows)]
        _read_lock: locked.then_some(file),
    })
}

fn is_mach_object(header: &[u8], bytes: u64) -> bool {
    const MH_OBJECT: u32 = 1;
    let (header_size, read_u32) = match header.get(..4) {
        Some([0xce, 0xfa, 0xed, 0xfe]) => (28, u32::from_le_bytes as fn(_) -> _),
        Some([0xcf, 0xfa, 0xed, 0xfe]) => (32, u32::from_le_bytes as fn(_) -> _),
        Some([0xfe, 0xed, 0xfa, 0xce]) => (28, u32::from_be_bytes as fn(_) -> _),
        Some([0xfe, 0xed, 0xfa, 0xcf]) => (32, u32::from_be_bytes as fn(_) -> _),
        _ => return false,
    };
    if header.len() < header_size {
        return false;
    }
    let file_type = read_u32(header[12..16].try_into().unwrap());
    let commands = u64::from(read_u32(header[16..20].try_into().unwrap()));
    let command_bytes = u64::from(read_u32(header[20..24].try_into().unwrap()));
    file_type == MH_OBJECT
        && commands * 8 <= command_bytes
        && header_size as u64 + command_bytes <= bytes
}

#[cfg(windows)]
fn open_for_read(path: &Path) -> Result<(File, bool), String> {
    use std::os::windows::fs::OpenOptionsExt as _;

    match std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
    {
        Ok(file) => Ok((file, true)),
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(32) =>
        {
            let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok((file, false))
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

#[cfg(not(windows))]
fn open_for_read(path: &Path) -> Result<(File, bool), String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((file, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "zeo-link-input-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validates_and_streams_archives_and_objects() {
        let dir = scratch_dir("valid");
        let archive = dir.join("sample.lib");
        let mut archive_bytes = b"!<arch>\n".to_vec();
        archive_bytes.extend(vec![b'x'; 200_000]);
        std::fs::write(&archive, &archive_bytes).unwrap();

        let err = validate_and_hash(&archive, true).unwrap_err();
        assert!(err.contains("static-library builds accept object link inputs"));

        let validated_archive = validate_and_hash(&archive, false).unwrap();
        assert_eq!(validated_archive.bytes, archive_bytes.len() as u64);
        assert_eq!(validated_archive.digest, fingerprint::bytes(&archive_bytes));
        assert_eq!(validated_archive.extension, "lib");

        #[cfg(windows)]
        {
            assert!(validated_archive.is_locked());
            assert!(
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&archive)
                    .is_err()
            );
            assert!(File::open(&archive).is_ok());
        }
        drop(validated_archive);

        #[cfg(windows)]
        {
            let canonical = std::fs::canonicalize(&archive).unwrap();
            let canonical_validated = validate_and_hash(&canonical, false).unwrap();
            assert!(
                !canonical_validated
                    .path
                    .to_string_lossy()
                    .starts_with(r"\\?\")
            );
            assert_eq!(
                canonical_validated.digest,
                fingerprint::bytes(&archive_bytes)
            );
        }

        for (name, magic) in [
            ("elf.o", b"\x7fELF\x02\x01\x01\x00".as_slice()),
            ("coff.obj", &[0x64, 0x86, 0x00, 0x00]),
            ("coff-arm.obj", &[0x64, 0xaa, 0x00, 0x00]),
            ("anon.obj", &[0x00, 0x00, 0xff, 0xff, 0x01, 0x02]),
            ("thinlto.o", b"BC\xc0\xde\x01\x02".as_slice()),
            ("wrapped.o", &[0xde, 0xc0, 0x17, 0x0b, 0x00, 0x00]),
        ] {
            let obj = dir.join(name);
            std::fs::write(&obj, magic).unwrap();
            let validated = validate_and_hash(&obj, true).unwrap();
            assert_eq!(validated.digest, fingerprint::bytes(magic));
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_invalid_extensions_and_magic_headers() {
        let dir = scratch_dir("invalid");
        let txt = dir.join("notes.txt");
        std::fs::write(&txt, b"hello").unwrap();
        assert!(validate_and_hash(&txt, false).is_err());

        let thin = dir.join("thin.a");
        std::fs::write(&thin, b"!<thin>\n").unwrap();
        assert!(
            validate_and_hash(&thin, false)
                .unwrap_err()
                .contains("regular self-contained archives")
        );

        let script = dir.join("bad.o");
        std::fs::write(&script, b"INPUT(a.o b.o)\n").unwrap();
        assert!(
            validate_and_hash(&script, false)
                .unwrap_err()
                .contains("linker scripts are unsupported")
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn accepts_only_thin_mach_o_relocatable_headers() {
        let dir = scratch_dir("mach-o");
        let object = dir.join("sample.o");
        for (magic, header_size, encode) in [
            (
                [0xce, 0xfa, 0xed, 0xfe],
                28,
                u32::to_le_bytes as fn(u32) -> [u8; 4],
            ),
            ([0xcf, 0xfa, 0xed, 0xfe], 32, u32::to_le_bytes),
            ([0xfe, 0xed, 0xfa, 0xce], 28, u32::to_be_bytes),
            ([0xfe, 0xed, 0xfa, 0xcf], 32, u32::to_be_bytes),
        ] {
            let mut header = vec![0; header_size];
            header[..4].copy_from_slice(&magic);
            header[12..16].copy_from_slice(&encode(1));
            std::fs::write(&object, &header).unwrap();
            let validated = validate_and_hash(&object, true).unwrap();
            assert_eq!(validated.digest, fingerprint::bytes(&header));
            drop(validated);
            for file_type in [2, 6, 8] {
                header[12..16].copy_from_slice(&encode(file_type));
                std::fs::write(&object, &header).unwrap();
                assert!(validate_and_hash(&object, false).is_err());
            }
            header[12..16].copy_from_slice(&encode(1));
            std::fs::write(&object, &header[..header_size - 1]).unwrap();
            assert!(validate_and_hash(&object, true).is_err());
            header[16..20].copy_from_slice(&encode(1));
            header[20..24].copy_from_slice(&encode(8));
            std::fs::write(&object, &header).unwrap();
            assert!(validate_and_hash(&object, true).is_err());
        }
        for magic in [[0xca, 0xfe, 0xba, 0xbe], [0xca, 0xfe, 0xba, 0xbf]] {
            let mut header = [0; 32];
            header[..4].copy_from_slice(&magic);
            std::fs::write(&object, header).unwrap();
            assert!(validate_and_hash(&object, true).is_err());
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

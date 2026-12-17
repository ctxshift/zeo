use crate::config::ArtifactKind;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CrossTarget {
    LinuxX64,
    LinuxArm64,
    MacArm64,
}

impl CrossTarget {
    pub(crate) fn select(target: (&str, &str)) -> Result<Self, String> {
        Self::from_tuple(target).ok_or_else(|| {
            let (arch, os) = target;
            format!(
                "cannot build native target {arch}-{os}; supported cross targets are x86_64-linux, aarch64-linux, and aarch64-macos; use zeo check or zeo emit-c for other targets"
            )
        })
    }

    pub(super) fn host() -> Option<Self> {
        Self::from_tuple((std::env::consts::ARCH, std::env::consts::OS))
    }

    fn from_tuple(target: (&str, &str)) -> Option<Self> {
        match target {
            ("x86_64", "linux") => Some(Self::LinuxX64),
            ("aarch64", "linux") => Some(Self::LinuxArm64),
            ("aarch64", "macos") => Some(Self::MacArm64),
            _ => None,
        }
    }

    pub(super) fn zig_target(self) -> &'static str {
        match self {
            Self::LinuxX64 => "x86_64-linux-gnu",
            Self::LinuxArm64 => "aarch64-linux-gnu",
            Self::MacArm64 => "aarch64-macos",
        }
    }

    pub(crate) fn os(self) -> &'static str {
        match self {
            Self::LinuxX64 | Self::LinuxArm64 => "linux",
            Self::MacArm64 => "macos",
        }
    }

    pub(super) fn validate_input(self, path: &Path, kind: ArtifactKind) -> Result<(), String> {
        let archive = is_archive(path);
        if archive && kind == ArtifactKind::StaticLibrary {
            return Err("static-library builds accept object link inputs; link dependent libraries into the consuming image".into());
        }
        self.validate_file(path, None, archive)
            .map(|_| ())
            .map_err(|error| {
                format!(
                    "link input '{}' for native target {self}: {error}",
                    path.display()
                )
            })
    }

    pub(super) fn validate_output(self, path: &Path, kind: ArtifactKind) -> Result<(), String> {
        self.validate_file(path, Some(kind), kind == ArtifactKind::StaticLibrary)
            .map(|_| ())
            .map_err(|error| format!(
                "linker output '{}' does not match native target {self} and requested {kind:?} kind: {error}; check the C driver arguments and target SDK",
                path.display()
            ))
    }

    pub(super) fn macos_minimum(
        path: &Path,
        kind: Option<ArtifactKind>,
    ) -> Result<Option<MacosDeployment>, String> {
        Self::MacArm64
            .validate_file(path, kind, kind.is_none() && is_archive(path))
            .map(|minimum| minimum.filter(|version| version.0 != 0))
            .map_err(|error| format!("macOS deployment target for '{}': {error}", path.display()))
    }

    fn validate_file(
        self,
        path: &Path,
        kind: Option<ArtifactKind>,
        archive: bool,
    ) -> Result<Option<MacosDeployment>, String> {
        let mut file = File::open(path).map_err(|error| error.to_string())?;
        if archive {
            self.validate_archive(&mut file, kind.is_some())
        } else {
            let len = file.metadata().map_err(|error| error.to_string())?.len();
            self.validate_header(&mut file, len, kind)
        }
    }

    fn validate_header(
        self,
        file: &mut File,
        len: u64,
        kind: Option<ArtifactKind>,
    ) -> Result<Option<MacosDeployment>, String> {
        let mut header = [0; 32];
        if len < header.len() as u64 {
            return Err("truncated native header".into());
        }
        file.read_exact(&mut header)
            .map_err(|error| error.to_string())?;
        let matches = match self {
            Self::LinuxX64 | Self::LinuxArm64 => {
                let machine = if self == Self::LinuxX64 { 62 } else { 183 };
                header.starts_with(b"\x7fELF\x02\x01\x01")
                    && matches!(header[7], 0 | 3)
                    && header[18..20] == u16::to_le_bytes(machine)
                    && match kind {
                        None => header[16..18] == [1, 0],
                        Some(ArtifactKind::Executable) => matches!(header[16..18], [2 | 3, 0]),
                        Some(ArtifactKind::SharedLibrary) => header[16..18] == [3, 0],
                        _ => false,
                    }
            }
            Self::MacArm64 => {
                header.starts_with(&[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1])
                    && match kind {
                        None => header[12..16] == [1, 0, 0, 0],
                        Some(ArtifactKind::Executable) => header[12..16] == [2, 0, 0, 0],
                        Some(ArtifactKind::SharedLibrary) => header[12..16] == [6, 0, 0, 0],
                        _ => false,
                    }
            }
        };
        if !matches {
            return Err(format!(
                "expected a target-matching {} header",
                if kind.is_some() {
                    "native image"
                } else {
                    "native object (ELF or thin Mach-O, with no LLVM bitcode)"
                }
            ));
        }
        if self == Self::MacArm64 {
            return macos_platform_minimum(file, &header, len).map(Some);
        } else if let Some(kind) = kind
            && header[16..18] == [3, 0]
        {
            let pie = elf_is_pie(file, len)?;
            match (kind, pie) {
                (ArtifactKind::Executable, false) => {
                    return Err("found an ELF shared library instead of an executable".into());
                }
                (ArtifactKind::SharedLibrary, true) => {
                    return Err(
                        "found an ELF position-independent executable instead of a shared library"
                            .into(),
                    );
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn validate_archive(
        self,
        file: &mut File,
        is_output: bool,
    ) -> Result<Option<MacosDeployment>, String> {
        let mut magic = [0; 8];
        file.read_exact(&mut magic)
            .map_err(|error| error.to_string())?;
        if &magic != b"!<arch>\n" {
            return Err("expected a regular self-contained native archive".into());
        }
        let len = file.metadata().map_err(|error| error.to_string())?.len();
        let mut offset = 8;
        let mut has_object = false;
        let mut minimum = None;
        while offset < len {
            let (header, size) = archive_member(file, offset, len).map_err(|error| {
                format!("invalid native archive member at byte {offset}: {error}")
            })?;
            let name = header[..16].trim_ascii_end();
            // BSD stores long names in the member body. GNU stores its name table separately.
            let mut extended = [0; 32];
            let (name, contents_len) = if let Some(length) = name.strip_prefix(b"#1/") {
                let length: u64 = std::str::from_utf8(length)
                    .map_err(|_| "invalid BSD archive name length")?
                    .trim()
                    .parse()
                    .map_err(|_| "invalid BSD archive name length")?;
                let contents_len = size
                    .checked_sub(length)
                    .ok_or("BSD archive name exceeds member size")?;
                let prefix = usize::try_from(length.min(32)).unwrap();
                file.read_exact(&mut extended[..prefix])
                    .map_err(|error| error.to_string())?;
                file.seek(SeekFrom::Start(offset + 60 + length))
                    .map_err(|error| error.to_string())?;
                let name_end = extended[..prefix]
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(prefix);
                (&extended[..name_end], contents_len)
            } else {
                (name, size)
            };
            if !matches!(
                name,
                b"/" | b"//"
                    | b"/SYM64/"
                    | b"__.SYMDEF"
                    | b"__.SYMDEF/"
                    | b"__.SYMDEF SORTED"
                    | b"__.SYMDEF_64"
                    | b"__.SYMDEF_64 SORTED"
            ) {
                let member_minimum =
                    self.validate_header(file, contents_len, None)
                        .map_err(|error| {
                            format!(
                                "archive member '{}': {error}",
                                String::from_utf8_lossy(name)
                            )
                        })?;
                minimum = minimum.max(member_minimum);
                has_object = true;
            }
            offset += 60 + size + size % 2;
        }
        if is_output && !has_object {
            return Err("archive contains no target objects".into());
        }
        Ok(minimum)
    }
}

impl fmt::Display for CrossTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LinuxX64 => "x86_64-linux",
            Self::LinuxArm64 => "aarch64-linux",
            Self::MacArm64 => "aarch64-macos",
        })
    }
}

fn is_archive(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("a") || ext.eq_ignore_ascii_case("lib"))
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct MacosDeployment(u32);

impl MacosDeployment {
    pub(super) fn requested() -> Result<Option<Self>, String> {
        let Some(raw) = std::env::var_os("MACOSX_DEPLOYMENT_TARGET").filter(|raw| !raw.is_empty())
        else {
            return Ok(None);
        };
        raw.to_str().and_then(Self::parse).map(Some).ok_or_else(|| {
            format!(
                "invalid MACOSX_DEPLOYMENT_TARGET '{}'; expected major[.minor[.patch]]",
                raw.to_string_lossy()
            )
        })
    }

    fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split('.');
        let major: u16 = parts.next()?.parse().ok()?;
        let minor: u8 = parts.next().unwrap_or("0").parse().ok()?;
        let patch: u8 = parts.next().unwrap_or("0").parse().ok()?;
        (major != 0 && parts.next().is_none()).then_some(Self(
            u32::from(major) << 16 | u32::from(minor) << 8 | u32::from(patch),
        ))
    }
}

impl fmt::Display for MacosDeployment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}.{}.{}",
            self.0 >> 16,
            (self.0 >> 8) & 0xff,
            self.0 & 0xff
        )
    }
}

fn macos_platform_minimum(
    file: &mut File,
    header: &[u8; 32],
    len: u64,
) -> Result<MacosDeployment, String> {
    let mut remaining = u64::from(read_u32(header, 20));
    if remaining > len - 32 {
        return Err("Mach-O load commands exceed the file or archive member length".into());
    }
    let mut offset = file.stream_position().map_err(|error| error.to_string())?;
    let mut minimum = None;
    for _ in 0..read_u32(header, 16) {
        let mut command = [0; 8];
        if remaining < command.len() as u64 {
            return Err("truncated Mach-O load command".into());
        }
        file.read_exact(&mut command)
            .map_err(|error| error.to_string())?;
        let size = u64::from(read_u32(&command, 4));
        if !(8..=remaining).contains(&size) {
            return Err("invalid Mach-O load command size".into());
        }
        let command_minimum = match read_u32(&command, 0) {
            // LC_VERSION_MIN_MACOSX and LC_BUILD_VERSION (platform macOS = 1).
            0x24 if size >= 16 => {
                let mut version = [0; 4];
                file.read_exact(&mut version)
                    .map_err(|error| error.to_string())?;
                Some(MacosDeployment(u32::from_le_bytes(version)))
            }
            0x32 if size >= 24 => {
                let mut build = [0; 16];
                file.read_exact(&mut build)
                    .map_err(|error| error.to_string())?;
                let platform = read_u32(&build, 0);
                if platform != 1 {
                    return Err(format!(
                        "expected macOS Mach-O platform, found platform {platform}"
                    ));
                }
                if 24 + u64::from(read_u32(&build, 12)) * 8 > size {
                    return Err("invalid Mach-O build version command size".into());
                }
                Some(MacosDeployment(read_u32(&build, 4)))
            }
            0x24 | 0x32 => return Err("truncated Mach-O platform load command".into()),
            // LC_VERSION_MIN_IPHONEOS, LC_VERSION_MIN_TVOS, LC_VERSION_MIN_WATCHOS.
            0x25 | 0x2f | 0x30 => {
                return Err(
                    "expected macOS Mach-O platform, found a different Apple platform".into(),
                );
            }
            _ => None,
        };
        minimum = minimum.max(command_minimum);
        remaining -= size;
        offset += size;
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| error.to_string())?;
    }
    if remaining != 0 {
        return Err("invalid Mach-O load commands length".into());
    }
    minimum.ok_or_else(|| "expected a macOS Mach-O platform load command".into())
}

fn elf_is_pie(file: &mut File, len: u64) -> Result<bool, String> {
    // The caller has read the first 32 bytes of an ELF64 little-endian header.
    let mut header_end = [0; 32];
    file.read_exact(&mut header_end)
        .map_err(|error| error.to_string())?;
    let offset = read_u64(&header_end, 0);
    let entry_size = u64::from(u16::from_le_bytes(header_end[22..24].try_into().unwrap()));
    let count = u64::from(u16::from_le_bytes(header_end[24..26].try_into().unwrap()));
    if entry_size != 56
        || offset < 64
        || len
            .checked_sub(offset)
            .is_none_or(|available| available < count * entry_size)
    {
        return Err("invalid ELF program header table".into());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    for _ in 0..count {
        let mut entry = [0; 56];
        file.read_exact(&mut entry)
            .map_err(|error| error.to_string())?;
        if read_u32(&entry, 0) == 2 {
            // PT_DYNAMIC
            return elf_dynamic_is_pie(file, len, read_u64(&entry, 8), read_u64(&entry, 32));
        }
    }
    Ok(false)
}

fn elf_dynamic_is_pie(file: &mut File, len: u64, offset: u64, size: u64) -> Result<bool, String> {
    if !size.is_multiple_of(16)
        || len
            .checked_sub(offset)
            .is_none_or(|available| available < size)
    {
        return Err("invalid ELF dynamic table".into());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    for _ in 0..size / 16 {
        let mut entry = [0; 16];
        file.read_exact(&mut entry)
            .map_err(|error| error.to_string())?;
        match read_u64(&entry, 0) {
            0 => break, // DT_NULL
            // DT_FLAGS_1 and DF_1_PIE distinguish a PIE from a shared library,
            // including static PIE without an ELF interpreter.
            0x6fff_fffb => return Ok(read_u64(&entry, 8) & 0x0800_0000 != 0),
            _ => {}
        }
    }
    Ok(false)
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[cfg(windows)]
pub(super) fn validate_windows_output(path: &Path, kind: ArtifactKind) -> Result<(), String> {
    let validate = || -> io::Result<bool> {
        let mut file = File::open(path)?;
        if kind == ArtifactKind::StaticLibrary {
            let mut magic = [0; 8];
            file.read_exact(&mut magic)?;
            return Ok(&magic == b"!<arch>\n");
        }
        let mut dos = [0; 64];
        file.read_exact(&mut dos)?;
        if !dos.starts_with(b"MZ") {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(u64::from(read_u32(&dos, 60))))?;
        let mut pe = [0; 24];
        file.read_exact(&mut pe)?;
        let machine = u16::from_le_bytes(pe[4..6].try_into().unwrap());
        let flags = u16::from_le_bytes(pe[22..24].try_into().unwrap());
        let machine_matches = match std::env::consts::ARCH {
            "x86" => machine == 0x14c,
            "x86_64" => machine == 0x8664,
            "aarch64" => machine == 0xaa64,
            _ => true,
        };
        // IMAGE_FILE_EXECUTABLE_IMAGE and IMAGE_FILE_DLL.
        Ok(pe.starts_with(b"PE\0\0")
            && machine_matches
            && flags & 2 != 0
            && (flags & 0x2000 != 0) == (kind == ArtifactKind::SharedLibrary))
    };
    match validate() {
        Ok(true) => Ok(()),
        result => Err(format!(
            "linker output '{}' does not match native target {}-windows and requested {kind:?} kind{}",
            path.display(),
            std::env::consts::ARCH,
            result
                .err()
                .map_or_else(String::new, |error| format!(": {error}")),
        )),
    }
}

fn archive_member(file: &mut File, offset: u64, len: u64) -> io::Result<([u8; 60], u64)> {
    let remaining = len.checked_sub(offset + 60).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "truncated archive member header",
        )
    })?;
    file.seek(SeekFrom::Start(offset))?;
    let mut header = [0; 60];
    file.read_exact(&mut header)?;
    let size = std::str::from_utf8(&header[48..58])
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .filter(|size| size + size % 2 <= remaining);
    match size {
        Some(size) if &header[58..] == b"`\n" => Ok((header, size)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid archive member header",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mach_archive_validation_is_bounded_and_checks_every_platform() {
        let dir = std::env::temp_dir().join(format!("zeo-mach-archive-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let _scratch = crate::Scratch(dir.clone());
        let archive = dir.join("libprobe.a");
        let object = |platform: u8, major: u8| {
            let mut object = [0; 56];
            object[..8].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]);
            object[12] = 1; // MH_OBJECT
            object[16] = 1; // ncmds
            object[20] = 24; // sizeofcmds
            object[32] = 0x32; // LC_BUILD_VERSION
            object[36] = 24; // cmdsize
            object[40] = platform;
            object[46] = major; // minos major byte
            object
        };
        let macos = object(1, 13);
        let newer_macos = object(1, 15);
        let ios = object(2, 17);
        let write_archive = |first: &[u8], last: &[u8]| {
            let mut bytes = b"!<arch>\n".to_vec();
            for (name, member) in [("first.o", first), ("last.o", last)] {
                let mut header = [b' '; 60];
                header[..name.len()].copy_from_slice(name.as_bytes());
                let len = member.len().to_string();
                header[48..48 + len.len()].copy_from_slice(len.as_bytes());
                header[58..].copy_from_slice(b"`\n");
                bytes.extend(header);
                bytes.extend(member);
            }
            std::fs::write(&archive, bytes).unwrap();
        };
        write_archive(&macos, &newer_macos);
        CrossTarget::MacArm64
            .validate_output(&archive, ArtifactKind::StaticLibrary)
            .unwrap();
        assert_eq!(
            CrossTarget::macos_minimum(&archive, None).unwrap(),
            MacosDeployment::parse("15.0"),
        );
        write_archive(&macos, &ios);
        let error = CrossTarget::MacArm64
            .validate_output(&archive, ArtifactKind::StaticLibrary)
            .unwrap_err();
        assert!(
            error.contains("last.o") && error.contains("found platform 2"),
            "{error}"
        );
        write_archive(&macos[..32], &macos);
        let error = CrossTarget::MacArm64
            .validate_output(&archive, ArtifactKind::StaticLibrary)
            .unwrap_err();
        assert!(
            error.contains("first.o") && error.contains("archive member length"),
            "{error}"
        );
    }
}

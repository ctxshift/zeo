use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// Paths opened or unsuccessfully searched by one invocation of Apple ld.
pub struct AppleLinkDependencies {
    pub inputs: BTreeSet<PathBuf>,
    pub missing: BTreeSet<PathBuf>,
}

/// Decode the NUL-terminated opcode/path records from Apple's `-dependency_info`.
/// The version and expected output bracket the report. Unknown layouts are misses.
pub fn parse_apple_link_dependencies(bytes: &[u8], output: &Path) -> Option<AppleLinkDependencies> {
    let mut bytes = bytes;
    let mut record = || {
        let (&op, rest) = bytes.split_first()?;
        let end = rest.iter().position(|&byte| byte == 0)?;
        let value = std::str::from_utf8(&rest[..end]).ok()?;
        bytes = &rest[end + 1..];
        Some((op, value))
    };
    let (op, version) = record()?;
    if op != 0x00 || !version.starts_with("@(#)PROGRAM:ld ") {
        return None;
    }
    let mut inputs = BTreeSet::new();
    let mut missing = BTreeSet::new();
    loop {
        let (op, value) = record()?;
        let path = Path::new(value);
        if !value.starts_with('/')
            || value.starts_with("//")
            || path.components().any(|part| part == Component::ParentDir)
        {
            return None;
        }
        match op {
            0x10 if path != output => inputs.insert(path.to_path_buf()),
            0x11 if path != output => missing.insert(path.to_path_buf()),
            0x40 if path == output => break,
            _ => return None,
        };
    }
    if !bytes.is_empty() || inputs.is_empty() || !inputs.is_disjoint(&missing) {
        return None;
    }
    Some(AppleLinkDependencies { inputs, missing })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_apple_link_inputs_and_unsuccessful_searches() {
        let report = b"\x00@(#)PROGRAM:ld PROJECT:ld-1167.5\n\0\x10/sdk with spaces/libSystem.tbd\0\x11/local/libSystem.dylib\0\x40/out\0";
        let observed = parse_apple_link_dependencies(report, Path::new("/out")).unwrap();
        assert!(
            observed
                .inputs
                .contains(Path::new("/sdk with spaces/libSystem.tbd"))
        );
        assert!(
            observed
                .missing
                .contains(Path::new("/local/libSystem.dylib"))
        );
    }

    #[test]
    fn rejects_incomplete_or_ambiguous_apple_link_reports() {
        let prefix = b"\x00@(#)PROGRAM:ld PROJECT:ld-1167.5\n\0\x10/sdk/libSystem.tbd\0";
        for tail in [
            &b""[..],
            b"\x40/out",
            b"\x40/other\0",
            b"\x40/out\0\x10/extra\0",
            b"\x12/unknown\0\x40/out\0",
            b"\x11/sdk/libSystem.tbd\0\x40/out\0",
            b"\x11/dir/../path\0\x40/out\0",
            b"\x10/\xff\0\x40/out\0",
            b"\x11relative\0\x40/out\0",
        ] {
            let report = [prefix.as_slice(), tail].concat();
            assert!(
                parse_apple_link_dependencies(&report, Path::new("/out")).is_none(),
                "accepted invalid tail {tail:?}"
            );
        }
    }
}

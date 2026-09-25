use std::io;
use std::path::Path;

pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    // Preserve fixture line numbers while importing the namespace used by migrated snippets.
    let path = path.as_ref();
    let bytes = contents.as_ref();
    if path.extension().is_some_and(|extension| extension == "zeo")
        && let Ok(source) = std::str::from_utf8(bytes)
        && source.contains("std.")
        && !source.contains("use std;")
    {
        let mut qualified = bytes.to_vec();
        qualified.extend_from_slice(b"\nuse std;\n");
        return std::fs::write(path, qualified);
    }
    std::fs::write(path, bytes)
}

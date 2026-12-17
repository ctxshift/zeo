use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

pub(super) fn prepare(command: Command, path: &Path, msvc: bool) -> Result<Command, String> {
    prepare_prefixed(command, path, msvc, 0)
}

pub(super) fn prepare_prefixed(
    command: Command,
    path: &Path,
    msvc: bool,
    prefix_len: usize,
) -> Result<Command, String> {
    // Leave room for the executable, quoting, and Windows driver forwarding.
    let length: usize = command.get_args().map(|arg| arg.len() * 2 + 3).sum();
    if length < 8_000 {
        return Ok(command);
    }
    write_response(&command, path, msvc, prefix_len)
}

pub(super) fn force(command: &Command, path: &Path, msvc: bool) -> Result<Command, String> {
    write_response(command, path, msvc, 0)
}

fn write_response(
    command: &Command,
    path: &Path,
    msvc: bool,
    prefix_len: usize,
) -> Result<Command, String> {
    let arguments: Vec<_> = command.get_args().skip(prefix_len).collect();
    let contents = if msvc {
        msvc_arguments(&arguments)?
    } else {
        gnu_arguments(&arguments)
    };
    std::fs::write(path, contents)
        .map_err(|e| format!("native response file '{}': {e}", path.display()))?;
    let mut response = Command::new(command.get_program());
    response.args(command.get_args().take(prefix_len));
    let mut argument = OsString::from("@");
    argument.push(path);
    response.arg(argument);
    if let Some(directory) = command.get_current_dir() {
        response.current_dir(directory);
    }
    for (key, value) in command.get_envs() {
        if let Some(value) = value {
            response.env(key, value);
        } else {
            response.env_remove(key);
        }
    }
    Ok(response)
}

#[cfg_attr(
    windows,
    expect(
        clippy::unnecessary_wraps,
        reason = "non-Windows builds reject non-UTF-8 arguments"
    )
)]
fn msvc_arguments(arguments: &[&OsStr]) -> Result<Vec<u8>, String> {
    let mut output = vec![0xfeffu16];
    for argument in arguments {
        #[cfg(windows)]
        let units = {
            use std::os::windows::ffi::OsStrExt;
            argument.encode_wide().collect::<Vec<_>>()
        };
        #[cfg(not(windows))]
        let units = argument
            .to_str()
            .ok_or("MSVC response arguments must be Unicode on this host")?
            .encode_utf16()
            .collect::<Vec<_>>();
        output.push(34);
        let mut slashes = 0;
        for unit in units {
            if unit == 92 {
                slashes += 1;
                continue;
            }
            output.extend(std::iter::repeat_n(
                92,
                if unit == 34 { slashes * 2 + 1 } else { slashes },
            ));
            output.push(unit);
            slashes = 0;
        }
        output.extend(std::iter::repeat_n(92, slashes * 2));
        // Keep /link and all its options on the same response-file line.
        output.extend([34, 32]);
    }
    Ok(output.into_iter().flat_map(u16::to_le_bytes).collect())
}

fn gnu_arguments(arguments: &[&OsStr]) -> Vec<u8> {
    let mut output = Vec::new();
    for argument in arguments {
        output.push(b'"');
        for &byte in argument.as_encoded_bytes() {
            if matches!(byte, b'"' | b'\\') {
                output.push(b'\\');
            }
            output.push(byte);
        }
        output.extend(b"\"\n");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forces_a_response_file_for_a_short_command() {
        let root = std::env::temp_dir().join(format!("zeo forced response {}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let file = root.join("archive.rsp");
        let mut command = Command::new("ar");
        command.args(["rcs", "answer.a", "member.o"]);
        let response = force(&command, &file, false).unwrap();
        let mut expected = OsString::from("@");
        expected.push(&file);
        assert!(response.get_args().eq([expected.as_os_str()]));
        assert_eq!(
            std::fs::read(file).unwrap(),
            b"\"rcs\"\n\"answer.a\"\n\"member.o\"\n"
        );
    }

    #[test]
    fn quotes_empty_arguments_quotes_and_trailing_backslashes() {
        let args = [
            OsStr::new(""),
            OsStr::new("a b"),
            OsStr::new("a\"b"),
            OsStr::new("C:\\tail\\"),
        ];
        let encoded = msvc_arguments(&args).unwrap();
        let units: Vec<_> = encoded
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        assert_eq!(units[0], 0xfeff);
        assert_eq!(
            String::from_utf16(&units[1..]).unwrap(),
            "\"\" \"a b\" \"a\\\"b\" \"C:\\tail\\\\\" "
        );
        assert_eq!(
            gnu_arguments(&args),
            b"\"\"\n\"a b\"\n\"a\\\"b\"\n\"C:\\\\tail\\\\\"\n"
        );
    }
}

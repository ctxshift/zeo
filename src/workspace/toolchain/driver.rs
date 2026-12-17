use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

pub(super) struct Driver {
    pub(super) program: OsString,
    pub(super) args: Vec<String>,
}

impl Driver {
    pub(super) fn parse(value: OsString) -> Result<Self, String> {
        if value.is_empty() {
            return Err(
                "CC must name a C compiler executable; omit CC to use the platform default".into(),
            );
        }
        // Resolve the whole value first so existing unquoted paths with spaces still work.
        if let Some(program) = super::resolve(&value) {
            return Ok(Self {
                program: program.into_os_string(),
                args: Vec::new(),
            });
        }
        let Some(text) = value
            .to_str()
            .filter(|text| text.starts_with(['\'', '"']) || text.contains(char::is_whitespace))
        else {
            return Ok(Self {
                program: value,
                args: Vec::new(),
            });
        };
        #[cfg(windows)]
        let words = split_windows_arguments(text);
        #[cfg(not(windows))]
        let words = shlex::split(text);
        let words = words.ok_or(
            "invalid quoting in CC; quote an executable path with spaces before its arguments",
        )?;
        let (program, args) = words
            .split_first()
            .filter(|(program, _)| !program.is_empty())
            .ok_or("CC must name a C compiler executable; omit CC to use the platform default")?;
        if !args.is_empty()
            && cfg!(windows)
            && Path::new(program).extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd")
            })
        {
            return Err(
                "CC with arguments requires an executable; Windows batch scripts require a shell"
                    .into(),
            );
        }
        Ok(Self {
            program: super::resolve(OsStr::new(program))
                .map_or_else(|| program.into(), std::path::PathBuf::into_os_string),
            args: args.to_vec(),
        })
    }

    pub(super) fn is_zig(&self) -> bool {
        super::compiler_stem(Path::new(&self.program)) == "zig"
            && self.args.first().is_some_and(|arg| arg == "cc")
    }

    pub(super) fn probe_kind(
        &self,
        msvc: bool,
        env: &[(&str, &OsStr)],
    ) -> Option<zeo_build::native::DriverKind> {
        if self.args.is_empty() {
            return zeo_build::native::probe_driver_kind(Path::new(&self.program), msvc, env);
        }
        let output = Command::new(&self.program)
            .args(&self.args)
            .arg("--version")
            .envs(env.iter().copied())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| {
                zeo_build::native::detect_driver_kind(
                    &String::from_utf8_lossy(&output.stdout),
                    msvc,
                )
            })
            .flatten()
    }
}

#[cfg(any(windows, test))]
fn split_windows_arguments(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|ch| ch.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            return Some(words);
        }
        let mut word = String::new();
        let mut quoted = false;
        while let Some(ch) = chars.next() {
            match ch {
                ch if !quoted && ch.is_whitespace() => break,
                '"' if quoted && chars.next_if_eq(&'"').is_some() => word.push('"'),
                '"' => quoted = !quoted,
                '\\' => {
                    let mut count = 1;
                    while chars.next_if_eq(&'\\').is_some() {
                        count += 1;
                    }
                    // Backslashes are path characters except directly before
                    // a double quote, where pairs encode literal backslashes.
                    if chars.peek() == Some(&'"') {
                        word.extend(std::iter::repeat_n('\\', count / 2));
                        if count % 2 != 0 {
                            chars.next();
                            word.push('"');
                        }
                    } else {
                        word.extend(std::iter::repeat_n('\\', count));
                    }
                }
                _ => word.push(ch),
            }
        }
        if quoted {
            return None;
        }
        words.push(word);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_arguments_preserve_path_separators_and_quotes() {
        assert_eq!(
            split_windows_arguments(
                r#"C:\Tools\zig.exe cc -IC:\SDK\include -I"C:\A B\include" "\\server\share\dir\\" "x\"y" "" "$NO_EXPANSION" -DLETTER='x'"#
            )
            .unwrap(),
            [
                r"C:\Tools\zig.exe",
                "cc",
                r"-IC:\SDK\include",
                r"-IC:\A B\include",
                r"\\server\share\dir\",
                "x\"y",
                "",
                "$NO_EXPANSION",
                "-DLETTER='x'",
            ],
        );
        assert!(split_windows_arguments(r#"C:\Tools\zig.exe "cc"#).is_none());
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_arguments_keep_shell_word_quoting_without_expansion() {
        let driver =
            Driver::parse(r#"zeo-test-driver dir\ with\ spaces '$VAR' "\$VAR" '#literal'"#.into())
                .unwrap();
        assert_eq!(driver.args, ["dir with spaces", "$VAR", "$VAR", "#literal"]);
    }

    #[test]
    fn resolves_literal_paths_and_parses_fixed_arguments_without_expansion() {
        let root =
            std::env::temp_dir().join(format!("zeo compiler arguments {}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let _scratch = crate::Scratch(root.clone());
        let program = root.join(format!("zig{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&program, []).unwrap();

        let literal = Driver::parse(program.as_os_str().into()).unwrap();
        assert_eq!(literal.program, program.as_os_str());
        assert!(literal.args.is_empty());

        let prefixed = Driver::parse(
            format!(
                r#""{}" cc "-DVALUE=one two" "$NO_EXPANSION" ";""#,
                program.display()
            )
            .into(),
        )
        .unwrap();
        assert_eq!(prefixed.program, program.as_os_str());
        assert_eq!(
            prefixed.args,
            ["cc", "-DVALUE=one two", "$NO_EXPANSION", ";"]
        );
        assert!(prefixed.is_zig());
        assert!(Driver::parse(r#""zig cc"#.into()).is_err());
    }
}

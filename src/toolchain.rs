use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Toolchain {
    compiler: OsString,
    msvc: bool,
}

impl Toolchain {
    pub fn new() -> Result<Self, String> {
        let compiler = std::env::var_os("CC")
            .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
        if compiler.is_empty() {
            return Err(
                "CC must name a C compiler executable; omit CC to use the platform default".into(),
            );
        }
        let stem = Path::new(&compiler)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let msvc = matches!(stem.as_str(), "cl" | "clang-cl");
        Ok(Self { compiler, msvc })
    }
    pub fn compile(&self, source: &Path, object: &Path) -> Result<(), String> {
        let mut command = Command::new(&self.compiler);
        if self.msvc {
            command
                .args(["/nologo", "/std:c11", "/TC", "/Od", "/c"])
                .arg(path_option("/Fo", object));
        } else {
            command
                .args(["-std=c11", "-pedantic-errors", "-O0", "-c"])
                .arg("-o")
                .arg(object);
        }
        command.arg(source);
        self.run(command)
    }
    pub fn link(&self, objects: &[PathBuf], executable: &Path) -> Result<(), String> {
        let mut command = Command::new(&self.compiler);
        if self.msvc {
            command.arg("/nologo").arg(path_option("/Fe", executable));
        } else {
            command.arg("-o").arg(executable);
        }
        command.args(objects);
        self.run(command)
    }
    fn run(&self, mut command: Command) -> Result<(), String> {
        let result = command.output().map_err(|error| format!("cannot run C compiler '{}': {error}. Set CC to a C11 compiler executable (cl/clang-cl or a GCC/Clang-compatible driver); for MSVC, use a Developer Command Prompt", self.compiler.to_string_lossy()))?;
        if !result.status.success() {
            return Err(format!(
                "C compiler '{}' failed ({}):\n{}{}",
                self.compiler.to_string_lossy(),
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(())
    }
}

fn path_option(option: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(option);
    argument.push(path);
    argument
}

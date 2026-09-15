mod c;
mod check;
mod syntax;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 4 || args[2] != "-o" || (args[0] != "build" && args[0] != "emit-c") {
        return Err("usage: chalk <build|emit-c> SOURCE -o OUTPUT".into());
    }
    let source_path = Path::new(&args[1]);
    let output = Path::new(&args[3]);
    let source = std::fs::read_to_string(source_path)
        .map_err(|error| format!("{}: {error}", source_path.display()))?;
    if output.canonicalize().ok() == source_path.canonicalize().ok() {
        return Err("output must differ from the source file".into());
    }
    let program = syntax::parse(&source)
        .and_then(check::check)
        .map_err(|error| error.render(source_path, &source))?;
    let generated = c::emit(&program);
    if args[0] == "emit-c" {
        return std::fs::write(output, generated).map_err(|error| error.to_string());
    }
    build(&generated, output)
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn build(generated: &str, output: &Path) -> Result<(), String> {
    let compiler =
        std::env::var_os("CC").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
    if compiler.is_empty() {
        return Err(
            "CC must name a C compiler executable; omit CC to use the platform default".into(),
        );
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Keep ordinary absolute paths: MSVC does not accept the verbatim Windows
    // paths produced by canonicalize() as source-file arguments.
    let parent =
        std::path::absolute(parent).map_err(|error| format!("output directory: {error}"))?;
    let scratch_path = parent.join(format!(".chalk-{}", std::process::id()));
    std::fs::create_dir(&scratch_path)
        .map_err(|error| format!("create build directory: {error}"))?;
    let scratch = Scratch(scratch_path);
    let c_path = scratch.0.join("program.c");
    let executable = scratch
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&c_path, generated).map_err(|error| error.to_string())?;
    let stem = Path::new(&compiler)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut command = Command::new(&compiler);
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        command
            .args(["/nologo", "/std:c11", "/TC", "/Od"])
            .arg(path_option("/Fo", &scratch.0.join("program.obj")))
            .arg(path_option("/Fe", &executable));
    } else {
        command
            .args(["-std=c11", "-pedantic-errors", "-O0"])
            .arg("-o")
            .arg(&executable);
    }
    let result = command.arg(&c_path)
        .output()
        .map_err(|error| format!(
            "cannot run C compiler '{}': {error}. Set CC to a C11 compiler executable (cl/clang-cl or a GCC/Clang-compatible driver); for MSVC, use a Developer Command Prompt",
            compiler.to_string_lossy()
        ))?;
    if !result.status.success() {
        return Err(format!(
            "C compiler '{}' failed ({}):\n{}{}",
            compiler.to_string_lossy(),
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    std::fs::rename(&executable, output).map_err(|error| format!("publish executable: {error}"))
}

fn path_option(option: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(option);
    argument.push(path);
    argument
}

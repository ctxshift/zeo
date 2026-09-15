mod c;
mod check;
mod syntax;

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
    let version = Command::new("zig")
        .arg("version")
        .output()
        .map_err(|error| format!("cannot run pinned C toolchain (zig 0.16.0): {error}"))?;
    if !version.status.success() || String::from_utf8_lossy(&version.stdout).trim() != "0.16.0" {
        return Err("bootstrap requires zig 0.16.0; run mise install".into());
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent
        .canonicalize()
        .map_err(|error| format!("output directory: {error}"))?;
    let scratch_path = parent.join(format!(".chalk-{}", std::process::id()));
    std::fs::create_dir(&scratch_path)
        .map_err(|error| format!("create build directory: {error}"))?;
    let scratch = Scratch(scratch_path);
    let c_path = scratch.0.join("program.c");
    let executable = scratch
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&c_path, generated).map_err(|error| error.to_string())?;
    let result = Command::new("zig")
        .args(["cc", "-std=c11", "-pedantic-errors", "-O0"])
        .arg(&c_path)
        .arg("-o")
        .arg(&executable)
        .output()
        .map_err(|error| format!("cannot run C compiler: {error}"))?;
    if !result.status.success() {
        return Err(format!(
            "C compiler failed:\n{}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    std::fs::rename(&executable, output).map_err(|error| format!("publish executable: {error}"))
}

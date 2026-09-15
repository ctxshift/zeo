mod c;
mod check;
mod project;
mod syntax;
mod toolchain;

use std::path::{Path, PathBuf};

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
    let project = project::Project::load(source_path)?;
    for source in &project.sources {
        if output.canonicalize().ok() == source.path.canonicalize().ok() {
            return Err("output must differ from the source file".into());
        }
    }
    let program = check::check(&project)?;
    let generated = c::emit(&program, project.sources.len());
    if args[0] == "emit-c" {
        if source_path.is_file() && generated.len() == 1 {
            return std::fs::write(output, &generated[0].code).map_err(|error| error.to_string());
        }
        std::fs::create_dir(output).map_err(|e| format!("create C output directory: {e}"))?;
        for unit in &generated {
            std::fs::write(
                output.join(format!(
                    "{}.c",
                    project::symbol(&project.sources[unit.file].logical)
                )),
                &unit.code,
            )
            .map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    build(&generated, output)
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn build(generated: &[c::Unit], output: &Path) -> Result<(), String> {
    let toolchain = toolchain::Toolchain::new()?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // MSVC needs ordinary absolute paths, not Windows verbatim paths.
    let parent = std::path::absolute(parent).map_err(|e| e.to_string())?;
    let scratch_path = parent.join(format!(".chalk-{}", std::process::id()));
    std::fs::create_dir(&scratch_path).map_err(|e| format!("create build directory: {e}"))?;
    let scratch = Scratch(scratch_path);
    let executable = scratch
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let mut objects = Vec::new();
    for unit in generated {
        let c_path = scratch.0.join(format!("unit{}.c", unit.file));
        let object = scratch.0.join(format!("unit{}.obj", unit.file));
        std::fs::write(&c_path, &unit.code).map_err(|e| e.to_string())?;
        toolchain.compile(&c_path, &object)?;
        objects.push(object);
    }
    toolchain.link(&objects, &executable)?;
    std::fs::rename(&executable, output).map_err(|error| format!("publish executable: {error}"))
}

mod c;
mod cache;
mod check;
mod fingerprint;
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
    if args.len() < 4 || args[2] != "-o" || (args[0] != "build" && args[0] != "emit-c") {
        return Err(
            "usage: chalk <build|emit-c> SOURCE -o OUTPUT [--cache-dir DIR] [--explain]".into(),
        );
    }
    let source_path = Path::new(&args[1]);
    let output = Path::new(&args[3]);
    let mut cache_directory = output
        .parent()
        .unwrap_or(Path::new("."))
        .join(".chalk-cache");
    let mut explain = false;
    let mut index = 4;
    while index < args.len() {
        if args[index] == "--explain" {
            explain = true;
        } else if args[index] == "--cache-dir" && index + 1 < args.len() {
            index += 1;
            cache_directory = PathBuf::from(&args[index]);
        } else {
            return Err(format!(
                "unknown or incomplete option: {}",
                args[index].to_string_lossy()
            ));
        }
        index += 1;
    }
    let project = project::Project::load(source_path)?;
    for source in &project.sources {
        if output.canonicalize().ok() == source.path.canonicalize().ok() {
            return Err("output must differ from the source file".into());
        }
    }
    let cache = if args[0] == "build" {
        Some(cache::Cache::open(&cache_directory, explain)?)
    } else {
        None
    };
    let program = if let Some(cache) = &cache {
        cache.checked(&project)?
    } else {
        check::check(&project)?
    };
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
    cache.unwrap().build(&project, &generated, output)
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

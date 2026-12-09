use crate::common;

mod borrows;
mod cli_basics;
mod dispatch;
mod ergonomics;
mod floats_conversions;
mod integers;
mod loops_compound;
mod modules_packages;
mod resources;
mod results_defer;
mod variants_aggregates;

use common::Workspace;
use std::path::Path;
use std::process::{Command, Output};

pub(crate) fn compile_float_driver(
    workspace: &Workspace,
    source: &Path,
    optimized: bool,
) -> Output {
    compile_float_driver_sources(workspace, &[source], optimized)
}

fn compile_float_driver_sources(
    workspace: &Workspace,
    sources: &[&Path],
    optimized: bool,
) -> Output {
    for source in sources {
        let mut contents = std::fs::read(source).unwrap();
        if !contents.ends_with(b"\n") {
            contents.push(b'\n');
            std::fs::write(source, contents).unwrap();
        }
    }
    let compiler = common::c_compiler();
    let stem = Path::new(&compiler)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut command = Command::new(compiler);
    if matches!(stem.as_str(), "cl" | "clang-cl") {
        command
            .args([
                "/nologo",
                "/std:c11",
                "/TC",
                "/fp:strict",
                if optimized { "/O2" } else { "/Od" },
            ])
            .arg(format!("/Fo{}\\", workspace.0.display()))
            .arg(format!("/Fe{}", workspace.executable().display()))
            .args(sources);
    } else {
        command
            .args([
                "-std=c11",
                "-pedantic-errors",
                "-ffp-contract=off",
                "-frounding-math",
                "-fexcess-precision=standard",
                if optimized { "-O3" } else { "-O0" },
            ])
            .arg("-o")
            .arg(workspace.executable())
            .args(sources)
            .arg("-lm");
    }
    command.output().unwrap()
}

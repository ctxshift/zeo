mod common;

#[path = "programs/borrows.rs"]
mod borrows;
#[path = "programs/cli_basics.rs"]
mod cli_basics;
#[path = "programs/dispatch.rs"]
mod dispatch;
#[path = "programs/ergonomics.rs"]
mod ergonomics;
#[path = "programs/floats_conversions.rs"]
mod floats_conversions;
#[path = "programs/integers.rs"]
mod integers;
#[path = "programs/loops_compound.rs"]
mod loops_compound;
#[path = "programs/modules_packages.rs"]
mod modules_packages;
#[path = "programs/resources.rs"]
mod resources;
#[path = "programs/results_defer.rs"]
mod results_defer;
#[path = "programs/variants_aggregates.rs"]
mod variants_aggregates;

use common::Workspace;
use std::path::Path;
use std::process::{Command, Output};

pub(crate) fn compile_float_driver(
    workspace: &Workspace,
    source: &Path,
    optimized: bool,
) -> Output {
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
            .arg(format!("/Fo{}", workspace.0.join("driver.obj").display()))
            .arg(format!("/Fe{}", workspace.executable().display()))
            .arg(source);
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
            .arg(source)
            .arg("-lm");
    }
    command.output().unwrap()
}

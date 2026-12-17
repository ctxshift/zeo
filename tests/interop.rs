mod common;

#[path = "interop/c_boundaries.rs"]
mod c_boundaries;
#[path = "interop/cpp_basics.rs"]
mod cpp_basics;
#[path = "interop/cpp_classes_reuse.rs"]
mod cpp_classes_reuse;
#[path = "interop/cpp_exceptions.rs"]
mod cpp_exceptions;
#[path = "interop/native_artifacts.rs"]
mod native_artifacts;
#[path = "interop/native_cross.rs"]
mod native_cross;

use common::Workspace;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub(crate) trait InteropExt {
    fn build(&self, source: &Path, output: &Path, kind: &str, inputs: &[&Path]) -> Output;
    fn emit(&self, source: &str) -> Output;
    fn native(&self, sources: &[&Path], optimized: bool) -> PathBuf;
}

impl InteropExt for Workspace {
    fn build(&self, source: &Path, output: &Path, kind: &str, inputs: &[&Path]) -> Output {
        let mut command = common::zeo_bin();
        command
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(output)
            .args(["--kind", kind, "--explain"]);
        for input in inputs {
            command.arg("--link-input").arg(input);
        }
        command.output().unwrap()
    }
    fn emit(&self, source: &str) -> Output {
        let input = self.0.join("input.zeo");
        common::write_source(&input, source).unwrap();
        common::zeo_bin()
            .arg("emit-c")
            .arg(input)
            .arg("-o")
            .arg(self.0.join("output.c"))
            .output()
            .unwrap()
    }

    fn native(&self, sources: &[&Path], optimized: bool) -> PathBuf {
        let compiler = std::env::var_os("CC")
            .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
        let msvc = matches!(
            Path::new(&compiler)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase()
                .as_str(),
            "cl" | "clang-cl"
        );
        let executable = self.0.join(if cfg!(windows) {
            "fixture.exe"
        } else {
            "fixture"
        });
        let mut command = Command::new(compiler);
        command.current_dir(&self.0);
        if msvc {
            command
                .args(["/nologo", "/std:c11", if optimized { "/O2" } else { "/Od" }])
                .arg(format!("/Fe{}", executable.display()));
        } else {
            command
                .args([
                    "-std=c11",
                    "-pedantic-errors",
                    if optimized { "-O2" } else { "-O0" },
                ])
                .arg("-o")
                .arg(&executable);
        }
        command.args(sources);
        success(&command.output().unwrap());
        executable
    }
}

pub(crate) fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

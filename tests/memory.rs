mod common;

#[path = "memory/buffers_allocators.rs"]
mod buffers_allocators;
#[path = "memory/jit_exec.rs"]
mod jit_exec;
#[path = "memory/raw_ops.rs"]
mod raw_ops;
#[path = "memory/regions.rs"]
mod regions;
#[path = "memory/slices.rs"]
mod slices;
#[path = "memory/typed_ptr.rs"]
mod typed_ptr;
use common::Workspace;
use std::process::Command;

pub(crate) trait MemoryExt {
    fn compile_driver(
        &self,
        driver: &std::path::Path,
        executable: &std::path::Path,
        optimized: bool,
    );
    fn emit(&self, source: &str) -> std::process::Output;
}

impl MemoryExt for Workspace {
    fn compile_driver(
        &self,
        driver: &std::path::Path,
        executable: &std::path::Path,
        optimized: bool,
    ) {
        let compiler = std::env::var_os("CC").unwrap_or_else(|| {
            if cfg!(windows) {
                "cl".into()
            } else {
                "cc".into()
            }
        });
        let stem = std::path::Path::new(&compiler)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        let mut command = Command::new(compiler);
        if matches!(stem.as_str(), "cl" | "clang-cl") {
            command
                .args([
                    "/nologo",
                    "/std:c17",
                    "/TC",
                    if optimized { "/O2" } else { "/Od" },
                ])
                .arg(format!("/Fo{}", self.0.join("driver.obj").display()))
                .arg(format!("/Fe{}", executable.display()))
                .arg(driver);
        } else {
            command
                .args([
                    "-std=c17",
                    "-pedantic-errors",
                    if optimized { "-O2" } else { "-O0" },
                ])
                .arg(driver)
                .arg("-o")
                .arg(executable);
        }
        let compile = command.output().unwrap();
        assert!(
            compile.status.success(),
            "{} {}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        );
    }
    fn emit(&self, source: &str) -> std::process::Output {
        common::zeo_bin()
            .arg("emit-c")
            .arg(self.source(source))
            .arg("-o")
            .arg(self.0.join("output.c"))
            .output()
            .unwrap()
    }
}

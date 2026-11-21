use crate::common;

mod comptime;
mod interfaces;
mod reflection;
mod specialize;
mod types_and_cache;

use common::Workspace;
use std::process::Output;

pub(crate) trait GenericsExt {
    fn compile(&self, source: &str, command: &str) -> Output;
}

impl GenericsExt for Workspace {
    fn compile(&self, source: &str, command: &str) -> Output {
        let input = self.0.join("main.zeo");
        common::write_source(&input, source).unwrap();
        let mut cmd = common::zeo_bin();
        cmd.arg(command)
            .arg(input)
            .arg("-o")
            .arg(self.0.join(if command == "emit-c" {
                "out.c"
            } else {
                "out.exe"
            }));
        if command == "build" {
            cmd.arg("--no-cache");
        }
        cmd.output().unwrap()
    }
}

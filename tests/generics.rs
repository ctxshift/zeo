mod common;

#[path = "generics/comptime.rs"]
mod comptime;
#[path = "generics/interfaces.rs"]
mod interfaces;
#[path = "generics/reflection.rs"]
mod reflection;
#[path = "generics/specialize.rs"]
mod specialize;
#[path = "generics/types_and_cache.rs"]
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
        common::zeo_bin()
            .arg(command)
            .arg(input)
            .arg("-o")
            .arg(self.0.join(if command == "emit-c" {
                "out.c"
            } else {
                "out.exe"
            }))
            .output()
            .unwrap()
    }
}

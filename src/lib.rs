//! Shared Zeo compiler implementation.
mod aggregate;
pub mod analysis;
mod arithmetic;
mod build_steps;
mod c;
pub mod c_import;
mod cache;
mod cancellation;
mod check;
mod cli;
mod closures;
mod component_inspect;
mod comptime;
mod config;
mod constants;
#[doc(hidden)]
pub mod cpp_import;
mod cpu;
mod diagnostics;
mod dynamic;
mod fingerprint;
mod format_layout;
mod formatter;
mod generics;
mod identity;
mod init;
mod interior;
mod interop;
mod intrinsics;
pub mod lsp;
mod memory;
mod metrics;
mod package_fetch;
mod packages;
mod permissions;
mod project;
mod reflection;
mod run_command;
mod source_tools;
mod statics;
mod syntax;
mod tasks;
mod test_runner;
mod text;
mod toolchain;
mod toolchain_env;
mod wasm_backend;
mod wasm_toolchain;
mod wit;
mod wit_bindings;

use std::path::PathBuf;

pub fn cli_main() {
    cli::main();
}

pub fn manifest_parser_id() -> String {
    config::manifest_parser_id()
}

struct Scratch(pub(crate) PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

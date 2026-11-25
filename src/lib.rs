//! Shared Zeo compiler implementation.
mod codegen;
mod diagnostics;
mod foreign;
mod frontend;
mod semantic;
pub(crate) mod symbols;
mod tools;
mod workspace;

pub(crate) use codegen::c;
pub use foreign::c_import;
#[doc(hidden)]
pub use foreign::cpp_import;
pub(crate) use foreign::{
    component_inspect, interop, wasm_backend, wasm_toolchain, wit, wit_bindings,
};
pub(crate) use frontend::{constants, generics, intrinsics, reflection, syntax};
pub(crate) use semantic::{
    aggregate, arithmetic, cancellation, check, closures, comptime, cpu, dynamic, fmt, host_os,
    interior, memory, net, permissions, statics, sync, tasks, text,
};
pub use tools::{analysis, lsp};
pub(crate) use tools::{
    cli, format_layout, formatter, init, run_command, source_tools, test_runner,
};
#[doc(hidden)]
pub use workspace::cache::inspect as cache_inspect;
pub(crate) use workspace::{
    build_steps, cache, codec, config, fingerprint, identity, metrics, package_fetch, packages,
    project, toolchain, toolchain_env,
};

use std::path::PathBuf;

pub fn cli_main() {
    cli::main();
}

#[must_use]
pub fn manifest_parser_id() -> String {
    config::manifest_parser_id()
}

#[doc(hidden)]
pub mod editor_surface;

mod process_output;

pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn persist(mut self) {
        self.0.clear();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

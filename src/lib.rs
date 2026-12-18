//! Shared Zeo compiler implementation.
#![cfg_attr(
    not(feature = "host"),
    allow(
        dead_code,
        reason = "the portable compiler shares IR and analysis with the host tools"
    )
)]

pub mod playground;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::Instant;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use web_time::Instant;
mod codegen;
mod diagnostics;
mod foreign;
mod frontend;
mod semantic;
pub(crate) mod symbols;
#[cfg(feature = "host")]
mod tools;
#[cfg(feature = "host")]
#[doc(hidden)]
#[path = "tools/verification/mod.rs"]
pub mod verification;
mod workspace;

#[cfg(feature = "host")]
pub(crate) use codegen::c;
#[cfg(feature = "host")]
pub use foreign::c_import;
#[cfg(feature = "host")]
#[doc(hidden)]
pub use foreign::cpp_import;
pub(crate) use foreign::interop;
#[cfg(feature = "host")]
pub(crate) use foreign::{component_inspect, wasm_backend, wasm_toolchain, wit, wit_bindings};
pub(crate) use frontend::{constants, generics, intrinsics, reflection, syntax};
pub(crate) use semantic::{
    aggregate, arithmetic, cancellation, check, closures, comptime, cpu, dynamic, host_os,
    interior, memory, net, permissions, statics, sync, tasks, text,
};
#[cfg(feature = "host")]
pub use tools::{analysis, lsp};
#[cfg(feature = "host")]
pub(crate) use tools::{
    cli, format_layout, formatter, init, run_command, source_tools, test_runner,
};
#[cfg(feature = "host")]
#[doc(hidden)]
pub use workspace::cache::inspect as cache_inspect;
#[cfg(feature = "host")]
pub(crate) use workspace::{build_steps, cache, package_fetch, packages, toolchain, toolchain_env};
pub(crate) use workspace::{codec, config, fingerprint, identity, metrics, project};

#[cfg(feature = "host")]
use std::path::PathBuf;

#[cfg(feature = "host")]
pub fn cli_main() {
    cli::main();
}

#[cfg(feature = "host")]
#[must_use]
pub fn manifest_parser_id() -> String {
    config::manifest_parser_id()
}

#[cfg(feature = "host")]
#[doc(hidden)]
pub mod editor_surface;

#[cfg(feature = "host")]
mod process_output;

#[cfg(feature = "host")]
pub(crate) struct Scratch(pub(crate) PathBuf);

#[cfg(feature = "host")]
impl Scratch {
    pub(crate) fn persist(mut self) {
        self.0.clear();
    }
}

#[cfg(feature = "host")]
impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

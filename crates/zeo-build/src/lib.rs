//! Link a frontend's relocatable Wasm object and cached freestanding C/C++ units.
//! The caller chooses its toolchain, inputs, cache root and final artifact path.

#[cfg(feature = "host")]
pub mod artifact;
#[cfg(feature = "host")]
mod driver;
pub mod fingerprint;
#[cfg(feature = "host")]
mod inputs;
#[cfg(feature = "host")]
pub mod link_input;
#[cfg(feature = "host")]
pub mod native;
#[cfg(feature = "host")]
pub mod parallel;

#[cfg(feature = "host")]
pub use driver::{
    Compiler, NativeSource, Optimization, WasmBuild, WasmOptimizer, WasmTarget, build_wasm,
    build_wasm_for_target, build_wasm_with_options,
};
#[cfg(feature = "host")]
pub use inputs::{lexical_key, parse_depfile, source_language};

#[derive(Default)]
pub struct LinkOptions {
    /// Place the stack at address zero and reserve this many bytes before static data.
    pub stack_first_bytes: Option<u32>,
    /// Declared frontend functions that may be supplied by the host if no object defines them.
    pub host_imports: Vec<String>,
}

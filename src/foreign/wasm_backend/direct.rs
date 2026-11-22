//! Adapt checked Zeo compilation inputs to the independent Wasm build SDK.
use crate::{cache, config, packages, wasm_toolchain};
use std::path::Path;
use zeo_build::{NativeSource, WasmBuild};

pub(crate) fn build_direct_mixed(
    object: &crate::codegen::direct_wasm::LinkedObject,
    native: &[packages::NativeSource],
    output: &Path,
    profile: &config::Profile,
    cache: &cache::Cache,
) -> Result<(), String> {
    let compiler = wasm_toolchain::direct_compiler()?;
    let linker = compiler
        .path
        .with_file_name(format!("wasm-ld{}", std::env::consts::EXE_SUFFIX));
    let build = WasmBuild {
        compiler: &compiler,
        linker: &linker,
        cache_dir: &cache.root,
        optimization: super::optimization(profile)?,
        debug_info: profile.debug_info,
        optimizer: None,
    };
    let sources = native
        .iter()
        .map(|source| NativeSource {
            path: source.path.clone(),
            path_set_hash: source.path_set_hash.clone(),
        })
        .collect::<Vec<_>>();
    zeo_build::build_wasm_with_options(
        &build,
        &object.bytes,
        &sources,
        output,
        &object.options,
        |message| {
            cache.report(message);
        },
    )
}

//! Adapt checked Zeo compilation inputs to the independent Wasm build SDK.
use crate::{cache, config, packages, wasm_toolchain};
use std::path::Path;
use zeo_build::{NativeSource, WasmBuild};

pub(crate) fn build_direct_mixed(
    program: &crate::check::Program,
    platform: config::Platform,
    native: &[packages::NativeSource],
    output: &Path,
    profile: &config::Profile,
    cache: &cache::Cache,
) -> Result<(), String> {
    let compiler = wasm_toolchain::direct_compiler()?;
    let target = if platform == config::Platform::Wasm64Freestanding {
        zeo_build::WasmTarget::Wasm64
    } else {
        zeo_build::WasmTarget::Wasm32
    };
    // LLVM 19 and newer use 64-bit indirect table indices when linking wasm64.
    // Keep standalone and external object emission compatible with LLVM 18.
    let table64 = matches!(target, zeo_build::WasmTarget::Wasm64)
        && compiler
            .version
            .split_once("clang version ")
            .and_then(|(_, version)| version.split('.').next()?.parse::<u32>().ok())
            .is_some_and(|major| major >= 19);
    let object = crate::codegen::direct_wasm::emit_object_with_table(
        program,
        profile.runtime_checks,
        platform,
        table64,
    )?;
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
    zeo_build::build_wasm_for_target(
        &build,
        &object.bytes,
        &sources,
        output,
        &object.options,
        target,
        |message| {
            cache.report(message);
        },
    )
}

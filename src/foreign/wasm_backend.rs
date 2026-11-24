mod direct;
pub(crate) use direct::build_direct_mixed;

use crate::{
    Scratch, c, cache, component_inspect, config, fingerprint, metrics, packages, wasm_toolchain,
    wit_bindings,
};
use std::path::Path;
use std::process::Command;

fn run(command: &mut Command, label: &str) -> Result<std::process::Output, String> {
    let output = command
        .output()
        .map_err(|error| format!("cannot start WASI {label}: {error}; run `zeo doctor wasm`"))?;
    if !output.status.success() {
        return Err(format!(
            "WASI {label} failed (exit {}):\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output)
}

pub(crate) struct Sources<'a> {
    pub generated: &'a [c::Unit],
    pub native: &'a [packages::NativeSource],
}

use zeo_build::source_language;

fn optimization_flag(profile: &config::Profile) -> Result<&'static str, String> {
    Ok(optimization(profile)?.flag())
}

fn optimization(profile: &config::Profile) -> Result<zeo_build::Optimization, String> {
    use zeo_build::Optimization;
    match profile.name.as_str() {
        "debug" => Ok(Optimization::None),
        "iteration" => Ok(Optimization::Basic),
        "shipping" => Ok(Optimization::Size),
        _ => Err("unsupported WASI build profile".into()),
    }
}

fn target_triple_flag(platform: config::Platform) -> Result<&'static str, String> {
    match platform {
        config::Platform::Wasm32Wasip3 => Ok("--target=wasm32-wasip3"),
        config::Platform::Wasm32Freestanding => Ok("--target=wasm32-unknown-unknown"),
        // Pinned wasi-sdk-34.0 clang/wasm-ld support wasm64-unknown-unknown with -nostdlib
        // (memory64), but do not ship libclang_rt.builtins-wasm64.a or a wasm64 sysroot/libc.
        config::Platform::Wasm64Freestanding => Ok("--target=wasm64-unknown-unknown"),
        config::Platform::Host => Err("host platform cannot use the WASM backend".into()),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper carries target flags, cache hooks, and directory context"
)]
fn compile_c_sources(
    sdk_path: &Path,
    target_flag: &str,
    optimization: &str,
    debug_info: bool,
    float_mode: config::FloatMode,
    directory: &Path,
    sources: &Sources<'_>,
    binding_dir: Option<&Path>,
    cache: &cache::Cache,
    regenerate: &impl Fn(&str) -> Result<String, String>,
    cache_label: &str,
) -> Result<Vec<std::path::PathBuf>, String> {
    let mut objects = Vec::new();
    for (index, unit) in sources.generated.iter().enumerate() {
        let code = if unit.code.is_empty() {
            regenerate(&unit.identity)?
        } else {
            unit.code.clone()
        };
        let source = directory.join(format!("unit-{index}.c"));
        let object = directory.join(format!("unit-{index}.o"));
        std::fs::write(&source, code).map_err(|error| error.to_string())?;
        let mut command = Command::new(sdk_path);
        command.arg(target_flag).arg("-std=c17");
        if float_mode.is_fast() {
            command
                .arg("-ffast-math")
                .arg("-fno-finite-math-only")
                .arg("-ffp-contract=fast");
        } else {
            command.arg("-fno-fast-math").arg("-ffp-contract=off");
        }
        command
            .arg(optimization)
            .arg("-c")
            .arg(&source)
            .arg("-o")
            .arg(&object);
        if debug_info {
            command.arg("-g");
        }
        run(&mut command, "C compilation")?;
        cache.report(format!(
            "object {}: compiled; {cache_label} cache miss",
            unit.identity
        ));
        objects.push(object);
    }
    for (index, source) in sources.native.iter().enumerate() {
        let object = directory.join(format!("native-{index}.o"));
        let mut command = Command::new(sdk_path);
        command
            .arg(target_flag)
            .args(source_language(&source.path))
            .arg("-fno-fast-math")
            .arg("-ffp-contract=off")
            .arg(optimization)
            .arg("-c")
            .arg(&source.path)
            .arg("-o")
            .arg(&object);
        if debug_info {
            command.arg("-g");
        }
        if let Some(generated) = binding_dir {
            command.arg("-I").arg(generated);
        }
        run(&mut command, "package C compilation")?;
        cache.report(format!(
            "object {}: compiled; {cache_label} cache miss",
            source.path.display()
        ));
        objects.push(object);
    }
    Ok(objects)
}

pub(crate) fn build(
    sources: &Sources<'_>,
    output: &Path,
    profile: &config::Profile,
    world: &str,
    cache: &cache::Cache,
    regenerate: &impl Fn(&str) -> Result<String, String>,
    bindings: Option<(&wit_bindings::Prepared, Option<&str>)>,
) -> Result<(), String> {
    let _build_phase = metrics::phase("wasm_backend");
    if config::command_world_version(world).is_none() && bindings.is_none() {
        return Err(format!(
            "selected WIT world {world} has no generated bindings"
        ));
    }
    if sources.generated.iter().any(|unit| unit.threads) {
        return Err(
            "WASI components do not support native threads; use target-aware task APIs".into(),
        );
    }
    let tools = wasm_toolchain::selected()?;
    let optimization = optimization_flag(profile)?;
    let unit_inputs = sources
        .generated
        .iter()
        .map(|unit| (&unit.identity, unit.digest()))
        .collect::<Vec<_>>();
    let native_inputs = sources
        .native
        .iter()
        .map(|source| (&source.path, &source.input_hash))
        .collect::<Vec<_>>();
    let binding_input = bindings
        .map(|(prepared, adapters)| {
            Ok::<_, String>((
                prepared.input_identity()?,
                adapters.map(|source| fingerprint::bytes(source.as_bytes())),
            ))
        })
        .transpose()?;
    let key = fingerprint::bytes(
        &serde_json::to_vec(&(
            cache.compiler_id(),
            tools.build_identity()?,
            profile,
            world,
            &unit_inputs,
            &native_inputs,
            binding_input,
        ))
        .map_err(|error| error.to_string())?,
    );
    if let Some(binary) = cache.cached_component(&key) {
        cache.report("link: reused; WASI component inputs and artifact integrity match");
        metrics::count("reused_wasm_components", 1);
        cache::publish(output, &binary)?;
        return Ok(());
    }
    cache.report("link: executable missing or failed integrity verification");
    let directory = cache.root.join(format!(
        "wasm-work-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
    let _scratch = Scratch(directory.clone());
    let binding_dir = if let Some((bindings, _)) = bindings {
        let generated = directory.join("wit-bindgen");
        std::fs::create_dir(&generated).map_err(|error| error.to_string())?;
        run(
            Command::new(&tools.bindgen.path)
                .arg("c")
                .arg(&bindings.wit_directory)
                .arg("--world")
                .arg(&bindings.world)
                .arg("--out-dir")
                .arg(&generated),
            "WIT C binding generation",
        )?;
        Some(generated)
    } else {
        None
    };
    let compile_phase = metrics::phase("wasm_compile");
    let mut objects = compile_c_sources(
        &tools.sdk.path,
        "--target=wasm32-wasip3",
        optimization,
        profile.debug_info,
        profile.float_mode,
        &directory,
        sources,
        binding_dir.as_deref(),
        cache,
        regenerate,
        "WASI component",
    )?;
    if let Some(generated) = &binding_dir {
        let mut sources = Vec::new();
        if let Some((_, Some(adapters))) = bindings {
            let adapter_source = directory.join("zeo-wit-exports.c");
            std::fs::write(&adapter_source, adapters).map_err(|error| error.to_string())?;
            sources.push(adapter_source);
        }
        let mut metadata = Vec::new();
        for item in std::fs::read_dir(generated).map_err(|error| error.to_string())? {
            let path = item.map_err(|error| error.to_string())?.path();
            match path.extension().and_then(|extension| extension.to_str()) {
                Some("c") => sources.push(path),
                Some("o") => metadata.push(path),
                _ => {}
            }
        }
        if sources.is_empty() || metadata.len() != 1 {
            return Err("wit-bindgen did not produce a C adapter and component type object".into());
        }
        for (index, source) in sources.iter().enumerate() {
            let object = directory.join(format!("wit-{index}.o"));
            run(
                Command::new(&tools.sdk.path)
                    .arg("--target=wasm32-wasip3")
                    .arg("-std=c17")
                    .arg("-fno-fast-math")
                    .arg("-ffp-contract=off")
                    .arg(optimization)
                    .arg("-I")
                    .arg(generated)
                    .arg("-c")
                    .arg(source)
                    .arg("-o")
                    .arg(&object),
                "WIT adapter compilation",
            )?;
            cache.report(format!(
                "object wit-{index}: compiled; WASI component cache miss"
            ));
            objects.push(object);
        }
        objects.extend(metadata);
    }
    drop(compile_phase);
    let staged = directory.join("component.wasm");
    let link_phase = metrics::phase("wasm_link");
    let mut link = Command::new(&tools.sdk.path);
    if config::command_world_version(world) == Some("0.3.1") {
        let startup = directory.join("crt1-command-0.3.1.o");
        tools.command_031_startup(&startup)?;
        objects.insert(0, startup);
        link.arg("-nostartfiles");
    }
    link.arg("--target=wasm32-wasip3")
        .arg(optimization)
        .args(bindings.is_some().then_some("-mexec-model=reactor"))
        .args(&objects)
        .arg("-lm")
        .arg("-o")
        .arg(&staged);
    run(&mut link, "component link")?;
    drop(link_phase);
    cache.report("link: linked; WASI component inputs changed or cached image missing/invalid");
    let binary = std::fs::read(&staged).map_err(|error| error.to_string())?;
    if !binary.starts_with(b"\0asm\x0d\0\x01\0") {
        return Err(
            "WASI linker produced a core module instead of a component; check the pinned SDK"
                .into(),
        );
    }
    run(
        Command::new(&tools.validator.path)
            .arg("validate")
            .arg(&staged),
        "component validation",
    )?;
    let artifact = component_inspect::Artifact::read(&staged, &tools.validator.path)?;
    if let Some(version) = config::command_world_version(world) {
        let expected = format!("wasi:cli/run@{version}");
        if !artifact.exports(&expected) {
            return Err(format!(
                "component does not implement {world}: expected export {expected}; the pinned WASI SDK may export a different version; inspected WIT:\n{}",
                artifact.wit
            ));
        }
    }
    cache.record_component(&key, &binary)?;
    cache::publish(output, &binary)?;
    Ok(())
}

pub(crate) fn build_freestanding(
    sources: &Sources<'_>,
    output: &Path,
    profile: &config::Profile,
    platform: config::Platform,
    cache: &cache::Cache,
    regenerate: &impl Fn(&str) -> Result<String, String>,
) -> Result<(), String> {
    let _build_phase = metrics::phase("wasm_freestanding_backend");
    if sources.generated.iter().any(|unit| unit.threads) {
        return Err(
            "freestanding WASM modules do not support native threads; use target-aware task APIs"
                .into(),
        );
    }
    let tools = wasm_toolchain::selected_freestanding()?;
    let optimization = optimization_flag(profile)?;
    let target_flag = target_triple_flag(platform)?;
    let unit_inputs = sources
        .generated
        .iter()
        .map(|unit| (&unit.identity, unit.digest()))
        .collect::<Vec<_>>();
    let native_inputs = sources
        .native
        .iter()
        .map(|source| (&source.path, &source.input_hash))
        .collect::<Vec<_>>();
    let key = fingerprint::bytes(
        &serde_json::to_vec(&(
            cache.compiler_id(),
            tools.build_identity()?,
            profile,
            platform,
            &unit_inputs,
            &native_inputs,
        ))
        .map_err(|error| error.to_string())?,
    );
    if let Some(binary) = cache.cached_component(&key) {
        cache.report("link: reused; freestanding WASM inputs and artifact integrity match");
        metrics::count("reused_wasm_modules", 1);
        cache::publish(output, &binary)?;
        return Ok(());
    }
    cache.report("link: executable missing or failed integrity verification");
    let directory = cache.root.join(format!(
        "wasm-freestanding-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
    let _scratch = Scratch(directory.clone());
    let compile_phase = metrics::phase("wasm_compile");
    let objects = compile_c_sources(
        &tools.sdk.path,
        target_flag,
        optimization,
        profile.debug_info,
        profile.float_mode,
        &directory,
        sources,
        None,
        cache,
        regenerate,
        "freestanding WASM",
    )?;
    drop(compile_phase);
    let staged = directory.join("module.wasm");
    let link_phase = metrics::phase("wasm_link");
    let mut link = Command::new(&tools.sdk.path);
    link.arg(target_flag)
        .arg("-nostdlib")
        .arg(optimization)
        .arg("-Wl,--no-entry")
        .arg("-Wl,--export-dynamic")
        .arg("-Wl,--allow-undefined")
        .args(&objects)
        .arg("-o")
        .arg(&staged);
    run(&mut link, "freestanding module link")?;
    drop(link_phase);
    cache.report("link: linked; freestanding WASM inputs changed or cached image missing/invalid");
    let binary = std::fs::read(&staged).map_err(|error| error.to_string())?;
    if !binary.starts_with(b"\0asm\x01\0\0\0") {
        return Err("freestanding WASM linker did not produce a core module".into());
    }
    run(
        Command::new(&tools.validator.path)
            .arg("validate")
            .arg(&staged),
        "core module validation",
    )?;
    cache.record_component(&key, &binary)?;
    cache::publish(output, &binary)?;
    Ok(())
}

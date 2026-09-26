use crate::{
    Scratch, c, cache, config, fingerprint, metrics, packages, wasm_toolchain, wit_bindings,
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

pub(crate) fn build(
    sources: Sources<'_>,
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
    let optimization = match profile.name.as_str() {
        "debug" => "-O0",
        "iteration" => "-O1",
        "shipping" => "-Oz",
        _ => return Err("unsupported WASI build profile".into()),
    };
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
    let mut objects = Vec::new();
    let compile_phase = metrics::phase("wasm_compile");
    for (index, unit) in sources.generated.iter().enumerate() {
        let code = if unit.code.is_empty() {
            regenerate(&unit.identity)?
        } else {
            unit.code.clone()
        };
        let source = directory.join(format!("unit-{index}.c"));
        let object = directory.join(format!("unit-{index}.o"));
        std::fs::write(&source, code).map_err(|error| error.to_string())?;
        let mut command = Command::new(&tools.sdk.path);
        command
            .arg("--target=wasm32-wasip3")
            .arg("-std=c17")
            .arg("-fno-fast-math")
            .arg("-ffp-contract=off")
            .arg(optimization)
            .arg("-c")
            .arg(&source)
            .arg("-o")
            .arg(&object);
        if profile.debug_info {
            command.arg("-g");
        }
        run(&mut command, "C compilation")?;
        cache.report(format!(
            "object {}: compiled; WASI component cache miss",
            unit.identity
        ));
        objects.push(object);
    }
    for (index, source) in sources.native.iter().enumerate() {
        let object = directory.join(format!("native-{index}.o"));
        let mut command = Command::new(&tools.sdk.path);
        command
            .arg("--target=wasm32-wasip3")
            .arg("-std=c17")
            .arg("-fno-fast-math")
            .arg("-ffp-contract=off")
            .arg(optimization)
            .arg("-c")
            .arg(&source.path)
            .arg("-o")
            .arg(&object);
        if profile.debug_info {
            command.arg("-g");
        }
        if let Some(generated) = &binding_dir {
            command.arg("-I").arg(generated);
        }
        run(&mut command, "package C compilation")?;
        cache.report(format!(
            "object {}: compiled; WASI component cache miss",
            source.path.display()
        ));
        objects.push(object);
    }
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
    let wit = run(
        Command::new(&tools.validator.path)
            .args(["component", "wit"])
            .arg(&staged),
        "WIT inspection",
    )?;
    let wit = String::from_utf8_lossy(&wit.stdout);
    if let Some(version) = config::command_world_version(world) {
        let expected = format!("export wasi:cli/run@{version};");
        if !wit.contains(&expected) {
            return Err(format!(
                "component does not implement {world}: expected {expected} the pinned WASI SDK may export a different version; inspected WIT:\n{wit}"
            ));
        }
    }
    cache.record_component(&key, &binary)?;
    cache::publish(output, &binary)?;
    Ok(())
}

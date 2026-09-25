use crate::{Scratch, c, cache, config, wasm_toolchain};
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

pub(crate) fn build(
    units: &[c::Unit],
    output: &Path,
    profile: &config::Profile,
    world: &str,
    cache: &cache::Cache,
    regenerate: &impl Fn(&str) -> Result<String, String>,
) -> Result<(), String> {
    if world != "wasi:cli/command@0.3.0" {
        return Err(format!(
            "WASI component backend currently supports wasi:cli/command@0.3.0; selected {world} requires WIT bindings or the 0.3.1 conformance gate"
        ));
    }
    if units.iter().any(|unit| unit.threads) {
        return Err(
            "WASI components do not support native threads; use target-aware task APIs".into(),
        );
    }
    if units.iter().any(|unit| unit.floating) {
        return Err("WASI floating-point lowering requires its target conformance checks".into());
    }
    let tools = wasm_toolchain::selected()?;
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
    let optimization = match profile.name.as_str() {
        "debug" => "-O0",
        "iteration" => "-O1",
        "shipping" => "-Oz",
        _ => return Err("unsupported WASI build profile".into()),
    };
    let mut objects = Vec::new();
    for (index, unit) in units.iter().enumerate() {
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
            .arg(optimization)
            .arg("-c")
            .arg(&source)
            .arg("-o")
            .arg(&object);
        if profile.debug_info {
            command.arg("-g");
        }
        run(&mut command, "C compilation")?;
        objects.push(object);
    }
    let staged = directory.join("component.wasm");
    let mut link = Command::new(&tools.sdk.path);
    link.arg("--target=wasm32-wasip3")
        .arg(optimization)
        .args(&objects)
        .arg("-o")
        .arg(&staged);
    run(&mut link, "component link")?;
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
    if !wit.contains("export wasi:cli/run@0.3.0;") || wit.contains("wasi:cli/run@0.2") {
        return Err(format!(
            "component does not implement {world} with a Preview 3 command export; inspected WIT:\n{wit}"
        ));
    }
    cache::publish(output, &binary)?;
    Ok(())
}

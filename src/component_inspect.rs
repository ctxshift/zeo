//! Read a built component's canonical WIT surface before it is deployed.

use crate::{config, fingerprint, packages, wasm_toolchain, wit};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

fn selected_component(
    manifest: &Path,
    target_name: Option<&str>,
) -> Result<(PathBuf, String, Vec<String>), String> {
    let manifest_data = config::Manifest::load(manifest)?;
    let (name, target) = if let Some(name) = target_name {
        (name.to_owned(), manifest_data.target(Some(name))?)
    } else {
        let ordinary = manifest_data
            .targets
            .iter()
            .filter(|(name, target)| !target.is_integration_test(name))
            .collect::<Vec<_>>();
        let components = ordinary
            .iter()
            .filter(|(_, target)| target.kind == config::ArtifactKind::Component)
            .collect::<Vec<_>>();
        let [(name, target)] = components.as_slice() else {
            return Err("select one component target with --target NAME".into());
        };
        ((*name).clone(), *target)
    };
    if target.kind != config::ArtifactKind::Component {
        return Err(format!("target '{name}' is not a component"));
    }
    let world = target
        .world
        .clone()
        .ok_or("component target has no WIT world")?;
    let cache = manifest
        .parent()
        .unwrap_or(Path::new("."))
        .join(".zeo-packages");
    let graph = packages::Graph::load(manifest, &cache, false, false)?;
    graph
        .native_sources(config::Platform::Wasm32Wasip3)
        .map_err(|error| format!("{error}; add a wasi-sources backend or remove the dependency"))?;
    let resolved = wit::resolve_full(&graph, &world)?;
    let mut expected_exports = Vec::new();
    for (key, item) in &resolved.resolve.worlds[resolved.world_id].exports {
        match item {
            wit_parser::WorldItem::Function(_) => {
                if let wit_parser::WorldKey::Name(name) = key {
                    expected_exports.push(format!("{name}:"));
                }
            }
            wit_parser::WorldItem::Interface { id, .. } => {
                let interface = &resolved.resolve.interfaces[*id];
                let package = &resolved.resolve.packages
                    [interface.package.ok_or("WIT interface has no package")?]
                .name;
                let name = interface
                    .name
                    .as_deref()
                    .ok_or("inline WIT interface has no name")?;
                let version = package
                    .version
                    .as_ref()
                    .ok_or("WIT package has no exact version")?;
                expected_exports.push(format!(
                    "{}:{}/{name}@{version}",
                    package.namespace, package.name
                ));
            }
            wit_parser::WorldItem::Type { .. } => {}
        }
    }
    Ok((
        crate::run_command::default_output(manifest, &name, config::ArtifactKind::Component),
        world,
        expected_exports,
    ))
}

fn checked_output(mut command: Command, label: &str) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|error| format!("cannot run {label}: {error}; run `zeo doctor wasm`"))?;
    if !output.status.success() {
        return Err(format!(
            "{label} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|_| format!("{label} returned non-UTF-8 text"))
}

fn world_entries(wit: &str, prefix: &str) -> Vec<String> {
    let mut in_world = false;
    let mut entries = Vec::new();
    for line in wit.lines() {
        let line = line.trim();
        if line == "world root {" {
            in_world = true;
        } else if in_world && line == "}" {
            break;
        } else if in_world && let Some(entry) = line.strip_prefix(prefix) {
            entries.push(entry.trim_end_matches(';').to_owned());
        }
    }
    entries
}

fn check_world(world: &str, exports: &[String], expected_exports: &[String]) -> Result<(), String> {
    let (package_world, version) = world
        .split_once('@')
        .ok_or("expected WIT world needs an exact @version")?;
    if !version
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return Err(format!(
            "{world} uses a prerelease WIT version; select a final 0.3.0 or 0.3.1 world in [targets.*].world"
        ));
    }
    let (package, name) = package_world
        .split_once('/')
        .ok_or("expected WIT world needs namespace:package/world@version")?;
    if package == "wasi:cli" && name == "command" {
        let expected = format!("wasi:cli/run@{version}");
        if !exports.iter().any(|entry| entry == &expected) {
            return Err(format!(
                "component does not export {expected}; rebuild with `zeo build` for [targets.*].world = \"{world}\""
            ));
        }
    } else if expected_exports.is_empty() {
        return Err(format!(
            "component output does not identify the custom world {world}; inspect through its manifest to verify its WIT exports"
        ));
    }
    for expected in expected_exports {
        if !exports.iter().any(|entry| entry.starts_with(expected)) {
            return Err(format!(
                "component is missing WIT export {expected} from {world}; rebuild with `zeo build` or correct [targets.*].world"
            ));
        }
    }
    Ok(())
}

pub(crate) fn run(args: &[OsString]) -> Result<(), String> {
    if args.first().is_none_or(|arg| arg != "inspect") {
        return Err("usage: zeo component inspect [COMPONENT.wasm|MANIFEST] [--target NAME] [--world WIT_WORLD]".into());
    }
    let mut source = None;
    let mut target = None;
    let mut world = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].to_str() {
            Some("--target" | "--world") => {
                let flag = args[index].to_str().unwrap();
                index += 1;
                let value = args.get(index).and_then(|value| value.to_str()).ok_or(format!("{flag} needs a UTF-8 value"))?;
                if flag == "--target" { target = Some(value.to_owned()); } else { world = Some(value.to_owned()); }
            }
            Some(value) if !value.starts_with('-') && source.is_none() => source = Some(PathBuf::from(value)),
            _ => return Err("usage: zeo component inspect [COMPONENT.wasm|MANIFEST] [--target NAME] [--world WIT_WORLD]".into()),
        }
        index += 1;
    }
    let source = source.unwrap_or_else(|| PathBuf::from("package.toml"));
    let (component, selected_world, expected_exports) = if source
        .extension()
        .is_some_and(|ext| ext == "toml")
    {
        let (component, selected_world, expected_exports) =
            selected_component(&source, target.as_deref())?;
        if let Some(world) = &world
            && world != &selected_world
        {
            return Err(format!(
                "--world {world} differs from [targets.*].world = \"{selected_world}\"; select the matching world"
            ));
        }
        (component, Some(selected_world), expected_exports)
    } else {
        if target.is_some() {
            return Err(
                "--target applies to a manifest; pass --world to check a .wasm file".into(),
            );
        }
        (source, world, Vec::new())
    };
    if !component.is_file() {
        return Err(format!(
            "{} does not exist; run `zeo build` first",
            component.display()
        ));
    }
    let tools = wasm_toolchain::selected()?;
    let mut validate = Command::new(&tools.validator.path);
    validate.arg("validate").arg(&component);
    checked_output(validate, "component validation")?;
    let mut extract = Command::new(&tools.validator.path);
    extract.args(["component", "wit"]).arg(&component);
    let wit = checked_output(extract, "component WIT inspection")?;
    let imports = world_entries(&wit, "import ");
    let exports = world_entries(&wit, "export ");
    if let Some(world) = &selected_world {
        check_world(world, &exports, &expected_exports)?;
    }
    let bytes = std::fs::read(&component).map_err(|error| error.to_string())?;
    println!("component: {}", component.display());
    println!("sha256: {}", fingerprint::bytes(&bytes));
    if let Some(world) = selected_world {
        println!("world: {world}");
    } else {
        println!("world: root (use --world to check a selected WIT world)");
    }
    println!("imports (host requirements):");
    for entry in &imports {
        println!("  {entry}");
    }
    if imports.is_empty() {
        println!("  (none)");
    }
    println!("exports:");
    for entry in &exports {
        println!("  {entry}");
    }
    if exports.is_empty() {
        println!("  (none)");
    }
    Ok(())
}

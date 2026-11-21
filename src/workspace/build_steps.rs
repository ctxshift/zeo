//! Host generation with a closed template interpreter and explicit uncontrolled tools.
use crate::{cache::Cache, config, fingerprint, packages};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Step {
    tool: String,
    #[serde(default = "cache_default")]
    cache: bool,
    #[serde(default)]
    inputs: Vec<String>,
    #[serde(default)]
    environment: Vec<String>,
    #[serde(default)]
    args: Vec<String>,
    /// Module name to template input (or relative output filename for external tools).
    outputs: BTreeMap<String, String>,
}

fn cache_default() -> bool {
    true
}

fn relative(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.contains('\\')
        || path.contains(':')
        || Path::new(path)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!(
            "build-step path '{path}' must be a relative path within the package"
        ));
    }
    Ok(())
}

pub fn validate(manifest: &config::Manifest) -> Result<(), String> {
    let mut modules = BTreeSet::new();
    for (name, step) in &manifest.build_steps {
        config::module_path(name)?;
        if name.is_empty() || step.outputs.is_empty() {
            return Err("build steps need a name and generated module outputs".into());
        }
        if step.tool != "zeo:template" && step.cache {
            return Err(format!(
                "build step '{name}': controlled execution of external tools is unsupported; explicitly set cache = false"
            ));
        }
        if step.tool == "zeo:template" && !step.args.is_empty() {
            return Err("zeo:template does not accept arguments".into());
        }
        for input in &step.inputs {
            relative(input)?;
        }
        if step
            .environment
            .iter()
            .any(|name| name.is_empty() || name.contains(['=', '\0']))
        {
            return Err("invalid build-step environment name".into());
        }
        for (module, output) in &step.outputs {
            config::module_path(module)?;
            relative(output)?;
            if !modules.insert(module) {
                return Err(format!(
                    "generated module '{module}' has multiple output owners"
                ));
            }
            if step.tool == "zeo:template" && !step.inputs.contains(output) {
                return Err(format!("template '{output}' must be a declared input"));
            }
            if step.tool != "zeo:template"
                && Path::new(output).extension().is_none_or(|ext| ext != "zeo")
            {
                return Err("generated output filenames must use .zeo".into());
            }
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Saved {
    modules: BTreeMap<String, String>,
    digest: String,
}

pub fn prepare(graph: &mut packages::Graph, cache: &Cache) -> Result<(), String> {
    if graph
        .packages
        .values()
        .all(|node| node.manifest.build_steps.is_empty())
    {
        return Ok(());
    }
    let root = cache.root.join("host-steps");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    for node in graph.packages.values_mut() {
        for (name, step) in &node.manifest.build_steps {
            for module in step.outputs.keys() {
                let source = node
                    .directory
                    .join(&node.manifest.package.source_root)
                    .join(config::module_path(module)?);
                if source.exists() {
                    return Err(format!(
                        "generated module '{module}' overlaps a source directory"
                    ));
                }
            }
            let mut inputs = BTreeMap::new();
            for input in &step.inputs {
                let path = node
                    .directory
                    .join(input)
                    .canonicalize()
                    .map_err(|e| format!("build input '{input}': {e}"))?;
                if !path.starts_with(&node.directory) {
                    return Err(format!("build input '{input}' escapes the package"));
                }
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                if let Some(payload) = &node.payload
                    && payload.get(input) != Some(&fingerprint::bytes(&bytes))
                {
                    return Err(format!(
                        "build input '{input}' differs from the locked package payload"
                    ));
                }
                inputs.insert(input.clone(), bytes);
            }
            let environment = step
                .environment
                .iter()
                .map(|name| {
                    std::env::var(name)
                        .map(|value| (name.clone(), value))
                        .map_err(|_| {
                            format!("declared build environment '{name}' is missing or not UTF-8")
                        })
                })
                .collect::<Result<BTreeMap<_, _>, _>>()?;
            let key = fingerprint::bytes(
                &serde_json::to_vec(&(cache.compiler_id(), step, &inputs, &environment))
                    .map_err(|e| e.to_string())?,
            );
            let record = root.join(format!("{key}.json"));
            let saved = if step.cache {
                std::fs::read(&record)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
                    .filter(|saved| {
                        fingerprint::bytes(&serde_json::to_vec(&saved.modules).unwrap())
                            == saved.digest
                            && saved.modules.keys().eq(step.outputs.keys())
                    })
            } else {
                None
            };
            let modules = if let Some(saved) = saved {
                cache.report(format!(
                    "build step {name}: reused; declared files, tool and environment match"
                ));
                saved.modules
            } else {
                cache.report(format!(
                    "build step {name}: ran; {}",
                    if step.cache {
                        "input or tool identity changed, or output missing/invalid"
                    } else {
                        "cache = false"
                    }
                ));
                let modules = if step.tool == "zeo:template" {
                    let mut operations = 100_000;
                    step.outputs
                        .iter()
                        .map(|(module, input)| {
                            expand(
                                input,
                                &inputs,
                                &environment,
                                &mut BTreeSet::new(),
                                &mut 1_000_000,
                                &mut operations,
                            )
                            .map(|text| (module.clone(), text))
                        })
                        .collect::<Result<BTreeMap<_, _>, _>>()?
                } else {
                    external(step, &node.directory, &root, &environment)?
                };
                let digest =
                    fingerprint::bytes(&serde_json::to_vec(&modules).map_err(|e| e.to_string())?);
                if step.cache {
                    crate::cache::publish(
                        &record,
                        &serde_json::to_vec(&Saved {
                            modules: modules.clone(),
                            digest,
                        })
                        .map_err(|e| e.to_string())?,
                    )?;
                }
                modules
            };
            let digest =
                fingerprint::bytes(&serde_json::to_vec(&modules).map_err(|e| e.to_string())?);
            let directory = root.join(&digest);
            let valid = modules.iter().all(|(module, text)| {
                std::fs::read_to_string(
                    directory
                        .join(crate::project::symbol(module))
                        .join("generated.zeo"),
                )
                .ok()
                .as_ref()
                    == Some(text)
            });
            if !valid {
                // A fresh generation is invisible to module loading until every file is present.
                let temporary = root.join(format!("stage-{}", std::process::id()));
                if temporary.exists() {
                    std::fs::remove_dir_all(&temporary).map_err(|e| e.to_string())?;
                }
                std::fs::create_dir(&temporary).map_err(|e| e.to_string())?;
                for (module, text) in &modules {
                    let output = temporary.join(crate::project::symbol(module));
                    std::fs::create_dir(&output).map_err(|e| e.to_string())?;
                    std::fs::write(output.join("generated.zeo"), text)
                        .map_err(|e| e.to_string())?;
                }
                if directory.exists() {
                    std::fs::remove_dir_all(&directory).map_err(|e| e.to_string())?;
                }
                std::fs::rename(&temporary, &directory).map_err(|e| e.to_string())?;
            }
            for module in modules.keys() {
                node.generated.insert(
                    module.clone(),
                    directory.join(crate::project::symbol(module)),
                );
            }
        }
    }
    Ok(())
}

fn expand(
    input: &str,
    files: &BTreeMap<String, Vec<u8>>,
    environment: &BTreeMap<String, String>,
    visiting: &mut BTreeSet<String>,
    budget: &mut usize,
    operations: &mut usize,
) -> Result<String, String> {
    if visiting.len() >= 64 || !visiting.insert(input.into()) {
        return Err("build template include cycle or depth limit exceeded".into());
    }
    let text = std::str::from_utf8(
        files
            .get(input)
            .ok_or_else(|| format!("untracked build read '{input}'; declare it in inputs"))?,
    )
    .map_err(|_| "template inputs must be UTF-8")?;
    let mut rest = text;
    let mut output = String::new();
    while let Some((prefix, tail)) = rest.split_once("{{") {
        *operations = operations
            .checked_sub(1)
            .ok_or("build template operation limit exceeded")?;
        append(&mut output, prefix, budget)?;
        let (directive, remaining) = tail
            .split_once("}}")
            .ok_or("unterminated build template directive")?;
        if let Some(name) = directive.strip_prefix("env:") {
            append(
                &mut output,
                environment
                    .get(name)
                    .ok_or_else(|| format!("untracked environment read '{name}'"))?,
                budget,
            )?;
        } else if let Some(path) = directive.strip_prefix("include:") {
            output.push_str(&expand(
                path,
                files,
                environment,
                visiting,
                budget,
                operations,
            )?);
        } else {
            return Err(format!(
                "unsupported build template directive '{directive}'"
            ));
        }
        rest = remaining;
    }
    append(&mut output, rest, budget)?;
    visiting.remove(input);
    Ok(output)
}

fn append(output: &mut String, text: &str, budget: &mut usize) -> Result<(), String> {
    *budget = budget
        .checked_sub(text.len())
        .ok_or("build template output exceeds one million bytes")?;
    output.push_str(text);
    Ok(())
}

fn external(
    step: &Step,
    package: &Path,
    root: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let tool = package
        .join(&step.tool)
        .canonicalize()
        .map_err(|e| format!("build tool '{}': {e}", step.tool))?;
    let scratch = root.join(format!("external-{}", std::process::id()));
    if scratch.exists() {
        std::fs::remove_dir_all(&scratch).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir(&scratch).map_err(|e| e.to_string())?;
    let result = (|| {
        let mut child = std::process::Command::new(tool)
            .args(&step.args)
            .current_dir(&scratch)
            .env_clear()
            .envs(environment)
            .env("ZEO_PACKAGE_DIR", package)
            .env("ZEO_OUTPUT_DIR", &scratch)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("external build step: {e}"))?;
        let stderr =
            crate::process_output::diagnostic_tail(child.stderr.take().expect("piped stderr"));
        let status = child.wait().map_err(|e| e.to_string())?;
        let stderr = stderr.map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!(
                "external build step failed: {}",
                String::from_utf8_lossy(&stderr)
            ));
        }
        step.outputs
            .iter()
            .map(|(module, output)| {
                let path = scratch
                    .join(output)
                    .canonicalize()
                    .map_err(|e| format!("missing generated output '{output}': {e}"))?;
                if !path.starts_with(scratch.canonicalize().map_err(|e| e.to_string())?) {
                    return Err("generated output escapes its directory".into());
                }
                std::fs::read_to_string(path)
                    .map(|text| (module.clone(), text))
                    .map_err(|e| e.to_string())
            })
            .collect()
    })();
    let _ = std::fs::remove_dir_all(scratch);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_includes_consume_the_shared_step_budget() {
        let files = BTreeMap::from([
            ("root".into(), b"{{include:leaf}}".to_vec()),
            ("leaf".into(), b"{{env:EMPTY}}".to_vec()),
        ]);
        let env = BTreeMap::from([("EMPTY".into(), String::new())]);
        let mut remaining = 2;
        let mut run = || {
            expand(
                "root",
                &files,
                &env,
                &mut BTreeSet::new(),
                &mut 0,
                &mut remaining,
            )
        };
        assert_eq!(run().unwrap(), "");
        assert!(run().unwrap_err().contains("operation limit"));
    }
}

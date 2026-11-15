//! Generated Zeo and C edges for the selected synchronous WIT world.
//! The WIT package closure, not a checked-in adapter, determines the bindings.

mod async_bridge;
mod c_export;
mod c_import;
mod model;
mod resolve;
mod zeo_gen;

use crate::{check, config, diagnostics, fingerprint, packages, project, wit};
use c_export::export_adapters;
use model::{Function, Record, Resource, Variant, records, resources, variants};
use resolve::functions;
use std::path::PathBuf;
use zeo_gen::{generated_source, materialize, write_if_changed};

pub(crate) struct Prepared {
    pub(crate) world: String,
    pub(crate) wit_directory: PathBuf,
    source_files: Vec<(String, String)>,
    records: Vec<Record>,
    variants: Vec<Variant>,
    resources: Vec<Resource>,
    imports: Vec<Function>,
    exports: Vec<Function>,
}

pub(crate) struct Preparation {
    pub(crate) identity: String,
    bindings: Bindings,
}

enum Bindings {
    Command,
    Native(Prepared),
    Zeo(Prepared),
}

impl Preparation {
    pub(crate) fn bindings(&self) -> Option<&Prepared> {
        match &self.bindings {
            Bindings::Command => None,
            Bindings::Native(bindings) | Bindings::Zeo(bindings) => Some(bindings),
        }
    }

    pub(crate) fn export_adapters(
        &self,
        program: &check::Program,
        project: &project::Project,
    ) -> Result<Option<String>, diagnostics::Failure> {
        match &self.bindings {
            Bindings::Zeo(bindings) => export_adapters(bindings, program, project).map(Some),
            _ => Ok(None),
        }
    }
}

pub(crate) fn prepare(
    graph: &mut packages::Graph,
    target: &config::Target,
) -> Result<Option<Preparation>, String> {
    let root = graph.packages.get_mut(&graph.root).unwrap();
    if root.wit_generated.take().is_some() {
        root.generated.remove("wit");
    }
    if target.kind != config::ArtifactKind::Component {
        return Ok(None);
    }
    let world = target.world.as_deref().unwrap();
    if config::command_world_version(world).is_some() {
        return Ok(Some(Preparation {
            identity: wit::resolve(graph, world)?,
            bindings: Bindings::Command,
        }));
    }
    let resolved = wit::resolve_full(graph, world)?;
    let identity = resolved.identity.clone();
    if target.wit_bindings == config::WitBindings::Native {
        let root = &graph.packages[&graph.root];
        let wit_directory = root
            .directory
            .join("build/.zeo-wit")
            .join(format!(
                "{}-{}",
                fingerprint::bytes(world.as_bytes()),
                resolved.identity
            ))
            .join("wit");
        materialize(&resolved, &wit_directory)?;
        return Ok(Some(Preparation {
            identity,
            bindings: Bindings::Native(Prepared {
                world: world.to_owned(),
                wit_directory,
                source_files: resolved.source_files,
                records: Vec::new(),
                variants: Vec::new(),
                resources: Vec::new(),
                imports: Vec::new(),
                exports: Vec::new(),
            }),
        }));
    }
    let resources = resources(&resolved)?;
    let records = records(&resolved, &resources)?;
    let variants = variants(&resolved, &resources)?;
    let imports = functions(&resolved, &records, &variants, &resources, true)?;
    let exports = functions(&resolved, &records, &variants, &resources, false)?;
    let root = &graph.packages[&graph.root];
    let directory = root.directory.join("build/.zeo-wit").join(format!(
        "{}-{}",
        fingerprint::bytes(world.as_bytes()),
        resolved.identity
    ));
    let wit_directory = directory.join("wit");
    materialize(&resolved, &wit_directory)?;
    let module = directory.join("module");
    std::fs::create_dir_all(&module).map_err(|error| error.to_string())?;
    write_if_changed(
        &module.join("generated.zeo"),
        generated_source(&records, &variants, &resources, &imports, &exports).as_bytes(),
    )?;
    if graph.packages[&graph.root]
        .directory
        .join(&graph.packages[&graph.root].manifest.package.source_root)
        .join("wit")
        .exists()
    {
        return Err(
            "component bindings reserve the `wit` Zeo module; rename the source module".into(),
        );
    }
    let root = graph.packages.get_mut(&graph.root).unwrap();
    root.generated.insert("wit".into(), module.clone());
    root.wit_generated = Some(module);
    Ok(Some(Preparation {
        identity,
        bindings: Bindings::Zeo(Prepared {
            world: world.to_owned(),
            wit_directory,
            source_files: resolved.source_files,
            records,
            variants,
            resources,
            imports,
            exports,
        }),
    }))
}

impl Prepared {
    pub(crate) fn input_identity(&self) -> Result<String, String> {
        Ok(crate::fingerprint::bytes(
            &serde_json::to_vec(&(&self.world, &self.source_files)).map_err(|e| e.to_string())?,
        ))
    }

    fn wit_location(&self, name: &str) -> (&str, &str, usize) {
        for (path, contents) in &self.source_files {
            if let Some(offset) = contents.find(&format!("{}:", name.rsplit('.').next().unwrap())) {
                return (path, contents, offset);
            }
        }
        let (path, contents) = &self.source_files[0];
        (path, contents, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::model::{names, pascal};

    #[test]
    fn mixed_case_wit_names_use_normalized_c_and_zeo_identifiers() {
        assert_eq!(
            names("DNS-timeout").unwrap(),
            ("dns_timeout".into(), "dns_timeout".into())
        );
        assert_eq!(pascal("TLS-protocol-error").unwrap(), "TlsProtocolError");
    }
}

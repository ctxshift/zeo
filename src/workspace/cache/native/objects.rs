use super::*;
use crate::{fingerprint, identity, project, toolchain::ToolchainContext};
use std::collections::HashMap;

pub(super) struct PreparedObjects<'a> {
    pub(super) objects: Vec<PathBuf>,
    pub(super) object_inputs: Vec<(String, String)>,
    pub(super) pending: Vec<(PathBuf, PathBuf)>,
    pub(super) pending_closures: Vec<(PathBuf, Vec<u8>)>,
    pub(super) pending_digests: HashMap<PathBuf, String>,
    pub(super) captured_compile_closures: Vec<crate::toolchain::DependencyClosure>,
    pub(super) foreign_inputs: Vec<(&'a PathBuf, String)>,
}

impl<R, O, F> NativeArtifacts<'_, R, O, F>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
    F: FnMut(Event),
{
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_objects<'a>(
        &mut self,
        units: &[c::Unit],
        toolchain: &Toolchain,
        context: Option<&ToolchainContext>,
        scratch: &Path,
        profile: &crate::config::Profile,
        profile_input: &str,
        kind: crate::config::ArtifactKind,
        debug_location: &str,
    ) -> Result<PreparedObjects<'a>, String> {
        let mut objects = Vec::new();
        let mut pending = Vec::new();
        let mut pending_closures = Vec::new();
        let mut object_inputs = Vec::new();
        let mut compile_inputs = Vec::new();
        let mut compiled_artifacts = Vec::new();
        let mut captured_compile_closures = Vec::new();
        let closure_candidates = units
            .iter()
            .map(|unit| {
                let code_digest = unit.digest();
                let object_identity = identity::NativeObjectIdentity::new(
                    context.map(|context| context.compile_identity()),
                    &code_digest,
                    profile,
                    kind,
                    debug_location,
                );
                let base_key = object_identity.base_key();
                let closure_path = self
                    .root
                    .join("object-closures")
                    .join(format!("{base_key}.json"));
                let closure = context.and_then(|_| load_closure(&closure_path));
                Ok((base_key, closure_path, closure))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let loaded = closure_candidates
            .iter()
            .filter_map(|(_, _, closure)| closure.clone())
            .collect::<Vec<_>>();
        let mut identities = if let Some(context) = context {
            toolchain.validate_closures(context, &loaded)?.into_iter()
        } else {
            Vec::new().into_iter()
        };
        for (unit, (base_key, closure_path, closure)) in units.iter().zip(closure_candidates) {
            let artifact = &unit.identity;
            let code_digest = unit.digest();
            let validated_closure = closure.and_then(|closure| {
                identities
                    .next()
                    .flatten()
                    .map(|identity| (closure, identity))
            });
            let object_identity = identity::NativeObjectIdentity::new(
                context.map(|context| context.compile_identity()),
                &code_digest,
                profile,
                kind,
                debug_location,
            );
            let key = object_identity.key(
                validated_closure
                    .as_ref()
                    .map(|(_, closure)| closure.as_str()),
            );
            let cached = self.root.join("objects").join(format!("{key}.obj"));
            let verified_digest = validated_closure
                .as_ref()
                .and_then(|_| verified_digest(&cached));
            let reused = verified_digest.is_some();
            (self.event)(if reused {
                Event::ObjectHit
            } else {
                Event::ObjectMiss
            });
            let c_path = self
                .root
                .join("generated")
                .join(format!("{}.c", project::symbol(artifact)));
            if reused {
                crate::metrics::count("reused_object_digests", 1);
                self.report(format!(
                    "C {}: reused; checked-unit inputs and object integrity match",
                    artifact
                ));
            } else {
                let generated_matches = {
                    let _phase = crate::metrics::phase("generated_c_probe");
                    crate::metrics::count("generated_c_probes", 1);
                    match std::fs::read(&c_path) {
                        Ok(bytes) => {
                            crate::metrics::count("generated_c_files", 1);
                            crate::metrics::count("generated_c_bytes", bytes.len() as u64);
                            if unit.cached_digest.is_some() {
                                fingerprint::bytes(&bytes) == code_digest
                            } else {
                                bytes == unit.code.as_bytes()
                            }
                        }
                        Err(_) => false,
                    }
                };
                if generated_matches {
                    self.report(format!(
                        "C {}: reused; regenerated contents match",
                        artifact
                    ));
                } else {
                    let code = if unit.cached_digest.is_some() {
                        (self.regenerate)(artifact)?
                    } else {
                        unit.code.clone()
                    };
                    if fingerprint::bytes(code.as_bytes()) != code_digest {
                        return Err(format!(
                            "cached codegen input changed for {artifact}; retry with a fresh cache"
                        ));
                    }
                    publish_cached(&c_path, code.as_bytes())?;
                    self.report(format!(
                        "C {}: generated; checked output changed or artifact missing/invalid",
                        artifact
                    ));
                }
                crate::metrics::count("object_observation_loads", 1);
                self.observe(
                    &format!("object {}", artifact),
                    &[
                        ("generated C", code_digest.clone()),
                        (
                            "toolchain",
                            context
                                .map(|context| context.compile_identity().to_owned())
                                .unwrap_or_else(|| "unvalidated".into()),
                        ),
                        ("profile", profile_input.to_owned()),
                        ("artifact kind", format!("{kind:?}")),
                        ("debug directory", debug_location.to_owned()),
                    ],
                )?;
            }
            if unit.specialization {
                self.report(format!(
                    "specialization {artifact}: {}",
                    if reused { "reused" } else { "compiled" }
                ));
            }
            let object = if reused {
                crate::metrics::count("reused_objects", 1);
                self.report(format!(
                    "object {}: reused; C, toolchain inputs and integrity match",
                    artifact
                ));
                cached.clone()
            } else {
                let object = scratch.join(format!("{}.obj", project::symbol(artifact)));
                compile_inputs.push((c_path, object.clone()));
                compiled_artifacts.push((unit, base_key, closure_path));
                object
            };
            object_inputs.push((key, object.clone(), verified_digest));
            objects.push(object);
        }
        let captured = toolchain.compile_many(&compile_inputs, context)?;
        for (((unit, base_key, closure_path), dependency), object_input) in
            compiled_artifacts.into_iter().zip(captured).zip(
                object_inputs
                    .iter_mut()
                    .filter(|(_, _, digest)| digest.is_none()),
            )
        {
            let artifact = &unit.identity;
            let code_digest = unit.digest();
            let closure_identity = match (context, dependency) {
                (Some(context), Some(dependency)) => {
                    let identity = toolchain
                        .closure_identity(context, &dependency)?
                        .ok_or("captured compiler dependencies failed validation")?;
                    pending_closures.push((
                        closure_path,
                        serde_json::to_vec(&dependency).map_err(|e| e.to_string())?,
                    ));
                    captured_compile_closures.push(dependency);
                    Some(identity)
                }
                _ => None,
            };
            if context.is_some() && closure_identity.is_none() {
                self.report("object: MSVC dependency capture incomplete; native reuse disabled for this compilation");
            }
            let object_identity = identity::NativeObjectIdentity::new(
                context.map(|context| context.compile_identity()),
                &code_digest,
                profile,
                kind,
                debug_location,
            );
            debug_assert_eq!(base_key, object_identity.base_key());
            let key = object_identity.key(closure_identity.as_deref());
            object_input.0.clone_from(&key);
            pending.push((
                object_input.1.clone(),
                self.root.join("objects").join(format!("{key}.obj")),
            ));
            self.report(format!(
                "object {}: compiled; C/toolchain inputs changed or object missing/invalid",
                artifact
            ));
        }
        let mut pending_digests = HashMap::new();
        let object_inputs = object_inputs
            .into_iter()
            .map(|(key, path, digest)| {
                let reused = digest.is_some();
                let digest = digest.map(Ok).unwrap_or_else(|| link_input_digest(&path))?;
                if !reused {
                    pending_digests.insert(path, digest.clone());
                }
                Ok::<_, String>((key, digest))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PreparedObjects {
            objects,
            object_inputs,
            pending,
            pending_closures,
            pending_digests,
            captured_compile_closures,
            foreign_inputs: Vec::new(),
        })
    }
}

pub(super) fn verified_digest(path: &Path) -> Option<String> {
    let _phase = crate::metrics::phase("object_integrity");
    crate::metrics::count("integrity_checks", 1);
    let actual = fingerprint::file_with_bytes(path).map(|(digest, bytes)| {
        crate::metrics::count("integrity_content_files", 1);
        crate::metrics::count("integrity_content_bytes", bytes);
        digest
    });
    let expected = std::fs::read_to_string(integrity_path(path)).inspect(|sidecar| {
        crate::metrics::count("integrity_sidecar_files", 1);
        crate::metrics::count("integrity_sidecar_bytes", sidecar.len() as u64);
    });
    match (actual, expected) {
        (Ok(actual), Ok(expected)) if actual == expected => Some(actual),
        _ => None,
    }
}

pub(super) fn verified(path: &Path) -> bool {
    verified_digest(path).is_some()
}

pub(super) fn link_input_digest(path: &Path) -> Result<String, String> {
    let _phase = crate::metrics::phase("link_input_digest");
    fingerprint::file_with_bytes(path).map(|(digest, bytes)| {
        crate::metrics::count("link_input_files", 1);
        crate::metrics::count("link_input_bytes", bytes);
        digest
    })
}

pub(super) fn integrity_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".sha256");
    PathBuf::from(name)
}

pub(super) fn load_closure(path: &Path) -> Option<crate::toolchain::DependencyClosure> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

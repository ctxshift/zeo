use super::super::publish_cached;
use super::{BuildParams, Event, NativeArtifacts};
use crate::c;
use crate::{fingerprint, identity, project};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(super) struct PreparedObjects<'a> {
    pub(super) objects: Vec<PathBuf>,
    pub(super) object_inputs: Vec<(String, String)>,
    pub(super) object_slot_names: Vec<Option<String>>,
    pub(super) pending: Vec<(PathBuf, PathBuf)>,
    pub(super) pending_closures: Vec<(PathBuf, Vec<u8>)>,
    pub(super) pending_digests: HashMap<PathBuf, String>,
    pub(super) captured_compile_closures: Vec<crate::toolchain::DependencyClosure>,
    pub(super) reused_compile_closures: Vec<crate::toolchain::DependencyClosure>,
    pub(super) compiled_any: bool,
    pub(super) foreign_inputs: Vec<(&'a PathBuf, String, bool)>,
}

impl<R, O, F> NativeArtifacts<'_, R, O, F>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
    F: FnMut(Event),
{
    pub(super) fn prepare_objects<'a>(
        &mut self,
        units: &[c::Unit],
        params: BuildParams<'_>,
    ) -> Result<PreparedObjects<'a>, String> {
        let BuildParams {
            toolchain,
            context,
            scratch,
            profile,
            profile_input,
            kind,
            debug_location,
            mode,
        } = params;
        let mut objects = Vec::new();
        let mut object_slot_names = Vec::new();
        let mut pending = Vec::new();
        let mut pending_closures = Vec::new();
        let mut object_inputs = Vec::new();
        let mut compile_inputs = Vec::new();
        let mut compiled_artifacts = Vec::new();
        let mut captured_compile_closures = Vec::new();
        let mut reused_compile_closures = Vec::new();
        let closure_candidates = units
            .iter()
            .map(|unit| {
                let code_digest = unit.digest();
                let object_identity = identity::NativeObjectIdentity::new(
                    context.map(crate::toolchain::ToolchainContext::compile_identity),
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
                context.map(crate::toolchain::ToolchainContext::compile_identity),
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
                if let Some((closure, _)) = validated_closure {
                    reused_compile_closures.push(closure);
                }
                crate::metrics::count("reused_object_digests", 1);
                self.report(format!(
                    "C {artifact}: reused; checked-unit inputs and object integrity match"
                ));
            } else {
                if mode == super::BuildMode::CachedOnly {
                    return Err("cached test harness requires C compilation".into());
                }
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
                    self.report(format!("C {artifact}: reused; regenerated contents match"));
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
                        "C {artifact}: generated; checked output changed or artifact missing/invalid"
                    ));
                }
                crate::metrics::count("object_observation_loads", 1);
                self.observe(
                    &format!("object {artifact}"),
                    &[
                        ("generated C", code_digest.clone()),
                        (
                            "toolchain",
                            context.map_or_else(
                                || "unvalidated".into(),
                                |context| context.compile_identity().to_owned(),
                            ),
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
                    "object {artifact}: reused; C, toolchain inputs and integrity match"
                ));
                cached.clone()
            } else {
                let object = scratch.join(format!("{}.obj", project::symbol(artifact)));
                compile_inputs.push((c_path, object.clone()));
                compiled_artifacts.push((unit, base_key, closure_path));
                object
            };
            object_inputs.push((key, object.clone(), verified_digest));
            object_slot_names.push(Some(format!(
                "zeo_{}.obj",
                &fingerprint::bytes(artifact.as_bytes())[..32]
            )));
            objects.push(object);
        }
        let compiled_any = !compile_inputs.is_empty();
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
                    let identity =
                        crate::toolchain::Toolchain::closure_identity(context, &dependency)?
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
                self.report("object: native dependency capture incomplete; native reuse disabled for this compilation");
            }
            let object_identity = identity::NativeObjectIdentity::new(
                context.map(crate::toolchain::ToolchainContext::compile_identity),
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
                "object {artifact}: compiled; C/toolchain inputs changed or object missing/invalid"
            ));
        }
        let mut pending_digests = HashMap::new();
        let object_inputs = object_inputs
            .into_iter()
            .map(|(key, path, digest)| {
                let reused = digest.is_some();
                let digest = digest.map_or_else(|| link_input_digest(&path), Ok)?;
                if !reused {
                    pending_digests.insert(path, digest.clone());
                }
                Ok::<_, String>((key, digest))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PreparedObjects {
            objects,
            object_inputs,
            object_slot_names,
            pending,
            pending_closures,
            pending_digests,
            captured_compile_closures,
            reused_compile_closures,
            compiled_any,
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

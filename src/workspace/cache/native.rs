use super::*;
use crate::{fingerprint, identity, project, toolchain::Toolchain};

pub(super) struct Build<'a> {
    pub(super) root: &'a Path,
    pub(super) units: &'a [c::Unit],
    pub(super) output: &'a Path,
    pub(super) profile: &'a crate::config::Profile,
    pub(super) kind: crate::config::ArtifactKind,
    pub(super) link_inputs: &'a [PathBuf],
    pub(super) cpp_linker: bool,
}

pub(super) fn build<R, O>(
    intent: Build<'_>,
    report: R,
    observe: O,
    regenerate: &dyn Fn(&str) -> Result<String, String>,
) -> Result<(), String>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
{
    NativeArtifacts {
        root: intent.root,
        report,
        observe,
        regenerate,
        event: &mut |_| {},
    }
    .build(
        intent.units,
        intent.output,
        intent.profile,
        intent.kind,
        intent.link_inputs,
        intent.cpp_linker,
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    ObjectHit,
    ObjectMiss,
    BeforeFinalValidation,
    BeforeCachePublication,
    CachePublished,
    BeforeOutputPublication,
    OutputPublished,
}

struct NativeArtifacts<'a, R, O, F> {
    root: &'a Path,
    report: R,
    observe: O,
    regenerate: &'a dyn Fn(&str) -> Result<String, String>,
    event: &'a mut F,
}

impl<R, O, F> NativeArtifacts<'_, R, O, F>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
    F: FnMut(Event),
{
    fn report(&self, message: impl AsRef<str>) {
        (self.report)(message.as_ref());
    }

    fn observe(&self, item: &str, inputs: &[(&str, String)]) -> Result<(), String> {
        (self.observe)(item, inputs)
    }

    fn build(
        &mut self,
        units: &[c::Unit],
        output: &Path,
        profile: &crate::config::Profile,
        kind: crate::config::ArtifactKind,
        link_inputs: &[PathBuf],
        cpp_linker: bool,
    ) -> Result<(), String> {
        self.report(format!(
            "profile: {}; optimization={}, debug-info={}, cross-unit={}, lto={}, runtime-checks={}",
            profile.name,
            if profile.optimized { "enabled" } else { "none" },
            profile.debug_info,
            if profile.lto { "allowed" } else { "explicit" },
            profile.lto,
            if profile.runtime_checks { "on" } else { "off" }
        ));
        let profile_input = serde_json::to_string(profile).map_err(|e| e.to_string())?;
        let toolchain = Toolchain::new(
            profile,
            units.iter().any(|unit| unit.floating),
            units.iter().any(|unit| unit.threads),
            kind,
        )?
        .with_cpp_linker(cpp_linker)
        .with_aggressive_inlining(units.iter().any(|unit| unit.specialization || unit.threads));
        let debug_location = if profile.debug_info {
            self.root.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        let context = toolchain.context()?;
        if context.is_none() {
            self.report("toolchain: native reuse disabled; toolchain closure is not validated for this driver/environment");
        }
        let scratch = self.root.join(format!("work-{}", std::process::id()));
        std::fs::create_dir(&scratch).map_err(|e| e.to_string())?;
        let scratch = crate::Scratch(scratch);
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
                    context.as_ref().map(|context| context.compile_identity()),
                    &code_digest,
                    profile,
                    kind,
                    &debug_location,
                );
                let base_key = object_identity.base_key();
                let closure_path = self
                    .root
                    .join("object-closures")
                    .join(format!("{base_key}.json"));
                let closure = context.as_ref().and_then(|_| load_closure(&closure_path));
                Ok((base_key, closure_path, closure))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let loaded = closure_candidates
            .iter()
            .filter_map(|(_, _, closure)| closure.clone())
            .collect::<Vec<_>>();
        let mut identities = if let Some(context) = &context {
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
                context.as_ref().map(|context| context.compile_identity()),
                &code_digest,
                profile,
                kind,
                &debug_location,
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
                                .as_ref()
                                .map(|context| context.compile_identity().to_owned())
                                .unwrap_or_else(|| "unvalidated".into()),
                        ),
                        ("profile", profile_input.clone()),
                        ("artifact kind", format!("{kind:?}")),
                        ("debug directory", debug_location.clone()),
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
                let object = scratch.0.join(format!("{}.obj", project::symbol(artifact)));
                compile_inputs.push((c_path, object.clone()));
                compiled_artifacts.push((unit, base_key, closure_path));
                object
            };
            object_inputs.push((key, object.clone(), verified_digest));
            objects.push(object);
        }
        let captured = toolchain.compile_many(&compile_inputs, context.as_ref())?;
        for (((unit, base_key, closure_path), dependency), object_input) in
            compiled_artifacts.into_iter().zip(captured).zip(
                object_inputs
                    .iter_mut()
                    .filter(|(_, _, digest)| digest.is_none()),
            )
        {
            let artifact = &unit.identity;
            let code_digest = unit.digest();
            let closure_identity = match (&context, dependency) {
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
                context.as_ref().map(|context| context.compile_identity()),
                &code_digest,
                profile,
                kind,
                &debug_location,
            );
            debug_assert_eq!(base_key, object_identity.base_key());
            let key = object_identity.key(closure_identity.as_deref());
            object_input.0 = key.clone();
            pending.push((
                object_input.1.clone(),
                self.root.join("objects").join(format!("{key}.obj")),
            ));
            self.report(format!(
                "object {}: compiled; C/toolchain inputs changed or object missing/invalid",
                artifact
            ));
        }
        let mut pending_digests = std::collections::HashMap::new();
        let mut object_inputs = object_inputs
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
        // Snapshot explicit native inputs before linking and hash their exact
        // bytes. Source paths alone never authorize reuse of an old link.
        let mut foreign_inputs = Vec::new();
        for (index, input) in link_inputs.iter().enumerate() {
            let extension = input
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(extension.as_str(), "obj" | "o" | "lib" | "a") {
                return Err(
                    "--link-input requires an object (.obj/.o) or static/import library (.lib/.a)"
                        .into(),
                );
            }
            if kind == crate::config::ArtifactKind::StaticLibrary
                && !matches!(extension.as_str(), "obj" | "o")
            {
                return Err("static-library builds accept object link inputs; link dependent libraries into the consuming image".into());
            }
            let (bytes, digest) = {
                let _phase = crate::metrics::phase("link_input_digest");
                let bytes =
                    std::fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?;
                crate::metrics::count("link_input_files", 1);
                crate::metrics::count("link_input_bytes", bytes.len() as u64);
                if matches!(extension.as_str(), "lib" | "a") && !bytes.starts_with(b"!<arch>\n") {
                    return Err("native archives must be regular self-contained archives; thin archives and linker scripts are unsupported".into());
                }
                if matches!(extension.as_str(), "obj" | "o")
                    && !(bytes.starts_with(b"\x7fELF")
                        || bytes.starts_with(&[0x64, 0x86])
                        || bytes.starts_with(&[0, 0, 0xff, 0xff]))
                {
                    return Err("native objects must be ELF or x64 COFF objects; linker scripts are unsupported".into());
                }
                let digest = fingerprint::bytes(&bytes);
                (bytes, digest)
            };
            let snapshot = scratch.0.join(format!("foreign-{index}.{extension}"));
            std::fs::write(&snapshot, bytes).map_err(|e| e.to_string())?;
            object_inputs.push((format!("{}", input.display()), digest.clone()));
            foreign_inputs.push((input, digest));
            objects.push(snapshot);
        }
        self.observe(
            "link",
            &[
                (
                    "objects",
                    serde_json::to_string(&object_inputs).map_err(|e| e.to_string())?,
                ),
                ("profile", profile_input),
                ("artifact kind", format!("{kind:?}")),
                (
                    "image name",
                    if kind == crate::config::ArtifactKind::SharedLibrary {
                        output
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    } else {
                        String::new()
                    },
                ),
                (
                    "toolchain",
                    context
                        .as_ref()
                        .map(|context| {
                            context
                                .link_identity(kind == crate::config::ArtifactKind::StaticLibrary)
                                .to_owned()
                        })
                        .unwrap_or_else(|| "unvalidated".into()),
                ),
                ("debug directory", debug_location.clone()),
            ],
        )?;
        let archive = kind == crate::config::ArtifactKind::StaticLibrary;
        let link_identity = identity::NativeLinkIdentity::new(
            context
                .as_ref()
                .map(|context| context.link_identity(archive)),
            &object_inputs,
            profile,
            kind,
            if kind == crate::config::ArtifactKind::SharedLibrary {
                output.file_name()
            } else {
                None
            },
            &debug_location,
        );
        let link_inputs = link_identity.encoding();
        let base_link_key = link_identity.key();
        let link_closure_path = self
            .root
            .join("links")
            .join(format!("{base_link_key}.json"));
        let cached_link_closure = context
            .as_ref()
            .filter(|_| !archive)
            .and_then(|_| load_closure(&link_closure_path));
        let reusable_link = context.is_some()
            && (archive
                || cached_link_closure
                    .as_ref()
                    .zip(context.as_ref())
                    .is_some_and(|(closure, context)| {
                        toolchain
                            .closure_identity(context, closure)
                            .ok()
                            .flatten()
                            .is_some()
                    }));
        let linked = self
            .root
            .join("links")
            .join(format!("{base_link_key}.{}", kind.extension()));
        let debug = linked.with_extension("pdb");
        let import_library = linked.with_extension("lib");
        let mut captured_link_closure = None;
        let (executable, import_library) = if reusable_link
            && verified(&linked)
            && (!toolchain.separate_debug() || verified(&debug))
            && (!toolchain.import_library() || verified(&import_library))
        {
            self.report("link: reused; object/toolchain inputs and executable integrity match");
            crate::metrics::count("reused_links", 1);
            (linked.clone(), import_library)
        } else {
            if context.is_some() && !archive && !reusable_link && verified(&linked) {
                self.report("link: implicit library dependencies changed or cache record invalid");
            }
            if !verified(&linked) {
                self.report("link: executable missing or failed integrity verification");
            }
            if toolchain.separate_debug() && !verified(&debug) {
                self.report("link: PDB missing or failed integrity verification");
            }
            let executable = if kind == crate::config::ArtifactKind::SharedLibrary {
                scratch.0.join(
                    output
                        .file_name()
                        .ok_or("shared library requires a file name")?,
                )
            } else {
                scratch.0.join(format!("program.{}", kind.extension()))
            };
            let captured = toolchain.link(&objects, &executable, &debug, context.as_ref())?;
            if let (Some(context), Some(closure)) = (&context, captured)
                && toolchain.closure_identity(context, &closure)?.is_some()
            {
                captured_link_closure = Some(closure);
            }
            let cache_link = context.is_some() && (archive || captured_link_closure.is_some());
            if context.is_some() && !cache_link {
                self.report(
                    "link: MSVC dependency capture incomplete; final-image cache unavailable",
                );
            }
            self.report("link: linked; link inputs changed or cached image missing/invalid");
            let linked = self
                .root
                .join("links")
                .join(format!("{base_link_key}.{}", kind.extension()));
            let debug = linked.with_extension("pdb");
            let import_library = linked.with_extension("lib");
            if cache_link {
                pending.push((executable.clone(), linked));
                if toolchain.separate_debug() {
                    pending.push((executable.with_extension("pdb"), debug));
                }
                if toolchain.import_library() {
                    pending.push((executable.with_extension("lib"), import_library.clone()));
                }
            }
            if cache_link {
                pending_closures.push((
                    link_closure_path.clone(),
                    if archive {
                        link_inputs.clone()
                    } else {
                        serde_json::to_vec(captured_link_closure.as_ref().unwrap())
                            .map_err(|e| e.to_string())?
                    },
                ));
            } else if context.is_some() {
                pending_closures.push((link_closure_path.clone(), Vec::new()));
            }
            let import_library = if cache_link {
                import_library
            } else {
                executable.with_extension("lib")
            };
            (executable, import_library)
        };
        (self.event)(Event::BeforeFinalValidation);
        // Newly captured compiler dependencies are replayed after native work
        // before their objects are published. Reused objects were validated
        // before selection; the link consumes their fixed bytes, not headers.
        // Tool components and explicit external link inputs are rechecked for
        // every newly linked candidate below.
        if let Some(context) = &context {
            if toolchain
                .validate_closures(context, &captured_compile_closures)?
                .into_iter()
                .any(|identity| identity.is_none())
            {
                return Err("C compiler dependencies changed during the build; retry".into());
            }
            if !toolchain.validate_context(context)? {
                return Err("C toolchain inputs changed during the build; retry".into());
            }
            if captured_link_closure.as_ref().is_some_and(|closure| {
                toolchain
                    .closure_identity(context, closure)
                    .ok()
                    .flatten()
                    .is_none()
            }) {
                return Err("native link dependencies changed during the build; retry".into());
            }
        }
        for (path, digest) in foreign_inputs {
            if fingerprint::file(path)? != digest {
                return Err("native link inputs changed during the build; retry".into());
            }
        }
        (self.event)(Event::BeforeCachePublication);
        let mut published_executable = executable.clone();
        let mut published_import_library = import_library.clone();
        for (candidate, destination) in pending {
            let _phase = crate::metrics::phase("cache_publish");
            let digest = if let Some(digest) = pending_digests.remove(&candidate) {
                digest
            } else {
                fingerprint::file(&candidate)?
            };
            install_cached(&candidate, &destination, &digest)?;
            if candidate == executable {
                published_executable = destination.clone();
            }
            if candidate == import_library {
                published_import_library = destination;
            }
        }
        for (path, bytes) in pending_closures {
            publish_cached(&path, &bytes)?;
        }
        (self.event)(Event::CachePublished);
        // Publish next to the requested output so the final rename stays on the
        // same filesystem, even when the cache lives on another volume.
        let output = std::path::absolute(output).map_err(|e| e.to_string())?;
        (self.event)(Event::BeforeOutputPublication);
        publish_image(
            &output,
            &published_executable,
            toolchain
                .import_library()
                .then_some(published_import_library.as_path()),
        )?;
        (self.event)(Event::OutputPublished);
        Ok(())
    }
}

fn install_cached(candidate: &Path, destination: &Path, digest: &str) -> Result<(), String> {
    if !(destination.exists() && verified_digest(destination).as_deref() == Some(digest)) {
        std::fs::rename(candidate, destination).map_err(|error| {
            format!(
                "cannot install cache artifact {}: {error}",
                destination.display()
            )
        })?;
    }
    // A crash between the rename and sidecar publication leaves an unusable
    // cache entry, which the next build detects and replaces.
    publish_cached(&integrity_path(destination), digest.as_bytes())
}

#[cfg(all(test, windows))]
fn build_with_events<F: FnMut(Event)>(
    cache: &Cache,
    units: &[c::Unit],
    output: &Path,
    profile: &crate::config::Profile,
    kind: crate::config::ArtifactKind,
    link_inputs: &[PathBuf],
    event: &mut F,
) -> Result<(), String> {
    NativeArtifacts {
        root: &cache.root,
        report: |_: &str| {},
        observe: |item: &str, inputs: &[(&str, String)]| cache.observe(item, inputs),
        regenerate: &|_| Err("unexpected C regeneration".into()),
        event,
    }
    .build(units, output, profile, kind, link_inputs, false)
}

fn publish_image(output: &Path, image: &Path, import: Option<&Path>) -> Result<(), String> {
    let _phase = crate::metrics::phase("final_image_publish");
    crate::metrics::count("final_image_publications", 1);
    let bytes = std::fs::read(image).map_err(|e| e.to_string())?;
    crate::metrics::count("final_image_files", 1);
    crate::metrics::count("final_image_bytes", bytes.len() as u64);
    let permissions = std::fs::metadata(image)
        .map_err(|e| e.to_string())?
        .permissions();
    let destination = output.with_extension("lib");
    let previous = if let Some(import) = import {
        let previous = match std::fs::read(&destination) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        };
        let import = std::fs::read(import).map_err(|e| e.to_string())?;
        crate::metrics::count("final_image_files", 1);
        crate::metrics::count("final_image_bytes", import.len() as u64);
        publish(&destination, &import)?;
        previous
    } else {
        None
    };
    let result = publish_with_permissions(output, &bytes, Some(permissions), Publication::Output);
    if let Err(error) = &result
        && import.is_some()
    {
        let rollback = if let Some(previous) = previous {
            publish(&destination, &previous)
        } else {
            std::fs::remove_file(&destination).map_err(|e| e.to_string())
        };
        if let Err(rollback) = rollback {
            return Err(format!(
                "{error}; restoring the previous import library also failed: {rollback}"
            ));
        }
    }
    result
}

fn verified_digest(path: &Path) -> Option<String> {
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

fn verified(path: &Path) -> bool {
    verified_digest(path).is_some()
}

fn link_input_digest(path: &Path) -> Result<String, String> {
    let _phase = crate::metrics::phase("link_input_digest");
    fingerprint::file_with_bytes(path).map(|(digest, bytes)| {
        crate::metrics::count("link_input_files", 1);
        crate::metrics::count("link_input_bytes", bytes);
        digest
    })
}

fn integrity_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".sha256");
    PathBuf::from(name)
}

fn load_closure(path: &Path) -> Option<crate::toolchain::DependencyClosure> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::config::{ArtifactKind, Profile};

    #[test]
    fn installs_cache_files_atomically_and_preserves_locked_destinations() {
        use std::os::windows::fs::OpenOptionsExt;

        let root = std::env::temp_dir().join(format!(
            "zeo cache install {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let candidate = root.join("candidate.obj");
        let destination = root.join("cached.obj");
        let first = b"first object";
        let second = b"second object";
        let first_digest = fingerprint::bytes(first);
        let second_digest = fingerprint::bytes(second);

        std::fs::write(&candidate, first).unwrap();
        install_cached(&candidate, &destination, &first_digest).unwrap();
        assert!(!candidate.exists());
        assert_eq!(verified_digest(&destination), Some(first_digest.clone()));

        std::fs::write(&candidate, first).unwrap();
        install_cached(&candidate, &destination, &first_digest).unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), first);

        std::fs::write(&destination, b"corrupt").unwrap();
        std::fs::write(&candidate, second).unwrap();
        install_cached(&candidate, &destination, &second_digest).unwrap();
        assert_eq!(verified_digest(&destination), Some(second_digest.clone()));

        std::fs::remove_file(integrity_path(&destination)).unwrap();
        std::fs::write(&candidate, first).unwrap();
        install_cached(&candidate, &destination, &first_digest).unwrap();
        assert_eq!(verified_digest(&destination), Some(first_digest.clone()));

        std::fs::write(&candidate, second).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&destination)
            .unwrap();
        assert!(install_cached(&candidate, &destination, &second_digest).is_err());
        drop(lock);
        assert_eq!(std::fs::read(&destination).unwrap(), first);
        assert_eq!(verified_digest(&destination), Some(first_digest));
        assert_eq!(std::fs::read(&candidate).unwrap(), second);

        std::fs::remove_file(integrity_path(&destination)).unwrap();
        std::fs::create_dir(integrity_path(&destination)).unwrap();
        assert!(install_cached(&candidate, &destination, &second_digest).is_err());
        assert!(verified_digest(&destination).is_none());
        std::fs::remove_dir(integrity_path(&destination)).unwrap();
        std::fs::write(&candidate, first).unwrap();
        install_cached(&candidate, &destination, &fingerprint::bytes(first)).unwrap();
        assert_eq!(
            verified_digest(&destination),
            Some(fingerprint::bytes(first))
        );
    }

    #[test]
    fn owns_native_reuse_validation_and_publication_outcomes() {
        let root = std::env::temp_dir().join(format!(
            "zeo native artifacts {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let cache = Cache::open(&root.join("cache"), false, false).unwrap();
        let header = cache.root.join("generated/value.h");
        std::fs::write(&header, "#define VALUE 42\n").unwrap();
        let unit = c::Unit {
            threads: false,
            identity: "/main.zeo".into(),
            specialization: false,
            code: "#include \"value.h\"\nint main(void) { return VALUE; }\n".into(),
            cached_digest: None,
            floating: false,
        };
        let units = [unit];
        let profile = Profile::named("iteration").unwrap();
        let output = root.join("program.exe");

        let mut cold = Vec::new();
        build_with_events(
            &cache,
            &units,
            &output,
            &profile,
            ArtifactKind::Executable,
            &[],
            &mut |event| cold.push(event),
        )
        .unwrap();
        assert!(cold.contains(&Event::ObjectMiss), "{cold:?}");
        assert!(cold.contains(&Event::CachePublished), "{cold:?}");
        assert!(cold.contains(&Event::OutputPublished), "{cold:?}");
        assert!(
            std::fs::read_dir(cache.root.join("links"))
                .unwrap()
                .any(|entry| entry
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "exe")),
            "validated executable is cached"
        );

        let mut warm = Vec::new();
        build_with_events(
            &cache,
            &units,
            &output,
            &profile,
            ArtifactKind::Executable,
            &[],
            &mut |event| warm.push(event),
        )
        .unwrap();
        assert!(warm.contains(&Event::ObjectHit), "{warm:?}");
        assert!(!warm.contains(&Event::ObjectMiss), "{warm:?}");

        let closure = std::fs::read_dir(cache.root.join("object-closures"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::write(&closure, b"{invalid").unwrap();
        let mut invalid = Vec::new();
        build_with_events(
            &cache,
            &units,
            &output,
            &profile,
            ArtifactKind::Executable,
            &[],
            &mut |event| invalid.push(event),
        )
        .unwrap();
        assert!(invalid.contains(&Event::ObjectMiss), "{invalid:?}");
        assert!(load_closure(&closure).is_some());

        for entry in std::fs::read_dir(cache.root.join("objects")).unwrap() {
            let path = entry.unwrap().path();
            std::fs::remove_file(path).unwrap();
        }
        let mut mutation = Vec::new();
        let error = build_with_events(
            &cache,
            &units,
            &output,
            &profile,
            ArtifactKind::Executable,
            &[],
            &mut |event| {
                mutation.push(event);
                if event == Event::BeforeFinalValidation {
                    std::fs::write(&header, "#define VALUE 41\n").unwrap();
                }
            },
        )
        .unwrap_err();
        assert!(
            error.contains("dependencies changed during the build"),
            "{error}"
        );
        assert!(!mutation.contains(&Event::CachePublished), "{mutation:?}");

        let blocked_output = root.join("blocked.exe");
        std::fs::create_dir(&blocked_output).unwrap();
        let mut publication = Vec::new();
        let error = build_with_events(
            &cache,
            &units,
            &blocked_output,
            &profile,
            ArtifactKind::Executable,
            &[],
            &mut |event| publication.push(event),
        )
        .unwrap_err();
        assert!(
            publication.contains(&Event::CachePublished),
            "{publication:?}"
        );
        assert!(
            publication.contains(&Event::BeforeOutputPublication),
            "{publication:?}"
        );
        assert!(
            !publication.contains(&Event::OutputPublished),
            "{publication:?}"
        );
        assert!(!error.is_empty());
    }
}

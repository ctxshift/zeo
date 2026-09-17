use crate::{
    c, check, fingerprint,
    project::{self, Project},
    toolchain::Toolchain,
};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

const OBJECT_KEY_SCHEMA: &str = "zeo-native-object-v3";
const LINK_KEY_SCHEMA: &str = "zeo-native-link-v4";

pub struct Cache {
    pub root: PathBuf,
    _lock: File,
    explain: bool,
    explain_stdout: bool,
    compiler: String,
}

#[derive(Serialize, Deserialize)]
struct Checked {
    digest: String,
    program: String,
}

impl Cache {
    pub fn open(root: &Path, explain: bool, explain_stdout: bool) -> Result<Self, String> {
        let root = std::path::absolute(root).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("lock"))
            .map_err(|e| e.to_string())?;
        lock.lock()
            .map_err(|e| format!("cannot lock build cache: {e}"))?;
        for directory in [
            "checked",
            "generated",
            "objects",
            "links",
            "observed",
            "object-closures",
            "link-closures",
        ] {
            std::fs::create_dir_all(root.join(directory)).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            root,
            _lock: lock,
            explain,
            explain_stdout,
            compiler: fingerprint::file(&std::env::current_exe().map_err(|e| e.to_string())?)?,
        })
    }
    pub fn report(&self, message: impl AsRef<str>) {
        if self.explain {
            if self.explain_stdout {
                println!("{}", message.as_ref());
            } else {
                eprintln!("{}", message.as_ref());
            }
        }
    }
    pub fn checked(
        &self,
        project: &Project,
    ) -> Result<check::Program, crate::diagnostics::Failure> {
        self.observe(
            "check",
            &[
                ("compiler", self.compiler.clone()),
                (
                    "source membership",
                    serde_json::to_string(
                        &project
                            .sources
                            .iter()
                            .map(|s| &s.logical)
                            .collect::<Vec<_>>(),
                    )
                    .map_err(|e| e.to_string())?,
                ),
                ("entry module", project.entry.clone()),
                ("artifact kind", format!("{:?}", project.kind)),
            ],
        )?;
        let inputs: Vec<_> = project
            .sources
            .iter()
            .map(|s| (&s.logical, &s.module, &s.imports, &s.text))
            .collect();
        let key = fingerprint::bytes(
            &serde_json::to_vec(&(
                &self.compiler,
                &project.entry,
                project.kind,
                inputs,
                &project.settings,
            ))
            .map_err(|e| e.to_string())?,
        );
        let path = self.root.join("checked").join(format!("{key}.json"));
        if let Ok(bytes) = std::fs::read(&path)
            && let Ok(saved) = serde_json::from_slice::<Checked>(&bytes)
            && fingerprint::bytes(saved.program.as_bytes()) == saved.digest
            && let Ok(program) = serde_json::from_str(&saved.program)
        {
            self.report("check: reused; source membership, contents and compiler identity match");
            return Ok(program);
        }
        let program = check::check(project)?;
        for source in &project.sources {
            self.observe(
                &format!("source {}", source.logical),
                &[("contents", fingerprint::bytes(source.text.as_bytes()))],
            )?;
        }
        for function in &program.functions {
            if function.task.is_some() {
                self.observe(
                    &format!("async permission {}", function.symbol),
                    &[("transfer", function.transfer.to_string())],
                )?;
            }
        }
        let payload = serde_json::to_string(&program).map_err(|e| e.to_string())?;
        let saved = Checked {
            digest: fingerprint::bytes(payload.as_bytes()),
            program: payload,
        };
        publish_cached(
            &path,
            &serde_json::to_vec(&saved).map_err(|e| e.to_string())?,
        )?;
        self.report("check: checked; source/compiler fingerprint changed or checked artifact missing/invalid");
        Ok(program)
    }

    fn observe(&self, item: &str, inputs: &[(&str, String)]) -> Result<(), String> {
        let path = self
            .root
            .join("observed")
            .join(format!("{}.json", fingerprint::bytes(item.as_bytes())));
        let previous: std::collections::BTreeMap<String, String> = {
            let _phase = crate::metrics::phase("observation_load");
            crate::metrics::count("observation_loads", 1);
            match std::fs::read(&path) {
                Ok(bytes) => {
                    crate::metrics::count("observation_files", 1);
                    crate::metrics::count("observation_bytes", bytes.len() as u64);
                    serde_json::from_slice(&bytes).unwrap_or_default()
                }
                Err(_) => Default::default(),
            }
        };
        let current: std::collections::BTreeMap<_, _> = inputs.iter().cloned().collect();
        if previous.len() == current.len()
            && current
                .iter()
                .all(|(key, value)| previous.get(*key) == Some(value))
        {
            return Ok(());
        }
        for (input, value) in &current {
            if previous.get(*input) != Some(value) {
                self.report(format!(
                    "{item}: {input} changed{}",
                    if previous.is_empty() {
                        " (first observation or missing record)"
                    } else {
                        ""
                    }
                ));
            }
        }
        publish_cached(
            &path,
            &serde_json::to_vec(&current).map_err(|e| e.to_string())?,
        )
    }

    pub fn build(
        &self,
        units: &[c::Unit],
        output: &Path,
        profile: &crate::config::Profile,
        kind: crate::config::ArtifactKind,
        link_inputs: &[PathBuf],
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
        )?;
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
                let base_key = fingerprint::bytes(
                    &serde_json::to_vec(&(
                        OBJECT_KEY_SCHEMA,
                        context.as_ref().map(|context| context.compile_identity()),
                        &unit.code,
                        profile,
                        kind,
                        &debug_location,
                        "C11-profile-v1",
                    ))
                    .map_err(|e| e.to_string())?,
                );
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
            let validated_closure = closure.and_then(|closure| {
                identities
                    .next()
                    .flatten()
                    .map(|identity| (closure, identity))
            });
            let key = validated_closure.as_ref().map_or_else(
                || base_key.clone(),
                |(_, closure)| {
                    fingerprint::bytes(
                        &serde_json::to_vec(&(OBJECT_KEY_SCHEMA, &base_key, closure)).unwrap(),
                    )
                },
            );
            let cached = self.root.join("objects").join(format!("{key}.obj"));
            let verified_digest = validated_closure
                .as_ref()
                .and_then(|_| verified_digest(&cached));
            let reused = verified_digest.is_some();
            let c_path = self
                .root
                .join("generated")
                .join(format!("{}.c", project::symbol(artifact)));
            if reused {
                crate::metrics::count("reused_object_digests", 1);
                self.report(format!(
                    "C {}: reused; verified object matches regenerated contents",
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
                            bytes == unit.code.as_bytes()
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
                    publish_cached(&c_path, unit.code.as_bytes())?;
                    self.report(format!(
                        "C {}: generated; checked output changed or artifact missing/invalid",
                        artifact
                    ));
                }
                crate::metrics::count("object_observation_loads", 1);
                self.observe(
                    &format!("object {}", artifact),
                    &[
                        ("generated C", fingerprint::bytes(unit.code.as_bytes())),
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
                compiled_artifacts.push((artifact, base_key, closure_path));
                object
            };
            object_inputs.push((key, object.clone(), verified_digest));
            objects.push(object);
        }
        let captured = toolchain.compile_many(&compile_inputs, context.as_ref())?;
        for (((artifact, base_key, closure_path), dependency), object_input) in
            compiled_artifacts.into_iter().zip(captured).zip(
                object_inputs
                    .iter_mut()
                    .filter(|(_, _, digest)| digest.is_none()),
            )
        {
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
            let key = closure_identity.map_or(base_key.clone(), |closure| {
                fingerprint::bytes(
                    &serde_json::to_vec(&(OBJECT_KEY_SCHEMA, &base_key, closure)).unwrap(),
                )
            });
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
        let mut object_inputs = object_inputs
            .into_iter()
            .map(|(key, path, digest)| {
                digest
                    .map(Ok)
                    .unwrap_or_else(|| link_input_digest(&path))
                    .map(|digest| (key, digest))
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
        let link_inputs = serde_json::to_vec(&(
            LINK_KEY_SCHEMA,
            context
                .as_ref()
                .map(|context| context.link_identity(archive)),
            object_inputs,
            profile,
            kind,
            if kind == crate::config::ArtifactKind::SharedLibrary {
                output.file_name()
            } else {
                None
            },
            &debug_location,
        ))
        .map_err(|e| e.to_string())?;
        let base_link_key = fingerprint::bytes(&link_inputs);
        // The supported linker capture cannot prove complete implicit inputs,
        // so executable and DLL cache hits are disabled. Static archives are
        // reusable from their exact objects and archive-tool identity.
        let reusable_link = context.is_some() && archive;
        let linked = self
            .root
            .join("links")
            .join(format!("{base_link_key}.{}", kind.extension()));
        let debug = linked.with_extension("pdb");
        let import_library = linked.with_extension("lib");
        let (executable, import_library) = if reusable_link
            && verified(&linked)
            && (!toolchain.separate_debug() || verified(&debug))
            && (!toolchain.import_library() || verified(&import_library))
        {
            self.report("link: reused; object/toolchain inputs and executable integrity match");
            crate::metrics::count("reused_links", 1);
            (linked.clone(), import_library)
        } else {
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
            toolchain.link(&objects, &executable, &debug, context.as_ref())?;
            if context.is_some() && !archive {
                self.report(
                    "link: MSVC dependency capture incomplete; final-image cache unavailable",
                );
            }
            self.report(
                "link: linked; object/toolchain inputs changed or executable missing/invalid",
            );
            let linked = self
                .root
                .join("links")
                .join(format!("{base_link_key}.{}", kind.extension()));
            let debug = linked.with_extension("pdb");
            let import_library = linked.with_extension("lib");
            pending.push((executable.clone(), linked));
            if toolchain.separate_debug() {
                pending.push((executable.with_extension("pdb"), debug));
            }
            if toolchain.import_library() {
                pending.push((executable.with_extension("lib"), import_library.clone()));
            }
            pending_closures.push((
                self.root
                    .join("links")
                    .join(format!("{base_link_key}.json")),
                link_inputs.clone(),
            ));
            (executable, import_library)
        };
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
        }
        for (path, digest) in foreign_inputs {
            if fingerprint::file(path)? != digest {
                return Err("native link inputs changed during the build; retry".into());
            }
        }
        for (candidate, destination) in pending {
            let bytes = std::fs::read(&candidate).map_err(|e| e.to_string())?;
            publish_with_permissions(
                &destination,
                &bytes,
                Some(
                    std::fs::metadata(&candidate)
                        .map_err(|e| e.to_string())?
                        .permissions(),
                ),
                Publication::Cache,
            )?;
            publish_cached(
                &integrity_path(&destination),
                fingerprint::bytes(&bytes).as_bytes(),
            )?;
        }
        for (path, bytes) in pending_closures {
            publish_cached(&path, &bytes)?;
        }
        // Publish next to the requested output so the final rename stays on the
        // same filesystem, even when the cache lives on another volume.
        let output = std::path::absolute(output).map_err(|e| e.to_string())?;
        publish_image(
            &output,
            &executable,
            toolchain
                .import_library()
                .then_some(import_library.as_path()),
        )
    }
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

fn load_closure(path: &Path) -> Option<crate::toolchain::DependencyClosure> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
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

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None, Publication::Output)
}

enum Publication {
    Cache,
    Output,
}

fn publish_cached(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None, Publication::Cache)
}

fn publish_with_permissions(
    path: &Path,
    bytes: &[u8],
    permissions: Option<std::fs::Permissions>,
    publication: Publication,
) -> Result<(), String> {
    let _phase =
        matches!(publication, Publication::Cache).then(|| crate::metrics::phase("cache_publish"));
    let parent = path.parent().ok_or("artifact needs a parent directory")?;
    let temporary = parent.join(format!(".zeo-publish-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    use std::io::Write;
    let result = (|| {
        file.write_all(bytes).map_err(|e| e.to_string())?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)
                .map_err(|e| e.to_string())?;
        }
        // Cache entries can be rebuilt after loss or failed integrity checks.
        // Keep atomic replacement, without a disk flush for every cache file.
        if matches!(publication, Publication::Output) {
            file.sync_all().map_err(|e| e.to_string())?;
        }
        drop(file);
        std::fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

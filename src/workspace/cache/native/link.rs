use super::objects::{PreparedObjects, load_closure, verified, verified_digest};
use super::{BuildParams, Event, NativeArtifacts};
use crate::identity;
use std::path::{Path, PathBuf};

pub(super) struct LinkedArtifacts {
    pub(super) executable: PathBuf,
    pub(super) import_library: PathBuf,
    pub(super) link_closure: Option<crate::toolchain::DependencyClosure>,
    pub(super) debug_map_inputs: Vec<(PathBuf, i64)>,
    pub(super) standalone_pdb: Option<(PathBuf, PathBuf)>,
    pub(super) newly_linked: bool,
}

impl<R, O, F> NativeArtifacts<'_, R, O, F>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
    F: FnMut(Event),
{
    pub(super) fn link_artifacts<'a>(
        &mut self,
        prepared: &mut PreparedObjects<'a>,
        params: BuildParams<'_>,
        output: &Path,
        link_inputs: &'a [PathBuf],
    ) -> Result<LinkedArtifacts, String> {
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
        let apple_link = context.is_some_and(|ctx| toolchain.uses_apple_link_cache(ctx));
        let mut debug_map_inputs = Vec::new();
        #[cfg(target_os = "macos")]
        if toolchain.target_os() == "macos"
            && profile.debug_info
            && !profile.lto.is_enabled()
            && kind != crate::config::ArtifactKind::StaticLibrary
        {
            for (object, (_, digest)) in prepared.objects.iter_mut().zip(&prepared.object_inputs) {
                let retained = retain_debug_object(self.root, object, digest, mode)?;
                debug_map_inputs.push((retained.clone(), debug_object_mtime(&retained)?));
                *object = retained;
            }
        }
        // Stream-validate explicit native inputs and hold read locks on Windows
        // across linking instead of copying full archives into scratch each build.
        let mut foreign_locks = Vec::with_capacity(link_inputs.len());
        for input in link_inputs {
            let validated = {
                let _phase = crate::metrics::phase("link_input_digest");
                let validated = zeo_build::link_input::validate_and_hash(
                    input,
                    kind == crate::config::ArtifactKind::StaticLibrary,
                )?;
                crate::metrics::count("link_input_files", 1);
                crate::metrics::count("link_input_bytes", validated.bytes);
                validated
            };
            if apple_link && matches!(validated.extension.as_str(), "o" | "obj") {
                // External objects can carry DWARF regardless of the Zeo profile.
                // Mach-O debug maps check their timestamps as well as their paths.
                let modified = debug_object_mtime(&validated.path)?;
                debug_map_inputs.push((validated.path.clone(), modified));
            }
            prepared.object_inputs.push((
                format!("{}", validated.path.display()),
                validated.digest.clone(),
            ));
            prepared
                .foreign_inputs
                .push((input, validated.digest.clone(), validated.is_locked()));
            prepared.object_slot_names.push(None);
            prepared.objects.push(validated.path.clone());
            foreign_locks.push(validated);
        }
        self.observe(
            "link",
            &[
                (
                    "objects",
                    serde_json::to_string(&prepared.object_inputs).map_err(|e| e.to_string())?,
                ),
                ("profile", profile_input.to_owned()),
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
                    context.map_or_else(
                        || "unvalidated".into(),
                        |context| {
                            context
                                .link_identity(kind == crate::config::ArtifactKind::StaticLibrary)
                                .to_owned()
                        },
                    ),
                ),
                ("debug directory", debug_location.to_owned()),
            ],
        )?;
        let archive = kind == crate::config::ArtifactKind::StaticLibrary;
        let link_cache_supported = context.is_some_and(|ctx| ctx.supports_link_cache(archive));
        let link_identity = identity::NativeLinkIdentity::new(
            context.map(|context| context.link_identity(archive)),
            &prepared.object_inputs,
            profile,
            kind,
            if kind == crate::config::ArtifactKind::SharedLibrary {
                output.file_name()
            } else {
                None
            },
            debug_location,
        )
        .with_debug_map_inputs(&debug_map_inputs);
        let link_inputs = link_identity.encoding();
        let base_link_key = link_identity.key();
        let link_closure_path = self
            .root
            .join("links")
            .join(format!("{base_link_key}.json"));
        let mut expected_image_digest = None;
        let cached_link_closure = context
            .filter(|ctx| !archive && ctx.supports_link_cache(false))
            .and_then(|_| {
                if apple_link {
                    let record = std::fs::read(&link_closure_path).ok()?;
                    let (digest, closure, image_digest): (
                        String,
                        crate::toolchain::DependencyClosure,
                        String,
                    ) = serde_json::from_slice(&record).ok()?;
                    let bytes =
                        serde_json::to_vec(&(&base_link_key, &closure, &image_digest)).ok()?;
                    if crate::fingerprint::bytes(&bytes) != digest {
                        return None;
                    }
                    expected_image_digest = Some(image_digest);
                    Some(closure)
                } else {
                    load_closure(&link_closure_path)
                }
            });
        let reusable_link =
            link_cache_supported
                && (archive
                    || cached_link_closure.as_ref().zip(context).is_some_and(
                        |(closure, context)| toolchain.validate_link_closure(context, closure),
                    ));
        let linked = self.root.join("links").join(format!(
            "{base_link_key}.{}",
            toolchain.artifact_extension()
        ));
        let debug = linked.with_extension("pdb");
        let import_library = linked.with_extension("lib");
        let image_digest = verified_digest(&linked);
        let image_matches =
            image_digest.is_some() && (!apple_link || expected_image_digest == image_digest);
        let mut captured_link_closure = None;
        let mut standalone_pdb = None;
        let mut newly_linked = false;
        let (executable, import_library) = if reusable_link
            && image_matches
            && (!toolchain.separate_debug() || verified(&debug))
            && (!toolchain.import_library() || verified(&import_library))
        {
            drop(foreign_locks);
            self.report("link: reused; object/toolchain inputs and executable integrity match");
            crate::metrics::count("reused_links", 1);
            if apple_link {
                crate::metrics::count("links", 0);
                captured_link_closure = cached_link_closure;
            }
            (linked.clone(), import_library)
        } else {
            if mode == super::BuildMode::CachedOnly {
                return Err("cached test harness requires linking".into());
            }
            newly_linked = true;
            if link_cache_supported
                && !archive
                && (!reusable_link || !image_matches)
                && image_digest.is_some()
            {
                self.report("link: implicit library dependencies changed or cache record invalid");
            }
            if image_digest.is_none() {
                self.report("link: executable missing or failed integrity verification");
            }
            if toolchain.separate_debug() && !verified(&debug) {
                self.report("link: PDB missing or failed integrity verification");
            }
            let incremental_slot = toolchain.uses_incremental_slot();
            let (link_dir, link_debug, link_objects) = if incremental_slot {
                let slot_key = crate::fingerprint::bytes(
                    &serde_json::to_vec(&(
                        "zeo-incremental-link-slot-v2",
                        toolchain.resolved_linker().kind,
                        context.map(|ctx| ctx.link_identity(archive)),
                        profile,
                        kind,
                        output.file_name().map(std::ffi::OsStr::as_encoded_bytes),
                        debug_location,
                    ))
                    .map_err(|e| e.to_string())?,
                );
                let dir = self.root.join("incremental-links").join(&slot_key);
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let slot_pdb = self.root.join("links").join(format!("slot-{slot_key}.pdb"));
                let staged = stage_incremental_objects(
                    &dir,
                    self.root,
                    &prepared.objects,
                    &prepared.object_inputs,
                    &prepared.object_slot_names,
                )?;
                (dir, slot_pdb, staged)
            } else {
                (scratch.to_path_buf(), debug, prepared.objects.clone())
            };
            let executable = if kind == crate::config::ArtifactKind::SharedLibrary {
                link_dir.join(
                    output
                        .file_name()
                        .ok_or("shared library requires a file name")?,
                )
            } else {
                link_dir.join(format!("program.{}", toolchain.artifact_extension()))
            };
            let link_result = toolchain.link(&link_objects, &executable, &link_debug, context);
            drop(foreign_locks);
            let captured = match link_result {
                Ok(captured) => captured,
                Err(error) => {
                    if incremental_slot {
                        let _ = std::fs::remove_dir_all(&link_dir);
                    }
                    return Err(error);
                }
            };
            if let (Some(context), Some(closure)) = (context, captured)
                && context.supports_link_cache(false)
            {
                if toolchain.validate_link_closure(context, &closure) {
                    captured_link_closure = Some(closure);
                } else if apple_link {
                    return Err("native link dependencies changed during the build; retry".into());
                }
            }
            let cache_link = link_cache_supported && (archive || captured_link_closure.is_some());
            if link_cache_supported && !cache_link {
                self.report(
                    "link: linker dependency capture incomplete; final-image cache unavailable",
                );
            } else if context.is_some() && !link_cache_supported {
                self.report(
                    "link: linker dependency capture unsupported for this driver/mode; final-image cache unavailable",
                );
            }
            self.report("link: linked; link inputs changed or cached image missing/invalid");
            let linked = self.root.join("links").join(format!(
                "{base_link_key}.{}",
                toolchain.artifact_extension()
            ));
            let debug = linked.with_extension("pdb");
            let import_library = linked.with_extension("lib");
            if cache_link {
                prepared.pending.push((executable.clone(), linked));
                if toolchain.separate_debug() {
                    prepared
                        .pending
                        .push((executable.with_extension("pdb"), debug));
                }
                if toolchain.import_library() {
                    prepared
                        .pending
                        .push((executable.with_extension("lib"), import_library.clone()));
                }
            } else if toolchain.separate_debug() {
                let target_pdb = if incremental_slot { link_debug } else { debug };
                standalone_pdb = Some((executable.with_extension("pdb"), target_pdb));
            }
            if cache_link {
                prepared.pending_closures.push((
                    link_closure_path.clone(),
                    if archive {
                        link_inputs
                    } else if apple_link {
                        let closure = captured_link_closure.as_ref().unwrap();
                        // The image and record are published separately. A crash
                        // may leave a complete new image beside an older record.
                        let image_digest = crate::fingerprint::file(&executable)?;
                        prepared
                            .pending_digests
                            .insert(executable.clone(), image_digest.clone());
                        let bytes = serde_json::to_vec(&(&base_link_key, closure, &image_digest))
                            .map_err(|e| e.to_string())?;
                        serde_json::to_vec(&(
                            crate::fingerprint::bytes(&bytes),
                            closure,
                            image_digest,
                        ))
                        .map_err(|e| e.to_string())?
                    } else {
                        serde_json::to_vec(captured_link_closure.as_ref().unwrap())
                            .map_err(|e| e.to_string())?
                    },
                ));
            } else if context.is_some() {
                prepared
                    .pending_closures
                    .push((link_closure_path.clone(), Vec::new()));
            }
            let import_library = if cache_link {
                import_library
            } else {
                executable.with_extension("lib")
            };
            (executable, import_library)
        };
        Ok(LinkedArtifacts {
            executable,
            import_library,
            link_closure: captured_link_closure,
            debug_map_inputs,
            standalone_pdb,
            newly_linked,
        })
    }
}

#[cfg(target_os = "macos")]
fn retain_debug_object(
    cache: &Path,
    object: &Path,
    digest: &str,
    mode: super::BuildMode,
) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;

    // ld records the path and mtime of its input. Give it a content-addressed
    // path independently of whether the verified object hit or was built in
    // scratch. Dependency records still describe the normal object cache.
    let retained = cache
        .join("objects")
        .join("debug")
        .join(format!("{digest}.obj"));
    if let Ok(metadata) = std::fs::metadata(&retained) {
        let original = std::fs::metadata(object).map_err(|error| error.to_string())?;
        if (metadata.dev(), metadata.ino()) == (original.dev(), original.ino())
            || crate::fingerprint::file(&retained).is_ok_and(|actual| actual == digest)
        {
            return Ok(retained);
        }
    }
    if mode == super::BuildMode::CachedOnly {
        return Err("cached test harness debug object is missing or invalid".into());
    }
    std::fs::create_dir_all(retained.parent().unwrap()).map_err(|error| error.to_string())?;
    if std::fs::hard_link(object, &retained).is_err() {
        let bytes = std::fs::read(object).map_err(|error| error.to_string())?;
        if crate::fingerprint::bytes(&bytes) != digest {
            return Err("native debug object changed during the build; retry".into());
        }
        super::super::publish_cached(&retained, &bytes)?;
    }
    Ok(retained)
}

#[cfg(unix)]
pub(super) fn debug_object_mtime(path: &Path) -> Result<i64, String> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path)
        .map(|metadata| metadata.mtime())
        .map_err(|error| format!("cannot read native debug object timestamp: {error}"))
}

#[cfg(not(unix))]
pub(super) fn debug_object_mtime(_: &Path) -> Result<i64, String> {
    Err("native debug object timestamps require a Unix toolchain".into())
}

fn stage_incremental_objects(
    link_dir: &Path,
    cache_root: &Path,
    objects: &[PathBuf],
    object_inputs: &[(String, String)],
    slot_names: &[Option<String>],
) -> Result<Vec<PathBuf>, String> {
    let objs_dir = link_dir.join("objs");
    std::fs::create_dir_all(&objs_dir).map_err(|e| e.to_string())?;
    let manifest_path = objs_dir.join("manifest.json");
    let manifest: std::collections::BTreeMap<String, String> = std::fs::read(&manifest_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut new_manifest = std::collections::BTreeMap::new();
    let mut staged = Vec::with_capacity(objects.len());
    let mut native_index = 0usize;

    for ((src_path, (_, digest)), slot_name) in objects.iter().zip(object_inputs).zip(slot_names) {
        let target_name = if let Some(name) = slot_name {
            Some(name.clone())
        } else if src_path.starts_with(cache_root)
            && src_path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("obj"))
        {
            let name = format!("native_{native_index:04}.obj");
            native_index += 1;
            Some(name)
        } else {
            None
        };
        if let Some(name) = target_name {
            let dst = objs_dir.join(&name);
            if manifest.get(&name) != Some(digest) || !dst.is_file() {
                let bytes = std::fs::read(src_path)
                    .map_err(|error| format!("{}: {error}", src_path.display()))?;
                super::super::publish_cached(&dst, &bytes)?;
            }
            new_manifest.insert(name, digest.clone());
            staged.push(dst);
        } else {
            staged.push(src_path.clone());
        }
    }

    for entry in std::fs::read_dir(&objs_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("obj"))
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| !new_manifest.contains_key(name))
        {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
    }

    super::super::publish_cached(
        &manifest_path,
        &serde_json::to_vec(&new_manifest).map_err(|e| e.to_string())?,
    )?;
    Ok(staged)
}

use super::super::{Publication, publish, publish_cached, publish_with_permissions};
use super::link::{LinkedArtifacts, debug_object_mtime};
use super::objects::{PreparedObjects, integrity_path, verified_digest};
use super::{Event, NativeArtifacts};
use crate::toolchain::Toolchain;
use crate::{fingerprint, toolchain::ToolchainContext};
use std::path::{Path, PathBuf};

impl<R, O, F> NativeArtifacts<'_, R, O, F>
where
    R: Fn(&str),
    O: Fn(&str, &[(&str, String)]) -> Result<(), String>,
    F: FnMut(Event),
{
    pub(super) fn publish_artifacts(
        &mut self,
        prepared: &PreparedObjects<'_>,
        linked: LinkedArtifacts,
        toolchain: &Toolchain,
        context: Option<&ToolchainContext>,
        output: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        let LinkedArtifacts {
            executable,
            import_library,
            link_closure,
            debug_map_inputs,
            standalone_pdb,
            newly_linked,
        } = linked;
        (self.event)(Event::BeforeFinalValidation);
        // Recheck reused objects alongside new ones before publishing. An Apple
        // image hit also rechecks the saved compile and link snapshots. Its
        // reused objects already replayed any required transcripts on selection.
        if let Some(context) = context {
            let mut final_compile_closures = prepared.captured_compile_closures.clone();
            if prepared.compiled_any || toolchain.uses_apple_link_cache(context) {
                final_compile_closures.extend(prepared.reused_compile_closures.iter().cloned());
            }
            (self.validate_native_sources)(
                &prepared.captured_compile_closures,
                &prepared.reused_compile_closures,
            )?;
            if !final_compile_closures.is_empty() {
                let files_only = toolchain.uses_apple_link_cache(context)
                    && !prepared.compiled_any
                    && !newly_linked;
                let valid = if files_only {
                    toolchain.recheck_compiler_files(context, &final_compile_closures)?
                } else {
                    toolchain
                        .validate_closures(context, &final_compile_closures)?
                        .iter()
                        .all(Option::is_some)
                };
                if !valid {
                    return Err("C compiler dependencies changed during the build; retry".into());
                }
            }
            if (!final_compile_closures.is_empty()
                || link_closure.is_some()
                || !prepared.pending.is_empty())
                && !toolchain.validate_context(context)
            {
                return Err("C toolchain inputs changed during the build; retry".into());
            }
            if link_closure
                .as_ref()
                .is_some_and(|closure| !toolchain.validate_link_closure(context, closure))
            {
                return Err("native link dependencies changed during the build; retry".into());
            }
        }
        if newly_linked || link_closure.is_some() {
            for (path, digest, locked) in &prepared.foreign_inputs {
                if !locked && !path.starts_with(self.root) && fingerprint::file(path)? != *digest {
                    return Err("native link inputs changed during the build; retry".into());
                }
            }
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if self.mode == super::BuildMode::CachedOnly
            && !std::fs::read(&executable)
                .is_ok_and(|bytes| super::test_image::is_plain_executable(&bytes))
        {
            return Err("cached test image can observe harness startup or dispatch".into());
        }
        for (path, expected) in &debug_map_inputs {
            if debug_object_mtime(path)? != *expected {
                return Err("native debug object timestamp changed during the build; retry".into());
            }
        }
        (self.event)(Event::BeforeCachePublication);
        let mut pending_digests = prepared.pending_digests.clone();
        let mut published_executable = executable.clone();
        let mut published_import_library = import_library.clone();
        for (candidate, destination) in &prepared.pending {
            let _phase = crate::metrics::phase("cache_publish");
            let digest = if let Some(digest) = pending_digests.remove(candidate) {
                digest
            } else {
                fingerprint::file(candidate)?
            };
            install_cached(candidate, destination, &digest)?;
            if *candidate == executable {
                published_executable.clone_from(destination);
            }
            if *candidate == import_library {
                published_import_library.clone_from(destination);
            }
        }
        for (path, bytes) in &prepared.pending_closures {
            publish_cached(path, bytes)?;
        }
        let prepared_pdb = if let Some((src_pdb, dst_pdb)) = &standalone_pdb {
            let _phase = crate::metrics::phase("cache_publish");
            let pdb_bytes = std::fs::read(src_pdb)
                .map_err(|error| format!("missing linked PDB {}: {error}", src_pdb.display()))?;
            if !pdb_bytes.starts_with(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0") {
                return Err(format!("invalid PDB format: {}", src_pdb.display()));
            }
            let pdb_digest = fingerprint::bytes(&pdb_bytes);
            Some(StandalonePdb {
                destination: dst_pdb,
                bytes: pdb_bytes,
                digest: pdb_digest,
            })
        } else {
            None
        };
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
            prepared_pdb.as_ref(),
            cfg!(unix) && self.mode != super::BuildMode::Build && !newly_linked,
        )?;
        (self.event)(Event::OutputPublished);
        Ok(debug_map_inputs.into_iter().map(|(path, _)| path).collect())
    }
}

struct StandalonePdb<'a> {
    destination: &'a Path,
    bytes: Vec<u8>,
    digest: String,
}

struct SavedOutput {
    bytes: Vec<u8>,
    permissions: std::fs::Permissions,
}

pub(super) fn install_cached(
    candidate: &Path,
    destination: &Path,
    digest: &str,
) -> Result<(), String> {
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

fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => return Ok(None),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn read_optional_output(path: &Path) -> Result<Option<SavedOutput>, String> {
    let Some(bytes) = read_optional_bytes(path)? else {
        return Ok(None);
    };
    let permissions = std::fs::metadata(path)
        .map_err(|e| e.to_string())?
        .permissions();
    Ok(Some(SavedOutput { bytes, permissions }))
}

fn restore_optional_bytes(
    path: &Path,
    previous: Option<&[u8]>,
    publication: Publication,
) -> Result<(), String> {
    if let Some(bytes) = previous {
        publish_with_permissions(path, bytes, None, publication)
    } else {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

fn restore_optional_output(path: &Path, previous: Option<SavedOutput>) -> Result<(), String> {
    if let Some(saved) = previous {
        publish_with_permissions(
            path,
            &saved.bytes,
            Some(saved.permissions),
            Publication::Output,
        )
    } else {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

fn rollback_published(
    error: String,
    pdb: Option<(&Path, Option<&[u8]>)>,
    output: Option<(&Path, Option<SavedOutput>)>,
    import: Option<(&Path, Option<&[u8]>)>,
) -> String {
    let mut rollback_errors = Vec::new();
    if let Some((path, previous)) = pdb
        && let Err(err) = restore_optional_bytes(path, previous, Publication::Cache)
    {
        rollback_errors.push(format!("restoring the previous PDB: {err}"));
    }
    if let Some((path, previous)) = output
        && let Err(err) = restore_optional_output(path, previous)
    {
        rollback_errors.push(format!("restoring the previous output: {err}"));
    }
    if let Some((path, previous)) = import
        && let Err(err) = restore_optional_bytes(path, previous, Publication::Output)
    {
        rollback_errors.push(format!("restoring the previous import library: {err}"));
    }
    if rollback_errors.is_empty() {
        error
    } else {
        format!(
            "{error}; rollback also failed ({})",
            rollback_errors.join("; ")
        )
    }
}

fn publish_image(
    output: &Path,
    image: &Path,
    import: Option<&Path>,
    standalone_pdb: Option<&StandalonePdb<'_>>,
    allow_unchanged: bool,
) -> Result<(), String> {
    let _phase = crate::metrics::phase("final_image_publish");
    let bytes = std::fs::read(image).map_err(|e| e.to_string())?;
    let permissions = std::fs::metadata(image)
        .map_err(|e| e.to_string())?
        .permissions();
    // A validated test image may already be present. Keep its file identity
    // so warm runs can reuse the executable and the OS's launch preparation.
    if allow_unchanged
        && import.is_none()
        && standalone_pdb.is_none()
        && output
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions() == permissions)
        && std::fs::read(output).is_ok_and(|existing| existing == bytes)
    {
        crate::metrics::count("final_image_reused_outputs", 1);
        return Ok(());
    }
    crate::metrics::count("final_image_publications", 1);
    crate::metrics::count("final_image_files", 1);
    crate::metrics::count("final_image_bytes", bytes.len() as u64);
    let (previous_output, previous_pdb) = if let Some(pdb) = standalone_pdb {
        (
            read_optional_output(output)?,
            read_optional_bytes(pdb.destination)?,
        )
    } else {
        (None, None)
    };
    let destination = output.with_extension("lib");
    let previous = if let Some(import) = import {
        let previous = read_optional_bytes(&destination)?;
        let import = std::fs::read(import).map_err(|e| e.to_string())?;
        crate::metrics::count("final_image_files", 1);
        crate::metrics::count("final_image_bytes", import.len() as u64);
        publish(&destination, &import)?;
        previous
    } else {
        None
    };
    let import_rollback = import.map(|_| (destination.as_path(), previous.as_deref()));
    if let Err(error) =
        publish_with_permissions(output, &bytes, Some(permissions), Publication::Output)
    {
        return Err(rollback_published(error, None, None, import_rollback));
    }
    let Some(pdb) = standalone_pdb else {
        return Ok(());
    };
    // Publish standalone/slot PDBs only after the output binary succeeds so a
    // locked executable never leaves the prior image pointing at a newer PDB.
    if let Some(parent) = pdb.destination.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return Err(rollback_published(
            error.to_string(),
            None,
            Some((output, previous_output)),
            import_rollback,
        ));
    }
    if let Err(error) = publish_cached(pdb.destination, &pdb.bytes) {
        return Err(rollback_published(
            error,
            None,
            Some((output, previous_output)),
            import_rollback,
        ));
    }
    if let Err(error) = publish_cached(&integrity_path(pdb.destination), pdb.digest.as_bytes()) {
        return Err(rollback_published(
            error,
            Some((pdb.destination, previous_pdb.as_deref())),
            Some((output, previous_output)),
            import_rollback,
        ));
    }
    Ok(())
}

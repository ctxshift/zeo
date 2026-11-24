use super::super::{Publication, publish, publish_cached, publish_with_permissions};
use super::link::LinkedArtifacts;
use super::objects::{PreparedObjects, integrity_path, verified_digest};
use super::{Event, NativeArtifacts};
use crate::toolchain::Toolchain;
use crate::{fingerprint, toolchain::ToolchainContext};
use std::path::Path;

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
    ) -> Result<(), String> {
        let LinkedArtifacts {
            executable,
            import_library,
            captured_link_closure,
            standalone_pdb,
            newly_linked,
        } = linked;
        (self.event)(Event::BeforeFinalValidation);
        // Whenever any unit compiled in this build, revalidate reused object
        // closures alongside newly captured compile closures so reused and
        // freshly compiled units agree on one shared header snapshot.
        // Tool components and explicit external link inputs are rechecked for
        // every newly linked candidate below.
        if let Some(context) = context {
            let mut final_compile_closures = prepared.captured_compile_closures.clone();
            if prepared.compiled_any {
                final_compile_closures.extend(prepared.reused_compile_closures.iter().cloned());
            }
            if !final_compile_closures.is_empty()
                && toolchain
                    .validate_closures(context, &final_compile_closures)?
                    .into_iter()
                    .any(|identity| identity.is_none())
            {
                return Err("C compiler dependencies changed during the build; retry".into());
            }
            if (!final_compile_closures.is_empty()
                || captured_link_closure.is_some()
                || !prepared.pending.is_empty())
                && !toolchain.validate_context(context)
            {
                return Err("C toolchain inputs changed during the build; retry".into());
            }
            if captured_link_closure.as_ref().is_some_and(|closure| {
                Toolchain::closure_identity(context, closure)
                    .ok()
                    .flatten()
                    .is_none()
            }) {
                return Err("native link dependencies changed during the build; retry".into());
            }
        }
        if newly_linked {
            for (path, digest, locked) in &prepared.foreign_inputs {
                if !locked && !path.starts_with(self.root) && fingerprint::file(path)? != *digest {
                    return Err("native link inputs changed during the build; retry".into());
                }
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
        if let Some((src_pdb, dst_pdb)) = &standalone_pdb {
            let _phase = crate::metrics::phase("cache_publish");
            let pdb_bytes = std::fs::read(src_pdb)
                .map_err(|error| format!("missing linked PDB {}: {error}", src_pdb.display()))?;
            if !pdb_bytes.starts_with(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0") {
                return Err(format!("invalid PDB format: {}", src_pdb.display()));
            }
            let pdb_digest = fingerprint::bytes(&pdb_bytes);
            if let Some(parent) = dst_pdb.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            publish_cached(dst_pdb, &pdb_bytes)?;
            publish_cached(&integrity_path(dst_pdb), pdb_digest.as_bytes())?;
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

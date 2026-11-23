use super::objects::{PreparedObjects, load_closure, verified};
use super::{BuildParams, Event, NativeArtifacts};
use crate::identity;
use std::path::{Path, PathBuf};

pub(super) struct LinkedArtifacts {
    pub(super) executable: PathBuf,
    pub(super) import_library: PathBuf,
    pub(super) captured_link_closure: Option<crate::toolchain::DependencyClosure>,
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
        } = params;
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
            prepared.object_inputs.push((
                format!("{}", validated.path.display()),
                validated.digest.clone(),
            ));
            prepared
                .foreign_inputs
                .push((input, validated.digest.clone(), validated.is_locked()));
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
        );
        let link_inputs = link_identity.encoding();
        let base_link_key = link_identity.key();
        let link_closure_path = self
            .root
            .join("links")
            .join(format!("{base_link_key}.json"));
        let cached_link_closure = context
            .filter(|ctx| !archive && ctx.supports_link_cache(false))
            .and_then(|_| load_closure(&link_closure_path));
        let reusable_link = link_cache_supported
            && (archive
                || cached_link_closure
                    .as_ref()
                    .zip(context)
                    .is_some_and(|(closure, context)| {
                        crate::toolchain::Toolchain::closure_identity(context, closure)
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
        let mut newly_linked = false;
        let (executable, import_library) = if reusable_link
            && verified(&linked)
            && (!toolchain.separate_debug() || verified(&debug))
            && (!toolchain.import_library() || verified(&import_library))
        {
            drop(foreign_locks);
            self.report("link: reused; object/toolchain inputs and executable integrity match");
            crate::metrics::count("reused_links", 1);
            (linked.clone(), import_library)
        } else {
            newly_linked = true;
            if link_cache_supported && !archive && !reusable_link && verified(&linked) {
                self.report("link: implicit library dependencies changed or cache record invalid");
            }
            if !verified(&linked) {
                self.report("link: executable missing or failed integrity verification");
            }
            if toolchain.separate_debug() && !verified(&debug) {
                self.report("link: PDB missing or failed integrity verification");
            }
            let executable = if kind == crate::config::ArtifactKind::SharedLibrary {
                scratch.join(
                    output
                        .file_name()
                        .ok_or("shared library requires a file name")?,
                )
            } else {
                scratch.join(format!("program.{}", kind.extension()))
            };
            let captured = toolchain.link(&prepared.objects, &executable, &debug, context)?;
            drop(foreign_locks);
            if let (Some(context), Some(closure)) = (context, captured)
                && context.supports_link_cache(false)
                && crate::toolchain::Toolchain::closure_identity(context, &closure)?.is_some()
            {
                captured_link_closure = Some(closure);
            }
            let cache_link = link_cache_supported && (archive || captured_link_closure.is_some());
            if link_cache_supported && !cache_link {
                self.report(
                    "link: MSVC dependency capture incomplete; final-image cache unavailable",
                );
            } else if context.is_some() && !link_cache_supported {
                self.report(
                    "link: linker dependency capture unsupported for this driver; final-image cache unavailable",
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
            }
            if cache_link {
                prepared.pending_closures.push((
                    link_closure_path.clone(),
                    if archive {
                        link_inputs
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
            captured_link_closure,
            newly_linked,
        })
    }
}

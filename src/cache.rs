use crate::{
    c, check, fingerprint,
    project::{self, Project},
    toolchain::Toolchain,
};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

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
        for directory in ["checked", "generated", "objects", "links", "observed"] {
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
                inputs,
                crate::comptime::settings(),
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
        let payload = serde_json::to_string(&program).map_err(|e| e.to_string())?;
        let saved = Checked {
            digest: fingerprint::bytes(payload.as_bytes()),
            program: payload,
        };
        publish(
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
        let previous: std::collections::BTreeMap<String, String> = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let current: std::collections::BTreeMap<_, _> = inputs.iter().cloned().collect();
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
        publish(
            &path,
            &serde_json::to_vec(&current).map_err(|e| e.to_string())?,
        )
    }

    pub fn build(
        &self,
        units: &[c::Unit],
        output: &Path,
        profile: &crate::config::Profile,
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
        let toolchain = Toolchain::new(profile, units.iter().any(|unit| unit.floating))?;
        let debug_location = if profile.debug_info {
            self.root.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        let identity = toolchain.fingerprint()?;
        if identity.is_none() {
            self.report("toolchain: native reuse disabled; toolchain closure is not validated for this driver/environment");
        }
        let scratch = self.root.join(format!("work-{}", std::process::id()));
        std::fs::create_dir(&scratch).map_err(|e| e.to_string())?;
        let scratch = crate::Scratch(scratch);
        let mut objects = Vec::new();
        let mut pending = Vec::new();
        let mut object_inputs = Vec::new();
        for unit in units {
            let artifact = &unit.identity;
            let c_path = self
                .root
                .join("generated")
                .join(format!("{}.c", project::symbol(artifact)));
            if std::fs::read(&c_path).ok().as_deref() == Some(unit.code.as_bytes()) {
                self.report(format!(
                    "C {}: reused; regenerated contents match",
                    artifact
                ));
            } else {
                publish(&c_path, unit.code.as_bytes())?;
                self.report(format!(
                    "C {}: generated; checked output changed or artifact missing/invalid",
                    artifact
                ));
            }
            let key = fingerprint::bytes(
                &serde_json::to_vec(&(
                    &identity,
                    &unit.code,
                    &self.compiler,
                    profile,
                    &debug_location,
                    "C11-profile-v1",
                ))
                .map_err(|e| e.to_string())?,
            );
            self.observe(
                &format!("object {}", artifact),
                &[
                    ("generated C", fingerprint::bytes(unit.code.as_bytes())),
                    (
                        "toolchain",
                        identity.clone().unwrap_or_else(|| "unvalidated".into()),
                    ),
                    ("profile", profile_input.clone()),
                    ("debug directory", debug_location.clone()),
                    ("compiler", self.compiler.clone()),
                ],
            )?;
            let cached = self.root.join("objects").join(format!("{key}.obj"));
            let reused = identity.is_some() && verified(&cached);
            if unit.specialization {
                self.report(format!(
                    "specialization {artifact}: {}",
                    if reused { "reused" } else { "compiled" }
                ));
            }
            let object = if reused {
                self.report(format!(
                    "object {}: reused; C, toolchain inputs and integrity match",
                    artifact
                ));
                cached.clone()
            } else {
                let object = scratch.0.join(format!("{}.obj", project::symbol(artifact)));
                toolchain.compile(&c_path, &object)?;
                self.report(format!(
                    "object {}: compiled; C/toolchain inputs changed or object missing/invalid",
                    artifact
                ));
                pending.push((object.clone(), cached));
                object
            };
            object_inputs.push((key, fingerprint::file(&object)?));
            objects.push(object);
        }
        self.observe(
            "link",
            &[
                (
                    "objects",
                    serde_json::to_string(&object_inputs).map_err(|e| e.to_string())?,
                ),
                ("profile", profile_input),
                (
                    "toolchain",
                    identity.clone().unwrap_or_else(|| "unvalidated".into()),
                ),
                ("debug directory", debug_location.clone()),
            ],
        )?;
        let link_inputs = serde_json::to_vec(&(
            &identity,
            object_inputs,
            &self.compiler,
            profile,
            &debug_location,
            "link-v2",
        ))
        .map_err(|e| e.to_string())?;
        let link_key = fingerprint::bytes(&link_inputs);
        publish(
            &self.root.join("links").join(format!("{link_key}.json")),
            &link_inputs,
        )?;
        let linked = self.root.join("links").join(format!("{link_key}.exe"));
        let debug = linked.with_extension("pdb");
        let executable = if identity.is_some()
            && verified(&linked)
            && (!toolchain.separate_debug() || verified(&debug))
        {
            self.report("link: reused; object/toolchain inputs and executable integrity match");
            linked.clone()
        } else {
            if !verified(&linked) {
                self.report("link: executable missing or failed integrity verification");
            }
            if toolchain.separate_debug() && !verified(&debug) {
                self.report("link: PDB missing or failed integrity verification");
            }
            let executable = scratch
                .0
                .join(format!("program{}", std::env::consts::EXE_SUFFIX));
            toolchain.link(&objects, &executable, &debug)?;
            self.report(
                "link: linked; object/toolchain inputs changed or executable missing/invalid",
            );
            pending.push((executable.clone(), linked));
            if toolchain.separate_debug() {
                pending.push((executable.with_extension("pdb"), debug));
            }
            executable
        };
        // Tool files can change while a compiler runs. Do not publish candidates
        // from such a build under the pre-build toolchain fingerprint.
        if identity.is_some() && toolchain.fingerprint()? != identity {
            return Err("C toolchain inputs changed during the build; retry".into());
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
            )?;
            publish(
                &integrity_path(&destination),
                fingerprint::bytes(&bytes).as_bytes(),
            )?;
        }
        // Publish next to the requested output so the final rename stays on the
        // same filesystem, even when the cache lives on another volume.
        let output = std::path::absolute(output).map_err(|e| e.to_string())?;
        publish_with_permissions(
            &output,
            &std::fs::read(&executable).map_err(|e| e.to_string())?,
            Some(
                std::fs::metadata(executable)
                    .map_err(|e| e.to_string())?
                    .permissions(),
            ),
        )
    }
}

fn verified(path: &Path) -> bool {
    match (
        fingerprint::file(path),
        std::fs::read_to_string(integrity_path(path)),
    ) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => false,
    }
}

fn integrity_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".sha256");
    PathBuf::from(name)
}

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None)
}

fn publish_with_permissions(
    path: &Path,
    bytes: &[u8],
    permissions: Option<std::fs::Permissions>,
) -> Result<(), String> {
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
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

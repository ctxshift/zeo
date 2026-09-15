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
    compiler: String,
}

#[derive(Serialize, Deserialize)]
struct Checked {
    digest: String,
    program: String,
}

impl Cache {
    pub fn open(root: &Path, explain: bool) -> Result<Self, String> {
        let root = std::path::absolute(root).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|e| format!("build cache is busy: {e}"))?;
        for directory in ["checked", "generated", "objects", "links"] {
            std::fs::create_dir_all(root.join(directory)).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            root,
            _lock: lock,
            explain,
            compiler: fingerprint::file(&std::env::current_exe().map_err(|e| e.to_string())?)?,
        })
    }
    pub fn report(&self, message: impl AsRef<str>) {
        if self.explain {
            eprintln!("{}", message.as_ref());
        }
    }
    pub fn checked(&self, project: &Project) -> Result<check::Program, String> {
        let inputs: Vec<_> = project
            .sources
            .iter()
            .map(|s| (&s.logical, &s.module, &s.text))
            .collect();
        let key = fingerprint::bytes(
            &serde_json::to_vec(&(&self.compiler, inputs)).map_err(|e| e.to_string())?,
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

    pub fn build(&self, project: &Project, units: &[c::Unit], output: &Path) -> Result<(), String> {
        let toolchain = Toolchain::new()?;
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
            let source = &project.sources[unit.file];
            let c_path = self
                .root
                .join("generated")
                .join(format!("{}.c", project::symbol(&source.logical)));
            if std::fs::read(&c_path).ok().as_deref() == Some(unit.code.as_bytes()) {
                self.report(format!(
                    "C {}: reused; regenerated contents match",
                    source.logical
                ));
            } else {
                publish(&c_path, unit.code.as_bytes())?;
                self.report(format!(
                    "C {}: generated; checked output changed or artifact missing/invalid",
                    source.logical
                ));
            }
            let key = fingerprint::bytes(
                &serde_json::to_vec(&(&identity, &unit.code, &self.compiler, "C11-O0-separate-v1"))
                    .map_err(|e| e.to_string())?,
            );
            let cached = self.root.join("objects").join(format!("{key}.obj"));
            let object = if identity.is_some() && verified(&cached) {
                self.report(format!(
                    "object {}: reused; C, toolchain inputs and integrity match",
                    source.logical
                ));
                cached.clone()
            } else {
                let object = scratch.0.join(format!("{}.obj", unit.file));
                toolchain.compile(&c_path, &object)?;
                self.report(format!(
                    "object {}: compiled; C/toolchain inputs changed or object missing/invalid",
                    source.logical
                ));
                pending.push((object.clone(), cached));
                object
            };
            object_inputs.push((key, fingerprint::file(&object)?));
            objects.push(object);
        }
        let link_inputs =
            serde_json::to_vec(&(&identity, object_inputs, &self.compiler, "link-v1"))
                .map_err(|e| e.to_string())?;
        let link_key = fingerprint::bytes(&link_inputs);
        publish(
            &self.root.join("links").join(format!("{link_key}.json")),
            &link_inputs,
        )?;
        let linked = self.root.join("links").join(format!("{link_key}.exe"));
        let executable = if identity.is_some() && verified(&linked) {
            self.report("link: reused; object/toolchain inputs and executable integrity match");
            linked.clone()
        } else {
            let executable = scratch
                .0
                .join(format!("program{}", std::env::consts::EXE_SUFFIX));
            toolchain.link(&objects, &executable)?;
            self.report(
                "link: linked; object/toolchain inputs changed or executable missing/invalid",
            );
            pending.push((executable.clone(), linked));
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
                &destination.with_extension("sha256"),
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
        std::fs::read_to_string(path.with_extension("sha256")),
    ) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => false,
    }
}

fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None)
}

fn publish_with_permissions(
    path: &Path,
    bytes: &[u8],
    permissions: Option<std::fs::Permissions>,
) -> Result<(), String> {
    let parent = path.parent().ok_or("artifact needs a parent directory")?;
    let temporary = parent.join(format!(".chalk-publish-{}", std::process::id()));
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

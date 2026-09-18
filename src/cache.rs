use crate::{c, check, fingerprint, project::Project};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

mod native;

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
        native::build(
            native::Build {
                root: &self.root,
                units,
                output,
                profile,
                kind,
                link_inputs,
            },
            |message| self.report(message),
            |item, inputs| self.observe(item, inputs),
        )
    }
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

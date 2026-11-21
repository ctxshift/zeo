use crate::{c, check, fingerprint, identity, project, project::Project};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

mod native;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplainMode {
    Off,
    Stderr,
    Stdout,
}

pub struct Cache {
    pub root: PathBuf,
    _lock: File,
    explain: ExplainMode,
    compiler: String,
    summary: std::sync::Mutex<BuildSummary>,
}

#[derive(Default)]
struct BuildSummary {
    check: Option<&'static str>,
    c_reused: usize,
    c_generated: usize,
    objects_reused: usize,
    objects_compiled: usize,
    link: Option<&'static str>,
    link_reasons: Vec<String>,
    cold_link: bool,
}

impl BuildSummary {
    fn record(&mut self, message: &str) {
        if message.starts_with("check: reused;") {
            self.check = Some("reused");
        } else if message.starts_with("check: checked;") {
            self.check = Some("checked");
        } else if message.starts_with("C ") && message.contains(": reused;") {
            self.c_reused += 1;
        } else if message.starts_with("C ") && message.contains(": generated;") {
            self.c_generated += 1;
        } else if message.starts_with("object ") && message.contains(": reused;") {
            self.objects_reused += 1;
        } else if message.starts_with("object ") && message.contains(": compiled;") {
            self.objects_compiled += 1;
        } else if message.starts_with("link: reused;") {
            self.link = Some("reused");
        } else if message.starts_with("link: linked;") {
            self.link = Some("linked");
        } else if let Some(reason) = message.strip_prefix("link: ") {
            if message.contains("first observation or missing record") {
                self.cold_link = true;
            }
            if reason.starts_with("implicit library dependencies") {
                self.link_reasons.push("link dependencies changed".into());
            } else if let Some(reason) = reason.split(" changed").next()
                && reason.len() < 40
                && message.contains(" changed")
            {
                self.link_reasons.push(format!("{reason} changed"));
            } else if reason.starts_with("executable missing") {
                self.link_reasons
                    .push("cached image missing/invalid".into());
            } else if reason.starts_with("PDB missing") {
                self.link_reasons.push("PDB missing/invalid".into());
            }
        }
    }
}

const CHECKED_SCHEMA: &str = "zeo-checked-artifact-v1";
const SOURCE_MANIFEST_SCHEMA: &str = "zeo-source-manifest-v2";
const SEMANTIC_STATE_SCHEMA: &str = "zeo-semantic-state-v4";
const CODEGEN_SCHEMA: &str = "zeo-codegen-unit-v1";
const WASM_COMPONENT_SCHEMA: &str = "zeo-wasm-component-v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedCodegen {
    pub(crate) input: String,
    pub(crate) digest: String,
    pub(crate) frames: Vec<usize>,
    pub(crate) threads: bool,
    pub(crate) floating: bool,
    #[serde(default)]
    pub(crate) net: bool,
    #[serde(default)]
    pub(crate) dl: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checked {
    schema: String,
    digest: String,
    program: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceManifest {
    schema: String,
    digest: String,
    payload: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceManifestPayload {
    request: String,
    checked_key: String,
    checked_digest: String,
    project: project::Snapshot,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedSemanticState {
    schema: String,
    digest: String,
    state: String,
}

pub(crate) struct PreparedProject {
    pub project: Project,
    manifest_path: PathBuf,
    request: String,
    cached: Option<(String, String)>,
    allow_checked_lookup: bool,
    parsed: bool,
    semantic_state: Option<check::SemanticState>,
}

impl PreparedProject {
    pub(crate) fn select_test(&mut self, name: &str) -> Result<(), crate::diagnostics::Failure> {
        if !self.parsed {
            self.project.parse_cached()?;
            self.parsed = true;
        }
        self.semantic_state = None;
        self.project.select_test(name)
    }

    pub(crate) fn select_test_harness(
        &mut self,
        names: &[String],
    ) -> Result<(), crate::diagnostics::Failure> {
        if !self.parsed {
            self.project.parse_cached()?;
            self.parsed = true;
        }
        self.semantic_state = None;
        self.project.select_test_harness(names)
    }
}

impl Cache {
    /// Opens or creates the on-disk build cache at `root` under an exclusive file lock.
    ///
    /// # Errors
    /// Returns an error if the directory cannot be created, locked, or initialized.
    pub fn open(root: &Path, explain: ExplainMode) -> Result<Self, String> {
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
            "semantic-state",
            "source-manifests",
            "generated",
            "codegen",
            "objects",
            "links",
            "observed",
            "object-closures",
            "link-closures",
            "wasm-components",
            "cpp-import",
            "cpp-objects",
            "cpp-source-objects",
        ] {
            std::fs::create_dir_all(root.join(directory)).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            root,
            _lock: lock,
            explain,
            summary: std::sync::Mutex::new(BuildSummary::default()),
            compiler: fingerprint::file(&std::env::current_exe().map_err(|e| e.to_string())?)?,
        })
    }
    pub fn report(&self, message: impl AsRef<str>) {
        if self.explain == ExplainMode::Off {
            return;
        }
        self.summary
            .lock()
            .expect("build summary lock poisoned")
            .record(message.as_ref());
        match self.explain {
            ExplainMode::Stdout => println!("{}", message.as_ref()),
            ExplainMode::Stderr => eprintln!("{}", message.as_ref()),
            ExplainMode::Off => {}
        }
    }

    pub fn explain_summary(&self, output: &Path) {
        if self.explain == ExplainMode::Off {
            return;
        }
        let summary = self.summary.lock().expect("build summary lock poisoned");
        let link = match summary.link {
            Some("linked") if summary.cold_link => "linked (cold cache)".to_owned(),
            Some("linked") => {
                let reason = [
                    "profile changed",
                    "objects changed",
                    "toolchain changed",
                    "link dependencies changed",
                    "cached image missing/invalid",
                    "PDB missing/invalid",
                ]
                .into_iter()
                .find(|reason| summary.link_reasons.iter().any(|item| item == reason))
                .unwrap_or("inputs changed");
                format!("linked ({reason})")
            }
            Some(status) => status.to_owned(),
            None => "none".into(),
        };
        let line = format!(
            "summary: check {}; C {} reused, {} generated; objects {} reused, {} compiled; link {}",
            summary.check.unwrap_or("none"),
            summary.c_reused,
            summary.c_generated,
            summary.objects_reused,
            summary.objects_compiled,
            link
        );
        drop(summary);
        self.report(line);
        self.report(format!(
            "artifacts: output {}; cache {}",
            output.display(),
            self.root.display()
        ));
    }

    pub fn reset_summary(&self) {
        if self.explain != ExplainMode::Off {
            *self.summary.lock().expect("build summary lock poisoned") = BuildSummary::default();
        }
    }

    pub(crate) fn compiler_id(&self) -> &str {
        &self.compiler
    }

    pub(crate) fn cached_component(&self, key: &str) -> Option<Vec<u8>> {
        let bytes = std::fs::read(self.root.join("wasm-components").join(key)).ok()?;
        let (schema, digest, payload) = decode_envelope(&bytes)?;
        (schema == WASM_COMPONENT_SCHEMA
            && fingerprint::bytes(payload) == digest
            && payload.starts_with(b"\0asm\x0d\0\x01\0"))
        .then(|| payload.to_vec())
    }

    pub(crate) fn record_component(&self, key: &str, bytes: &[u8]) -> Result<(), String> {
        publish_cached(
            &self.root.join("wasm-components").join(key),
            &encode_envelope(WASM_COMPONENT_SCHEMA, bytes),
        )
    }

    fn codegen_path(&self, identity: &str) -> PathBuf {
        self.root
            .join("codegen")
            .join(format!("{}.json", project::symbol(identity)))
    }

    pub(crate) fn cached_codegen(&self, identity: &str) -> Option<CachedCodegen> {
        let bytes = std::fs::read(self.codegen_path(identity)).ok()?;
        let (schema, digest, payload) = decode_envelope(&bytes)?;
        if schema != CODEGEN_SCHEMA || fingerprint::bytes(payload) != digest {
            return None;
        }
        serde_json::from_slice(payload).ok()
    }

    pub(crate) fn record_codegen(
        &self,
        identity: &str,
        entry: &CachedCodegen,
    ) -> Result<(), String> {
        let payload = serde_json::to_vec(entry).map_err(|e| e.to_string())?;
        publish_cached(
            &self.codegen_path(identity),
            &encode_envelope(CODEGEN_SCHEMA, &payload),
        )
    }
    pub fn checked(
        &self,
        prepared: &mut PreparedProject,
    ) -> Result<check::Program, crate::diagnostics::Failure> {
        let project = &prepared.project;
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
        let key = identity::checked_semantic(&self.compiler, project);
        let expected = prepared
            .cached
            .as_ref()
            .filter(|(cached_key, _)| cached_key == &key)
            .map(|(_, digest)| digest.as_str());
        if prepared.allow_checked_lookup
            && let Some((program, digest)) = self.load_checked(&key, expected)
        {
            self.report("check: reused; source membership, contents and compiler identity match");
            Self::publish_source_manifest(prepared, &key, &digest)?;
            return Ok(program);
        }
        if !prepared.parsed {
            prepared.project.parse_cached()?;
            prepared.parsed = true;
        }
        let project = &prepared.project;
        let (program, semantic_state) =
            check::check_incremental(project, prepared.semantic_state.take())?;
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
        let digest = fingerprint::bytes(payload.as_bytes());
        let path = self.root.join("checked").join(format!("{key}.json"));
        publish_cached(&path, &encode_envelope(CHECKED_SCHEMA, payload.as_bytes()))?;
        self.publish_semantic_state(&prepared.request, &semantic_state)?;
        Self::publish_source_manifest(prepared, &key, &digest)?;
        self.report("check: checked; source/compiler fingerprint changed or checked artifact missing/invalid");
        Ok(program)
    }

    pub(crate) fn project(
        &self,
        input: project::Input<'_>,
        settings: crate::comptime::config::Settings,
        kind: crate::config::ArtifactKind,
        test_entry: Option<&str>,
        test_harness: &[String],
    ) -> Result<PreparedProject, crate::diagnostics::Failure> {
        let input_identity = Project::input_identity(input)?;
        let request = identity::source_request(
            &self.compiler,
            &input_identity,
            &settings,
            kind,
            test_entry,
            test_harness,
        );
        let manifest_path = self
            .root
            .join("source-manifests")
            .join(format!("{request}.json"));
        let saved_manifest = Self::load_source_manifest(&manifest_path, &request);
        if let Some(payload) = saved_manifest
            && let Some(mut project) =
                Project::restore(&payload.project, input, settings.clone(), kind)
        {
            project.test_entry = test_entry.map(str::to_owned);
            project.test_harness = test_harness.to_vec();
            if identity::checked_semantic(&self.compiler, &project) == payload.checked_key {
                self.report("load: reused checked source manifest; source graph contents match");
                crate::metrics::count("source_manifest_hits", 1);
                return Ok(PreparedProject {
                    project,
                    manifest_path,
                    request,
                    cached: Some((payload.checked_key, payload.checked_digest)),
                    allow_checked_lookup: true,
                    parsed: false,
                    semantic_state: None,
                });
            }
        }
        self.report("load: source manifest missing, invalid, or source graph changed");
        crate::metrics::count("source_manifest_misses", 1);
        let mut project = Project::load_input(input, Some(&self.root.join("cpp-import")))?;
        if !matches!(input, crate::project::Input::Source(_)) {
            // Restored target sources carry the same absolute spelling in generated diagnostics.
            for source in &mut project.sources {
                source.path =
                    std::path::absolute(&source.path).map_err(|error| error.to_string())?;
            }
        }
        project.settings = settings;
        project.kind = kind;
        let semantic_state = self.load_semantic_state(&request);
        Ok(PreparedProject {
            project,
            manifest_path,
            request,
            cached: None,
            allow_checked_lookup: false,
            parsed: true,
            semantic_state,
        })
    }

    fn load_checked(&self, key: &str, expected: Option<&str>) -> Option<(check::Program, String)> {
        let path = self.root.join("checked").join(format!("{key}.json"));
        let bytes = std::fs::read(path).ok()?;
        if let Some((schema, digest, payload)) = decode_envelope(&bytes) {
            if schema != CHECKED_SCHEMA
                || fingerprint::bytes(payload) != digest
                || expected.is_some_and(|expected| expected != digest)
            {
                return None;
            }
            return serde_json::from_slice(payload)
                .ok()
                .map(|program| (program, digest.into()));
        }
        // Older artifacts used a JSON string wrapper. Keep accepting that
        // escaped-payload format so an unchanged checked program remains reusable.
        let saved: Checked = serde_json::from_slice(&bytes).ok()?;
        if saved.schema != CHECKED_SCHEMA
            || fingerprint::bytes(saved.program.as_bytes()) != saved.digest
            || expected.is_some_and(|expected| expected != saved.digest)
        {
            return None;
        }
        serde_json::from_str(&saved.program)
            .ok()
            .map(|program| (program, saved.digest))
    }

    fn load_semantic_state(&self, request: &str) -> Option<check::SemanticState> {
        let path = self
            .root
            .join("semantic-state")
            .join(format!("{request}.json"));
        let bytes = std::fs::read(path).ok()?;
        if let Some((schema, digest, payload)) = decode_envelope(&bytes) {
            if schema != SEMANTIC_STATE_SCHEMA || fingerprint::bytes(payload) != digest {
                crate::metrics::count("semantic_snapshot_integrity_misses", 1);
                return None;
            }
            return if let Ok(state) = serde_json::from_slice(payload) {
                crate::metrics::count("semantic_snapshots_loaded", 1);
                Some(state)
            } else {
                crate::metrics::count("semantic_snapshot_decode_misses", 1);
                None
            };
        }
        let saved: SavedSemanticState = if let Ok(saved) = serde_json::from_slice(&bytes) {
            saved
        } else {
            crate::metrics::count("semantic_snapshot_decode_misses", 1);
            return None;
        };
        if saved.schema != SEMANTIC_STATE_SCHEMA
            || fingerprint::bytes(saved.state.as_bytes()) != saved.digest
        {
            crate::metrics::count("semantic_snapshot_integrity_misses", 1);
            return None;
        }
        if let Ok(state) = serde_json::from_str(&saved.state) {
            crate::metrics::count("semantic_snapshots_loaded", 1);
            Some(state)
        } else {
            crate::metrics::count("semantic_snapshot_decode_misses", 1);
            None
        }
    }

    fn publish_semantic_state(
        &self,
        request: &str,
        state: &check::SemanticState,
    ) -> Result<(), String> {
        let payload = serde_json::to_string(state).map_err(|e| e.to_string())?;
        publish_cached(
            &self
                .root
                .join("semantic-state")
                .join(format!("{request}.json")),
            &encode_envelope(SEMANTIC_STATE_SCHEMA, payload.as_bytes()),
        )
    }

    fn load_source_manifest(path: &Path, request: &str) -> Option<SourceManifestPayload> {
        let Ok(bytes) = std::fs::read(path) else {
            return None;
        };
        let Ok(saved) = serde_json::from_slice::<SourceManifest>(&bytes) else {
            return None;
        };
        if saved.schema != SOURCE_MANIFEST_SCHEMA
            || fingerprint::bytes(saved.payload.as_bytes()) != saved.digest
        {
            return None;
        }
        let Ok(payload) = serde_json::from_str::<SourceManifestPayload>(&saved.payload) else {
            return None;
        };
        (payload.request == request).then_some(payload)
    }

    fn publish_source_manifest(
        prepared: &PreparedProject,
        checked_key: &str,
        checked_digest: &str,
    ) -> Result<(), String> {
        let payload = serde_json::to_string(&SourceManifestPayload {
            request: prepared.request.clone(),
            checked_key: checked_key.into(),
            checked_digest: checked_digest.into(),
            project: prepared.project.snapshot()?,
        })
        .map_err(|e| e.to_string())?;
        let saved = SourceManifest {
            schema: SOURCE_MANIFEST_SCHEMA.into(),
            digest: fingerprint::bytes(payload.as_bytes()),
            payload,
        };
        publish_cached(
            &prepared.manifest_path,
            &serde_json::to_vec(&saved).map_err(|e| e.to_string())?,
        )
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
                Err(_) => std::collections::BTreeMap::default(),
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

    #[expect(
        clippy::too_many_arguments,
        reason = "forwards native build arguments into internal builder struct"
    )]
    pub fn build(
        &self,
        units: &[c::Unit],
        output: &Path,
        profile: &crate::config::Profile,
        kind: crate::config::ArtifactKind,
        link_inputs: &[PathBuf],
        cpp_linker: bool,
        regenerate: &dyn Fn(&str) -> Result<String, String>,
    ) -> Result<(), String> {
        native::build(
            &native::Build {
                root: &self.root,
                units,
                output,
                profile,
                kind,
                link_inputs,
                cpp_linker,
            },
            |message| self.report(message),
            |item, inputs| self.observe(item, inputs),
            regenerate,
        )
    }
}

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None, Publication::Output)
}

const CACHE_ENVELOPE: &[u8] = b"zeo-cache-envelope-v1\n";

pub(crate) fn encode_envelope(schema: &str, payload: &[u8]) -> Vec<u8> {
    let digest = fingerprint::bytes(payload);
    let mut encoded =
        Vec::with_capacity(CACHE_ENVELOPE.len() + schema.len() + digest.len() + payload.len() + 2);
    encoded.extend_from_slice(CACHE_ENVELOPE);
    encoded.extend_from_slice(schema.as_bytes());
    encoded.push(b'\n');
    encoded.extend_from_slice(digest.as_bytes());
    encoded.push(b'\n');
    encoded.extend_from_slice(payload);
    encoded
}

pub(crate) fn decode_envelope(bytes: &[u8]) -> Option<(&str, &str, &[u8])> {
    let rest = bytes.strip_prefix(CACHE_ENVELOPE)?;
    let schema_end = rest.iter().position(|byte| *byte == b'\n')?;
    let schema = std::str::from_utf8(&rest[..schema_end]).ok()?;
    let rest = &rest[schema_end + 1..];
    let digest_end = rest.iter().position(|byte| *byte == b'\n')?;
    let digest = std::str::from_utf8(&rest[..digest_end]).ok()?;
    Some((schema, digest, &rest[digest_end + 1..]))
}

#[derive(Clone, Copy)]
enum Publication {
    Cache,
    Output,
}

pub(crate) fn publish_cached(path: &Path, bytes: &[u8]) -> Result<(), String> {
    publish_with_permissions(path, bytes, None, Publication::Cache)
}

fn publish_with_permissions(
    path: &Path,
    bytes: &[u8],
    permissions: Option<std::fs::Permissions>,
    publication: Publication,
) -> Result<(), String> {
    use std::io::Write as _;
    static NEXT_PUBLISH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let _phase =
        matches!(publication, Publication::Cache).then(|| crate::metrics::phase("cache_publish"));
    let parent = path.parent().ok_or("artifact needs a parent directory")?;
    let temporary = parent.join(format!(
        ".zeo-publish-{}-{}",
        std::process::id(),
        NEXT_PUBLISH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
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

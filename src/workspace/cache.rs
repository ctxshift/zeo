use crate::{c, check, codec, fingerprint, identity, project, project::Project};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[doc(hidden)]
pub mod inspect;
mod native;

const DEFAULT_CACHE_MAX_BYTES: u64 = 512 * 1024 * 1024;
const DEFAULT_CACHE_MAX_ENTRIES: usize = 16_384;
const FRONTEND_CACHE_DIRS: [&str; 7] = [
    "parsed",
    "checked",
    "checked-units",
    "semantic-state",
    "semantic-units",
    "source-manifests",
    "cpp-import",
];
const MANAGED_CACHE_DIRS: [&str; 17] = [
    "parsed",
    "checked",
    "checked-units",
    "semantic-state",
    "semantic-units",
    "source-manifests",
    "codegen",
    "generated",
    "objects",
    "links",
    "native-probes",
    "object-closures",
    "link-closures",
    "wasm-components",
    "cpp-import",
    "cpp-objects",
    "cpp-source-objects",
];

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
    summary: Mutex<BuildSummary>,
    pinned: Arc<Mutex<HashSet<PathBuf>>>,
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

const LEGACY_CHECKED_SCHEMA: &str = "zeo-checked-artifact-v4";
const CHECKED_INDEX_SCHEMA: &str = "zeo-checked-index-v3";
const CHECKED_UNIT_SCHEMA: &str = "zeo-checked-unit-v3";
const SOURCE_MANIFEST_SCHEMA: &str = "zeo-source-manifest-v6";
const SEMANTIC_MANIFEST_SCHEMA: &str = "zeo-semantic-manifest-v6";
const SEMANTIC_UNIT_SCHEMA: &str = "zeo-semantic-unit-v3";
const CODEGEN_SCHEMA: &str = "zeo-codegen-unit-v3";
const WASM_COMPONENT_SCHEMA: &str = "zeo-wasm-component-v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedCodegen {
    pub(crate) input: String,
    pub(crate) digest: String,
    pub(crate) frames: Vec<String>,
    #[serde(default)]
    pub(crate) inlined: Vec<String>,
    #[serde(default)]
    pub(crate) referenced_fns: Vec<String>,
    #[serde(default)]
    pub(crate) referenced_statics: Vec<String>,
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
struct CheckedIndex {
    statics: Vec<crate::statics::Static>,
    types: crate::aggregate::Types,
    main: Option<usize>,
    test_cases: Vec<usize>,
    units: Vec<String>,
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
struct SemanticManifest {
    contract: check::ContractFingerprint,
    generic_validation_fingerprint: String,
    generic_validation_digest: String,
    generic_bindings: Vec<((usize, usize), check::DispatchBinding)>,
    statics: Vec<crate::statics::Static>,
    types: crate::aggregate::Types,
    main: Option<usize>,
    test_cases: Vec<usize>,
    edge_digest: String,
    units: Vec<check::UnitState>,
    shards: Vec<String>,
}

pub(crate) struct PreparedProject {
    pub project: Project,
    manifest_path: PathBuf,
    parse_cache: project::ParseCache,
    request: String,
    cached: Option<(String, String)>,
    allow_checked_lookup: bool,
    parsed: bool,
    semantic_state: Option<check::SemanticState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildMode {
    Build,
    Test,
    /// Validate a previously built harness without checking, compiling, or linking it again.
    CachedOnly,
}

impl PreparedProject {
    fn parse_for_tests(&mut self) -> Result<(), crate::diagnostics::Failure> {
        if !self.parsed {
            self.project.parse_cached(Some(&self.parse_cache))?;
            self.parsed = true;
        }
        Ok(())
    }

    pub(crate) fn project_for_test_selection(
        &self,
        input: project::Input<'_>,
        names: &[&str],
    ) -> Result<Project, crate::diagnostics::Failure> {
        // A cached source snapshot restores membership for checked IR reuse.
        // Load the exact selection normally so inferred imports are present.
        let mut project = Project::load_input(
            input,
            self.project.settings.clone(),
            None,
            Some(&self.parse_cache),
        )?;
        project.kind = self.project.kind;
        if let [name] = names {
            project.select_test(name)?;
        } else {
            project.select_test_harness(
                &names
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<Vec<_>>(),
            )?;
        }
        Ok(project)
    }

    pub(crate) fn select_test(&mut self, name: &str) -> Result<(), crate::diagnostics::Failure> {
        self.parse_for_tests()?;
        self.semantic_state = None;
        self.project.select_test(name)
    }

    pub(crate) fn select_test_harness(
        &mut self,
        names: &[String],
    ) -> Result<(), crate::diagnostics::Failure> {
        self.parse_for_tests()?;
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
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        // Mach-O debug maps must refer to shared objects even after a
        // checkout used to reach a relative cache path has been moved.
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("lock"))
            .map_err(|e| e.to_string())?;
        lock.lock()
            .map_err(|e| format!("cannot lock build cache: {e}"))?;
        for directory in MANAGED_CACHE_DIRS {
            std::fs::create_dir_all(root.join(directory)).map_err(|e| e.to_string())?;
        }
        std::fs::create_dir_all(root.join("observed")).map_err(|e| e.to_string())?;
        Ok(Self {
            root,
            _lock: lock,
            explain,
            summary: Mutex::new(BuildSummary::default()),
            compiler: fingerprint::file(&std::env::current_exe().map_err(|e| e.to_string())?)?,
            pinned: Arc::new(Mutex::new(HashSet::new())),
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

    fn pin(&self, path: &Path) {
        if let Ok(mut guard) = self.pinned.lock() {
            guard.insert(path.to_path_buf());
        }
    }

    pub(crate) fn start_build(&self) {
        self.pinned
            .lock()
            .expect("build cache lock poisoned")
            .clear();
    }

    pub(crate) fn prune_codegen(&self) {
        self.prune_dirs(&["codegen"]);
    }

    pub(crate) fn prune(&self) {
        self.prune_dirs(&MANAGED_CACHE_DIRS);
    }

    fn prune_dirs(&self, dirs: &[&str]) {
        let max_bytes = std::env::var("ZEO_CACHE_MAX_BYTES")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(DEFAULT_CACHE_MAX_BYTES);
        let max_entries = std::env::var("ZEO_CACHE_MAX_ENTRIES")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(DEFAULT_CACHE_MAX_ENTRIES);

        let mut entries = Vec::new();
        for directory in dirs {
            collect_prunable_files(&self.root.join(directory), &mut entries);
        }
        let mut total_bytes: u64 = entries.iter().map(|entry| entry.len).sum();
        let mut total_entries = entries.len();
        if total_bytes <= max_bytes && total_entries <= max_entries {
            return;
        }
        let pinned = self
            .pinned
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        entries.retain(|entry| !pinned.contains(&entry.path));
        entries.sort_by(|left, right| {
            left.modified
                .cmp(&right.modified)
                .then_with(|| left.path.cmp(&right.path))
        });
        let mut evicted = 0u64;
        for entry in entries {
            if total_bytes <= max_bytes && total_entries <= max_entries {
                break;
            }
            if std::fs::remove_file(&entry.path).is_ok() {
                total_bytes = total_bytes.saturating_sub(entry.len);
                total_entries = total_entries.saturating_sub(1);
                evicted += 1;
            }
        }
        if evicted > 0 {
            crate::metrics::count("cache_entries_evicted", evicted);
        }
    }

    pub(crate) fn cached_component(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.root.join("wasm-components").join(key);
        let bytes = std::fs::read(&path).ok()?;
        let (schema, digest, payload) = decode_envelope(&bytes)?;
        if schema == WASM_COMPONENT_SCHEMA
            && fingerprint::bytes(payload) == digest
            && payload.starts_with(b"\0asm\x0d\0\x01\0")
        {
            self.pin(&path);
            Some(payload.to_vec())
        } else {
            None
        }
    }

    pub(crate) fn record_component(&self, key: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.root.join("wasm-components").join(key);
        publish_cached(&path, &encode_envelope(WASM_COMPONENT_SCHEMA, bytes))?;
        self.pin(&path);
        self.prune_dirs(&["wasm-components"]);
        Ok(())
    }

    fn codegen_path(&self, identity: &str) -> PathBuf {
        self.root
            .join("codegen")
            .join(format!("{}.bin", project::symbol(identity)))
    }

    pub(crate) fn cached_codegen(&self, identity: &str) -> Option<CachedCodegen> {
        let path = self.codegen_path(identity);
        let bytes = std::fs::read(&path).ok()?;
        let Some((schema, digest, payload)) = decode_envelope(&bytes) else {
            let _ = std::fs::remove_file(&path);
            return None;
        };
        if schema != CODEGEN_SCHEMA || fingerprint::bytes(payload) != digest {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        if let Ok(entry) = codec::from_slice(payload) {
            self.pin(&path);
            Some(entry)
        } else {
            let _ = std::fs::remove_file(&path);
            None
        }
    }

    pub(crate) fn record_codegen(
        &self,
        identity: &str,
        entry: &CachedCodegen,
    ) -> Result<(), String> {
        let path = self.codegen_path(identity);
        let payload = codec::to_vec(entry).map_err(String::from)?;
        publish_cached(&path, &encode_envelope(CODEGEN_SCHEMA, &payload))?;
        self.pin(&path);
        Ok(())
    }
    pub fn checked(
        &self,
        prepared: &mut PreparedProject,
        mode: BuildMode,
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
            self.publish_source_manifest(prepared, &key, &digest)?;
            return Ok(program);
        }
        if mode == BuildMode::CachedOnly {
            return Err("cached test harness requires checking".into());
        }
        if !prepared.parsed {
            prepared.project.parse_cached(Some(&prepared.parse_cache))?;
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
        let checked_units_dir = self.root.join("checked-units");
        let unit_digests = program
            .functions
            .iter()
            .map(|function| self.store_shard(&checked_units_dir, CHECKED_UNIT_SCHEMA, function))
            .collect::<Result<Vec<_>, _>>()?;
        let index = CheckedIndex {
            statics: program.statics.clone(),
            types: program.types.clone(),
            main: program.main,
            test_cases: program.test_cases.clone(),
            units: unit_digests,
        };
        let payload = codec::to_vec(&index).map_err(String::from)?;
        let digest = fingerprint::bytes(&payload);
        let path = self.root.join("checked").join(format!("{key}.bin"));
        publish_cached(&path, &encode_envelope(CHECKED_INDEX_SCHEMA, &payload))?;
        self.pin(&path);
        self.publish_semantic_state(&prepared.request, &semantic_state)?;
        self.publish_source_manifest(prepared, &key, &digest)?;
        self.prune_dirs(&FRONTEND_CACHE_DIRS);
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
        mode: BuildMode,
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
        let saved_manifest = self.load_source_manifest(&manifest_path, &request);
        let parse_cache = project::ParseCache {
            root: self.root.join("parsed"),
            compiler: self.compiler.clone(),
            pinned: Some(Arc::clone(&self.pinned)),
        };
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
                    parse_cache,
                    request,
                    cached: Some((payload.checked_key, payload.checked_digest)),
                    allow_checked_lookup: true,
                    parsed: false,
                    semantic_state: None,
                });
            }
        }
        if mode == BuildMode::CachedOnly {
            return Err("cached test harness source snapshot is unavailable".into());
        }
        self.report("load: source manifest missing, invalid, or source graph changed");
        crate::metrics::count("source_manifest_misses", 1);
        let mut project = Project::load_input(
            input,
            settings,
            Some(&self.root.join("cpp-import")),
            Some(&parse_cache),
        )?;
        if !matches!(input, crate::project::Input::Source(_)) {
            // Restored target sources carry the same absolute spelling in generated diagnostics.
            for source in &mut project.sources {
                source.path =
                    std::path::absolute(&source.path).map_err(|error| error.to_string())?;
            }
        }
        project.kind = kind;
        let semantic_state = self.load_semantic_state(&request);
        Ok(PreparedProject {
            project,
            manifest_path,
            parse_cache,
            request,
            cached: None,
            allow_checked_lookup: false,
            parsed: true,
            semantic_state,
        })
    }

    fn store_shard<T: Serialize>(
        &self,
        dir: &Path,
        schema: &str,
        value: &T,
    ) -> Result<String, String> {
        let digest = store_unit_shard(dir, schema, value)?;
        self.pin(&dir.join(format!("{digest}.bin")));
        Ok(digest)
    }

    fn load_shard<T: serde::de::DeserializeOwned>(
        &self,
        dir: &Path,
        schema: &str,
        expected_digest: &str,
    ) -> Option<T> {
        let unit = load_unit_shard(dir, schema, expected_digest)?;
        self.pin(&dir.join(format!("{expected_digest}.bin")));
        Some(unit)
    }

    fn load_checked(&self, key: &str, expected: Option<&str>) -> Option<(check::Program, String)> {
        let bin_path = self.root.join("checked").join(format!("{key}.bin"));
        if let Ok(bytes) = std::fs::read(&bin_path)
            && let Some((schema, digest, payload)) = decode_envelope(&bytes)
            && schema == CHECKED_INDEX_SCHEMA
            && fingerprint::bytes(payload) == digest
            && expected.is_none_or(|expected| expected == digest)
            && let Ok(index) = codec::from_slice::<CheckedIndex>(payload)
        {
            let units_dir = self.root.join("checked-units");
            let functions = index
                .units
                .iter()
                .map(|unit_digest| {
                    self.load_shard::<check::Function>(&units_dir, CHECKED_UNIT_SCHEMA, unit_digest)
                })
                .collect::<Option<Vec<_>>>()?;
            self.pin(&bin_path);
            return Some((
                check::Program {
                    statics: index.statics,
                    types: index.types,
                    functions,
                    main: index.main,
                    test_cases: index.test_cases,
                    dispatch_bindings: HashMap::new(),
                },
                digest.into(),
            ));
        }
        let legacy_path = self.root.join("checked").join(format!("{key}.json"));
        let bytes = std::fs::read(&legacy_path).ok()?;
        if let Some((schema, digest, payload)) = decode_envelope(&bytes) {
            if schema != LEGACY_CHECKED_SCHEMA
                || fingerprint::bytes(payload) != digest
                || expected.is_some_and(|expected| expected != digest)
            {
                return None;
            }
            return serde_json::from_slice(payload).ok().map(|program| {
                self.pin(&legacy_path);
                (program, digest.into())
            });
        }
        // Older artifacts used a JSON string wrapper. Keep accepting that
        // escaped-payload format so an unchanged checked program remains reusable.
        let saved: Checked = serde_json::from_slice(&bytes).ok()?;
        if saved.schema != LEGACY_CHECKED_SCHEMA
            || fingerprint::bytes(saved.program.as_bytes()) != saved.digest
            || expected.is_some_and(|expected| expected != saved.digest)
        {
            return None;
        }
        serde_json::from_str(&saved.program).ok().map(|program| {
            self.pin(&legacy_path);
            (program, saved.digest)
        })
    }

    fn load_semantic_state(&self, request: &str) -> Option<check::SemanticState> {
        let path = self
            .root
            .join("semantic-state")
            .join(format!("{request}.bin"));
        let bytes = std::fs::read(&path).ok()?;
        let Some((schema, digest, payload)) = decode_envelope(&bytes) else {
            crate::metrics::count("semantic_snapshot_integrity_misses", 1);
            return None;
        };
        if schema != SEMANTIC_MANIFEST_SCHEMA || fingerprint::bytes(payload) != digest {
            crate::metrics::count("semantic_snapshot_integrity_misses", 1);
            return None;
        }
        let Ok(manifest) = codec::from_slice::<SemanticManifest>(payload) else {
            crate::metrics::count("semantic_snapshot_decode_misses", 1);
            return None;
        };
        if manifest.units.len() != manifest.shards.len() {
            crate::metrics::count("semantic_snapshot_integrity_misses", 1);
            return None;
        }
        let units_dir = self.root.join("semantic-units");
        let Some(functions) = manifest
            .shards
            .iter()
            .map(|shard| {
                self.load_shard::<check::Function>(&units_dir, SEMANTIC_UNIT_SCHEMA, shard)
            })
            .collect::<Option<Vec<_>>>()
        else {
            crate::metrics::count("semantic_snapshot_integrity_misses", 1);
            return None;
        };
        self.pin(&path);
        crate::metrics::count("semantic_snapshots_loaded", 1);
        Some(check::SemanticState {
            contract: manifest.contract,
            generic_validation_fingerprint: manifest.generic_validation_fingerprint,
            generic_validation_digest: manifest.generic_validation_digest,
            generic_bindings: manifest.generic_bindings,
            raw_program: check::Program {
                statics: manifest.statics,
                types: manifest.types,
                functions,
                main: manifest.main,
                test_cases: manifest.test_cases,
                dispatch_bindings: HashMap::new(),
            },
            edge_digest: manifest.edge_digest,
            units: manifest.units,
        })
    }

    fn publish_semantic_state(
        &self,
        request: &str,
        state: &check::SemanticState,
    ) -> Result<(), String> {
        let units_dir = self.root.join("semantic-units");
        let shards = state
            .raw_program
            .functions
            .iter()
            .map(|function| self.store_shard(&units_dir, SEMANTIC_UNIT_SCHEMA, function))
            .collect::<Result<Vec<_>, _>>()?;
        let manifest = SemanticManifest {
            contract: state.contract.clone(),
            generic_validation_fingerprint: state.generic_validation_fingerprint.clone(),
            generic_validation_digest: state.generic_validation_digest.clone(),
            generic_bindings: state.generic_bindings.clone(),
            statics: state.raw_program.statics.clone(),
            types: state.raw_program.types.clone(),
            main: state.raw_program.main,
            test_cases: state.raw_program.test_cases.clone(),
            edge_digest: state.edge_digest.clone(),
            units: state.units.clone(),
            shards,
        };
        let payload = codec::to_vec(&manifest).map_err(String::from)?;
        let path = self
            .root
            .join("semantic-state")
            .join(format!("{request}.bin"));
        publish_cached(&path, &encode_envelope(SEMANTIC_MANIFEST_SCHEMA, &payload))?;
        self.pin(&path);
        Ok(())
    }

    fn load_source_manifest(&self, path: &Path, request: &str) -> Option<SourceManifestPayload> {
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
        if payload.request == request {
            self.pin(path);
            Some(payload)
        } else {
            None
        }
    }

    fn publish_source_manifest(
        &self,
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
        )?;
        self.pin(&prepared.manifest_path);
        Ok(())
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
    pub(crate) fn build(
        &self,
        units: &[c::Unit],
        output: &Path,
        profile: &crate::config::Profile,
        kind: crate::config::ArtifactKind,
        link_inputs: &[PathBuf],
        toolchain: &crate::toolchain::Toolchain,
        regenerate: &dyn Fn(&str) -> Result<String, String>,
        mode: BuildMode,
        validate_native_sources: &native::ValidateNativeSources<'_>,
    ) -> Result<(), String> {
        let build_start = SystemTime::now();
        let debug_objects = native::build(
            &native::Build {
                root: &self.root,
                units,
                output,
                profile,
                kind,
                link_inputs,
                toolchain,
                mode,
            },
            |message| self.report(message),
            |item, inputs| self.observe(item, inputs),
            regenerate,
            validate_native_sources,
        )?;
        for object in debug_objects {
            if object.starts_with(&self.root) {
                self.pin(&object);
            }
        }
        for unit in units {
            let generated = self
                .root
                .join("generated")
                .join(format!("{}.c", unit.digest()));
            if generated.is_file() {
                self.pin(&generated);
            }
        }
        for directory in ["objects", "links", "object-closures", "link-closures"] {
            let mut touched = Vec::new();
            collect_prunable_files(&self.root.join(directory), &mut touched);
            for entry in touched {
                if entry.modified >= build_start {
                    self.pin(&entry.path);
                }
            }
        }
        self.prune();
        Ok(())
    }
}

struct PrunableEntry {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

fn collect_prunable_files(dir: &Path, out: &mut Vec<PrunableEntry>) {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let Ok(read_dir) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(".zeo-publish-"))
            {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                out.push(PrunableEntry {
                    path,
                    len: metadata.len(),
                    modified: metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                });
            }
        }
    }
}

use zeo_build::artifact::{Publication, publish_with_permissions};
pub(crate) use zeo_build::artifact::{decode_envelope, encode_envelope, publish};

fn store_unit_shard<T: Serialize>(dir: &Path, schema: &str, value: &T) -> Result<String, String> {
    let payload = codec::to_vec(value).map_err(String::from)?;
    let digest = fingerprint::bytes(&payload);
    let path = dir.join(format!("{digest}.bin"));
    if !path.is_file() {
        publish_cached(&path, &encode_envelope(schema, &payload))?;
    }
    Ok(digest)
}

fn load_unit_shard<T: serde::de::DeserializeOwned>(
    dir: &Path,
    schema: &str,
    expected_digest: &str,
) -> Option<T> {
    let path = dir.join(format!("{expected_digest}.bin"));
    let bytes = std::fs::read(&path).ok()?;
    let Some((found_schema, digest, payload)) = decode_envelope(&bytes) else {
        let _ = std::fs::remove_file(&path);
        return None;
    };
    if found_schema != schema
        || digest != expected_digest
        || fingerprint::bytes(payload) != expected_digest
    {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    if let Ok(unit) = codec::from_slice(payload) {
        Some(unit)
    } else {
        let _ = std::fs::remove_file(&path);
        None
    }
}

pub(crate) fn publish_cached(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let _phase = crate::metrics::phase("cache_publish");
    zeo_build::artifact::publish_cached(path, bytes)
}

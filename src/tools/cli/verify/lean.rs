use super::{backend, suggest::SEARCH_EXHAUSTED};
use crate::verification::{LawExport, ProofExport, ProofTarget};
use crate::{Scratch, diagnostics::Failure, fingerprint, project::Project};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::{self, Write as _},
    fs,
    io::{self, Read, Write as _},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const PIN: &str = include_str!("../../../../verification/lean/lean-toolchain");
const COMMIT: &str = include_str!("../../../../verification/lean/lean-commit").trim_ascii_end();
const CONTRACT_OBSERVATION: (&str, &str) = (
    "Zeo/ContractObservation",
    include_str!("../../../../verification/lean/Zeo/ContractObservation.lean"),
);
const SUPPORT: &[(&str, &str)] = &[
    (
        "Zeo/Outcome",
        include_str!("../../../../verification/lean/Zeo/Outcome.lean"),
    ),
    (
        "Zeo/Eval",
        include_str!("../../../../verification/lean/Zeo/Eval.lean"),
    ),
    (
        "Zeo/Integer",
        include_str!("../../../../verification/lean/Zeo/Integer.lean"),
    ),
    (
        "Zeo/Law",
        include_str!("../../../../verification/lean/Zeo/Law.lean"),
    ),
    (
        "Zeo/Loop",
        include_str!("../../../../verification/lean/Zeo/Loop.lean"),
    ),
    (
        "Zeo/Recursion",
        include_str!("../../../../verification/lean/Zeo/Recursion.lean"),
    ),
    (
        "Zeo/Sequence",
        include_str!("../../../../verification/lean/Zeo/Sequence.lean"),
    ),
    (
        "Zeo/Memory",
        include_str!("../../../../verification/lean/Zeo/Memory.lean"),
    ),
    (
        "Zeo",
        include_str!("../../../../verification/lean/Zeo.lean"),
    ),
    (
        "Zeo/LawInput",
        include_str!("../../../../verification/lean/Zeo/LawInput.lean"),
    ),
    (
        "Zeo/CheckedIR",
        include_str!("../../../../verification/lean/Zeo/CheckedIR.lean"),
    ),
];
pub(super) const PERMITTED_AXIOMS: &[&str] = &["Classical.choice", "Quot.sound", "propext"];
const AUDIT_MARKER: &str = "ZEO_VERIFY_AUDIT ";
const DEFAULT_TIMEOUT_MS: u64 = 120_000;
const OUTPUT_LIMIT: u64 = 128 * 1024;
pub(super) const SEARCH_HEARTBEATS: u32 = 200_000;

fn timing_start(enabled: bool) -> Option<Instant> {
    enabled.then(Instant::now)
}

fn elapsed(start: Option<Instant>) -> Duration {
    start.map_or(Duration::ZERO, |start| start.elapsed())
}

fn timing(phase: &str, duration: Duration, bytes: u64, compiled: usize, reused: usize) {
    let _ = writeln!(
        io::stderr().lock(),
        "{}",
        serde_json::json!({
            "schema": "zeo.verify.timings.v1",
            "phase": phase,
            "elapsed_ns": duration.as_nanos(),
            "bytes": bytes,
            "compiled": compiled,
            "reused": reused,
        })
    );
}

#[derive(Serialize)]
pub(super) struct Dependencies {
    toolchain: &'static str,
    lean_commit: &'static str,
    embedded_modules: BTreeMap<String, String>,
}

impl Dependencies {
    pub(super) fn pinned(native_contracts: bool) -> Self {
        Self {
            toolchain: PIN.trim(),
            lean_commit: COMMIT,
            embedded_modules: SUPPORT
                .iter()
                .chain(native_contracts.then_some(&CONTRACT_OBSERVATION))
                .map(|(module, source)| {
                    (
                        format!("{module}.lean"),
                        fingerprint::bytes(source.as_bytes()),
                    )
                })
                .collect(),
        }
    }
}

#[derive(Clone, Serialize)]
pub(super) struct Identity {
    version: String,
    executable_sha256: String,
    installation_files: BTreeMap<String, String>,
}

pub(super) struct Checker {
    pub(super) identity: Identity,
    executable: PathBuf,
    stage: PathBuf,
    deadline: Instant,
    timeout_ms: u64,
    installation: PathBuf,
    installed_paths: BTreeMap<String, PathBuf>,
    _image: Scratch,
    timings: bool,
}

pub(super) struct Audit {
    pub(super) modules: BTreeMap<&'static str, String>,
    pub(super) theorem_axioms: BTreeMap<String, BTreeSet<String>>,
}

fn installed_executable() -> Result<PathBuf, String> {
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| path.join(format!("lean{}", std::env::consts::EXE_SUFFIX)))
        .find_map(|path| path.canonicalize().ok().filter(|p| p.is_file()))
        .ok_or_else(|| {
            format!(
                "Lean {} is missing; add its installation bin directory to PATH",
                PIN.trim().trim_start_matches("leanprover/lean4:v")
            )
        })
}

fn snapshot_directory(stage: &Path) -> Result<Scratch, String> {
    let separator = if cfg!(windows) { b';' } else { b':' };
    let safe_path = |path: &Path| !path.as_os_str().as_encoded_bytes().contains(&separator);
    // The Windows loader cannot resolve Lean's DLLs from a delimiter-bearing
    // executable directory. The module workspace itself can use such a path.
    let path = if safe_path(stage) {
        stage.join("install")
    } else {
        let temp = std::env::temp_dir()
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !safe_path(&temp) {
            return Err("Lean needs a temporary directory without a path-list separator".into());
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        temp.join(format!("zeo-lean-{}-{nonce}", std::process::id()))
    };
    fs::create_dir(&path)
        .map_err(|error| format!("cannot create Lean installation snapshot: {error}"))?;
    Ok(Scratch(path))
}

fn installation_files(root: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    fn scan(
        root: &Path,
        dir: &Path,
        recurse: bool,
        select: fn(&str) -> bool,
        files: &mut BTreeMap<String, PathBuf>,
    ) -> Result<(), String> {
        for entry in
            fs::read_dir(dir).map_err(|e| format!("Lean installation {}: {e}", dir.display()))?
        {
            let path = entry.map_err(|e| e.to_string())?.path();
            let kind = fs::symlink_metadata(&path)
                .map_err(|e| e.to_string())?
                .file_type();
            if recurse && kind.is_dir() {
                scan(root, &path, true, select, files)?;
                continue;
            }
            if recurse && kind.is_symlink() && path.is_dir() {
                return Err(format!(
                    "Lean import tree contains a directory link: {}",
                    path.display()
                ));
            }
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .ok_or("Lean installation filenames must be UTF-8")?
                .replace('\\', "/");
            if !kind.is_dir() && select(&name) {
                let resolved = path.canonicalize().map_err(|e| e.to_string())?;
                if !resolved.is_file() {
                    return Err(format!("unsupported Lean installation entry {name}"));
                }
                files.insert(name, resolved);
            }
        }
        Ok(())
    }

    fn shared(name: &str) -> bool {
        let name = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
        [".dll", ".dylib", ".so"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
            || name.contains(".so.")
    }
    let mut files = BTreeMap::new();
    scan(root, &root.join("bin"), false, |_| true, &mut files)?;
    scan(root, &root.join("lib"), false, shared, &mut files)?;
    scan(
        root,
        &root.join("lib/lean"),
        true,
        |name| {
            shared(name)
                || [".olean", ".olean.private", ".olean.server", ".ir"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
        },
        &mut files,
    )?;
    Ok(files)
}

impl Checker {
    pub(super) fn discover(stage: &Path, check: bool) -> Result<Self, String> {
        let timings = check && std::env::var("ZEO_VERIFY_TIMINGS").as_deref() == Ok("1");
        let timeout_ms = match std::env::var("ZEO_VERIFY_TIMEOUT_MS") {
            Ok(value) => value
                .parse::<u64>()
                .ok()
                .filter(|&value| (1..=DEFAULT_TIMEOUT_MS).contains(&value))
                .ok_or("ZEO_VERIFY_TIMEOUT_MS must be between 1 and 120000")?,
            Err(std::env::VarError::NotPresent) => DEFAULT_TIMEOUT_MS,
            Err(error) => return Err(format!("ZEO_VERIFY_TIMEOUT_MS: {error}")),
        };
        let expected = PIN
            .trim()
            .strip_prefix("leanprover/lean4:v")
            .expect("pinned Lean version");
        let installed = installed_executable()?;
        let installation = installed.parent().and_then(Path::parent)
            .filter(|root| root.join("lib/lean/Init.olean").is_file())
            .ok_or_else(|| format!("Lean {expected} requires an installation with bundled libraries; put its bin directory first on PATH"))?
            .to_owned();
        let stage = stage
            .canonicalize()
            .map_err(|error| format!("Lean workspace: {error}"))?;
        let start = timing_start(timings);
        let image = snapshot_directory(&stage)?;
        let mut snapshot_time = elapsed(start);
        let mut snapshot_bytes = 0;
        let start = timing_start(timings);
        let installed_paths = installation_files(&installation)?;
        let mut hash_time = elapsed(start);
        let mut installation_files = BTreeMap::new();
        for (name, from) in &installed_paths {
            let to = image.0.join(name);
            let start = timing_start(timings);
            let copied = fs::create_dir_all(to.parent().unwrap())
                .and_then(|()| fs::copy(from, &to))
                .map_err(|error| {
                    format!("cannot snapshot Lean installation file {name}: {error}")
                })?;
            snapshot_time += elapsed(start);
            snapshot_bytes += copied;
            let start = timing_start(timings);
            installation_files.insert(name.clone(), fingerprint::file(&to)?);
            hash_time += elapsed(start);
        }
        if timings {
            timing("snapshot_copy", snapshot_time, snapshot_bytes, 0, 0);
            timing("installation_hash", hash_time, 0, 0, 0);
        }
        let executable_name = format!("bin/lean{}", std::env::consts::EXE_SUFFIX);
        let executable_sha256 = installation_files
            .get(&executable_name)
            .ok_or("Lean executable disappeared from the installation")?
            .clone();
        let executable = image.0.join(executable_name);
        let expected_lib = image
            .0
            .join("lib/lean")
            .canonicalize()
            .map_err(|error| format!("Lean libraries: {error}"))?;
        let mut checker = Self {
            identity: Identity {
                version: String::new(),
                executable_sha256,
                installation_files,
            },
            executable,
            stage,
            deadline: Instant::now() + Duration::from_millis(timeout_ms),
            timeout_ms,
            installation,
            installed_paths,
            _image: image,
            timings,
        };
        let version = checker
            .run("version probe", &["--version"])?
            .trim()
            .to_owned();
        if !version.starts_with(&format!("Lean (version {expected}, "))
            || !version.contains(&format!(", commit {COMMIT}, "))
            || version.lines().count() != 1
        {
            return Err(format!(
                "expected Lean {expected} ({COMMIT}), found {version:?}"
            ));
        }
        checker.identity.version = version;
        // Check the import root independently of PATH and configuration inherited from the caller.
        let libdir = checker.run("library discovery", &["--print-libdir"])?;
        if Path::new(libdir.trim()).canonicalize().ok() != Some(expected_lib) {
            return Err(
                "Lean reported a library directory outside the selected installation".into(),
            );
        }
        Ok(checker)
    }

    pub(super) fn revalidate(&self) -> Result<(), String> {
        let start = timing_start(self.timings);
        let revalidate = || -> Result<bool, String> {
            let executable = installed_executable()?;
            let paths = installation_files(&self.installation)?;
            if executable.parent().and_then(Path::parent) != Some(&self.installation)
                || paths != self.installed_paths
            {
                return Ok(false);
            }
            for (name, path) in paths {
                if fingerprint::file(&path)? != self.identity.installation_files[&name] {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        match revalidate() {
            Ok(true) => {
                self.timed_stage("installation_revalidate", start);
                Ok(())
            }
            Ok(false) => Err("Lean installation changed during verification; retry".into()),
            Err(error) => Err(format!(
                "Lean installation changed during verification; retry: {error}"
            )),
        }
    }

    fn timed_stage(&self, phase: &str, start: Option<Instant>) {
        if self.timings {
            timing(phase, elapsed(start), 0, 0, 0);
        }
    }

    pub(super) fn check(
        &self,
        export: &LawExport,
        proofs: &ProofExport,
        project: &Project,
    ) -> Result<(Audit, Audit), Failure> {
        let artifacts = self.prepare(export)?;
        let start = timing_start(self.timings);
        let (source, expected) = audit(export.proof_targets(), "Proofs", "Obligations");
        if export.contracts.is_empty()
            && !export
                .laws()
                .iter()
                .any(crate::verification::LawEntry::is_inline)
        {
            self.compile("Proofs", &proofs.lean)?;
        } else {
            self.compile_module("Proofs", &proofs.lean, &["--json"])
                .map_err(|error| source_proof_failure(&error, export, proofs, project))?;
        }
        let theorem_axioms =
            self.audit_proofs(artifacts.clone(), "Proofs", "Audit", &source, &expected)?;
        let laws = Audit {
            modules: BTreeMap::from([
                ("Proofs.lean", fingerprint::bytes(proofs.lean.as_bytes())),
                ("Audit.lean", fingerprint::bytes(source.as_bytes())),
            ]),
            theorem_axioms,
        };
        self.timed_stage("source_proof", start);
        let start = timing_start(self.timings);
        let equivalence = self.check_equivalence(&export.equivalence, artifacts)?;
        self.timed_stage("translation_proof", start);
        Ok((laws, equivalence))
    }

    fn check_equivalence(
        &self,
        equivalence: &crate::verification::Equivalence,
        mut artifacts: BTreeMap<PathBuf, String>,
    ) -> Result<Audit, String> {
        if equivalence.covered.is_empty() {
            return Ok(Audit {
                modules: BTreeMap::new(),
                theorem_axioms: BTreeMap::new(),
            });
        }
        for (module, source) in [
            ("CheckedIR", equivalence.ir.as_str()),
            ("Equivalence", equivalence.obligations.as_str()),
        ] {
            self.compile(module, source)?;
            let artifact = self.stage.join(format!("{module}.olean"));
            artifacts.insert(artifact.clone(), fingerprint::file(&artifact)?);
        }
        self.compile("EquivalenceProofs", &equivalence.proofs)?;
        let (source, expected) = audit(equivalence.targets(), "EquivalenceProofs", "Equivalence");
        let theorem_axioms = self.audit_proofs(
            artifacts,
            "EquivalenceProofs",
            "EquivalenceAudit",
            &source,
            &expected,
        )?;
        Ok(Audit {
            modules: BTreeMap::from([(
                "EquivalenceAudit.lean",
                fingerprint::bytes(source.as_bytes()),
            )]),
            theorem_axioms,
        })
    }

    pub(super) fn check_backend(&self, backend: &backend::Backend) -> Result<Audit, String> {
        let mut imports = BTreeMap::new();
        for (module, source) in backend.modules() {
            self.compile(module, source)?;
            let artifact = self.stage.join(format!("{module}.olean"));
            imports.insert(artifact.clone(), fingerprint::file(&artifact)?);
        }
        let (source, expected) = audit(backend::targets(), backend::PROOFS, backend::OBLIGATIONS);
        let source = format!("import Lean\n{source}");
        let theorem_axioms =
            self.audit_proofs(imports, backend::PROOFS, "BackendAudit", &source, &expected)?;
        Ok(Audit {
            modules: BTreeMap::from([("BackendAudit.lean", fingerprint::bytes(source.as_bytes()))]),
            theorem_axioms,
        })
    }

    pub(super) fn prepare(&self, export: &LawExport) -> Result<BTreeMap<PathBuf, String>, String> {
        fs::create_dir(self.stage.join("Zeo"))
            .map_err(|error| format!("Lean workspace: {error}"))?;
        let mut artifacts = BTreeMap::new();
        let mut compile_import = |module: &str, source: &str| -> Result<Duration, String> {
            let start = timing_start(self.timings);
            self.compile(module, source)?;
            let duration = elapsed(start);
            let artifact = self.stage.join(format!("{module}.olean"));
            artifacts.insert(artifact.clone(), fingerprint::file(&artifact)?);
            Ok(duration)
        };
        let support = SUPPORT
            .iter()
            .copied()
            .chain((!export.contracts.is_empty()).then_some(CONTRACT_OBSERVATION));
        let mut compiled = 0;
        let mut compile_time = Duration::ZERO;
        for (module, source) in support {
            compile_time += compile_import(module, source)?;
            compiled += 1;
        }
        if self.timings {
            timing("support_compile", compile_time, 0, compiled, 0);
        }
        let start = timing_start(self.timings);
        compile_import("Model", &export.implementation.model)?;
        compile_import("Obligations", &export.obligations)?;
        self.timed_stage("generated_inputs", start);
        Ok(artifacts)
    }

    pub(super) fn probe(
        &self,
        target: ProofTarget<'_>,
        text: &str,
        artifacts: &BTreeMap<PathBuf, String>,
    ) -> Result<Option<BTreeSet<String>>, String> {
        let mut proofs = crate::verification::PROOF_HEADER.to_owned();
        let _ = writeln!(proofs, "set_option maxHeartbeats {SEARCH_HEARTBEATS}");
        target.render(&mut proofs, text);
        let theorem = target.theorem.to_owned();
        // Lean can include multiline warnings and the goal in a diagnostic.
        if let Err(error) = self.compile_module("Proofs", &proofs, &["--json"]) {
            if is_search_exhausted(&error, &target.filename, target.proposition) {
                return Ok(None);
            }
            let mut rendered = String::new();
            for line in error.lines() {
                if let Some(message) = parse_lean_message(line) {
                    let _ = writeln!(rendered, "{message}");
                } else {
                    let _ = writeln!(rendered, "{line}");
                }
            }
            return Err(rendered.trim_end().to_owned());
        }
        let (source, expected) = audit([target], "Proofs", "Obligations");
        let mut axioms =
            self.audit_proofs(artifacts.clone(), "Proofs", "Audit", &source, &expected)?;
        Ok(Some(axioms.remove(&theorem).expect("audited theorem")))
    }

    fn audit_proofs(
        &self,
        mut artifacts: BTreeMap<PathBuf, String>,
        proof_module: &str,
        audit_module: &str,
        source: &str,
        expected: &BTreeSet<&str>,
    ) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
        let artifact = self.stage.join(format!("{proof_module}.olean"));
        artifacts.insert(artifact.clone(), fingerprint::file(&artifact)?);
        let output = self.compile(audit_module, source)?;
        for (artifact, digest) in artifacts {
            if fingerprint::file(&artifact)? != digest {
                return Err("a staged Lean import changed during verification; retry".into());
            }
        }
        read_audit(&output, expected)
    }

    fn compile(&self, module: &str, source: &str) -> Result<String, String> {
        self.compile_module(module, source, &[])
    }

    fn compile_module(
        &self,
        module: &str,
        source: &str,
        options: &[&str],
    ) -> Result<String, String> {
        let input = format!("{module}.lean");
        let artifact = format!("{module}.olean");
        match fs::remove_file(self.stage.join(&artifact)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Lean output {artifact}: {error}")),
        }
        fs::write(self.stage.join(&input), source)
            .map_err(|error| format!("Lean input {input}: {error}"))?;
        let mut args = options.to_vec();
        args.extend([
            "-E",
            "hasSorry",
            "-DElab.async=false",
            "-o",
            &artifact,
            &input,
        ]);
        let output = self.run(&input, &args)?;
        if fs::read(self.stage.join(&input)).map_err(|error| error.to_string())?
            != source.as_bytes()
        {
            return Err(format!(
                "staged Lean input {input} changed during verification; retry"
            ));
        }
        if !fs::metadata(self.stage.join(&artifact)).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(format!(
                "Lean {input} returned success without producing {artifact}"
            ));
        }
        Ok(output)
    }

    fn run(&self, phase: &str, args: &[&str]) -> Result<String, String> {
        let timeout = || {
            format!(
                "Lean {phase} timed out (verification limit {} ms)",
                self.timeout_ms
            )
        };
        if Instant::now() >= self.deadline {
            return Err(timeout());
        }
        let mut command = Command::new(&self.executable);
        command
            .args(args)
            .current_dir(&self.stage)
            .env_clear()
            // Lean is launched by absolute path. Keep search-list entries
            // relative to the private workspace so delimiters in paths are literal.
            .env("PATH", ".")
            .env("LEAN_PATH", ".")
            .env("TMPDIR", &self.stage)
            .env("TMP", &self.stage)
            .env("TEMP", &self.stage)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if cfg!(windows)
            && let Some(root) = std::env::var_os("SystemRoot")
        {
            command.env("SystemRoot", root);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("cannot start Lean {phase}: {error}"))?;
        let (send, receive) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let stdout_send = send.clone();
        thread::spawn(move || capture(stdout, &stdout_send, Stream::Stdout));
        thread::spawn(move || capture(stderr, &send, Stream::Stderr));
        let mut streams: [Option<Vec<u8>>; 2] = [None, None];
        let mut status = None;
        let result = loop {
            match child.try_wait() {
                Ok(observed) => status = status.or(observed),
                Err(error) => break Err(format!("cannot wait for Lean {phase}: {error}")),
            }
            if let (Some(status), [Some(stdout), Some(stderr)]) = (status, &streams) {
                break outcome(phase, status, stdout, stderr);
            }
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break Err(timeout());
            }
            match receive.recv_timeout(remaining.min(Duration::from_millis(10))) {
                Ok((stream, Ok(bytes))) => streams[stream as usize] = Some(bytes),
                Ok((_, Err(error))) => break Err(format!("Lean {phase}: {error}")),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    thread::sleep(remaining.min(Duration::from_millis(10)));
                }
            }
        };
        if status.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }
}

#[derive(Deserialize)]
struct LeanPosition {
    line: usize,
    column: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LeanMessage {
    file_name: String,
    pos: LeanPosition,
    severity: String,
    data: String,
}

fn parse_lean_message(line: &str) -> Option<LeanMessage> {
    let value = serde_json::from_str::<serde_json::Value>(line).ok()?;
    if !value.is_object() || !value.get("pos").is_some_and(serde_json::Value::is_object) {
        return None;
    }
    serde_json::from_str(line).ok()
}

impl fmt::Display for LeanMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}: {}",
            self.file_name, self.pos.line, self.pos.column, self.severity, self.data
        )
    }
}

fn source_proof_failure(
    error: &str,
    export: &LawExport,
    proofs: &ProofExport,
    project: &Project,
) -> Failure {
    let mut rendered = String::new();
    let mut unresolved = BTreeSet::new();
    let mut unresolved_laws = BTreeSet::new();
    let lines: Vec<_> = proofs.lean.lines().collect();
    for line in error.lines() {
        let Some(message) = parse_lean_message(line) else {
            let _ = writeln!(rendered, "{line}");
            continue;
        };
        let _ = writeln!(rendered, "{message}");
        if message.severity != "error" {
            continue;
        }
        let generated_line = if message.file_name == "Proofs.lean" {
            message
                .pos
                .line
                .checked_sub(1)
                .and_then(|index| lines.get(index).copied())
                .unwrap_or("")
        } else {
            ""
        };
        let matches = |target: &crate::verification::ProofTarget<'_>| {
            message.file_name == target.filename
                || generated_line.starts_with(&format!("theorem {} ", target.theorem))
                || generated_line.starts_with(&format!("  zeo_law_term% \"{}\" ", target.filename))
        };
        for (index, contract) in export.contracts.iter().enumerate() {
            if matches(&contract.target()) {
                unresolved.insert(index);
            }
        }
        for (index, law) in export
            .laws()
            .iter()
            .enumerate()
            .filter(|(_, law)| law.is_inline())
        {
            for target in law.proof_targets().filter(matches) {
                unresolved_laws.insert((index, target.filename));
            }
        }
    }
    let mut failure = Failure::from(rendered.trim_end().to_owned());
    for index in unresolved {
        failure.append(export.contracts[index].diagnostic(project));
    }
    for (index, filename) in unresolved_laws {
        let detail = if filename.ends_with(".witness.lean") {
            "unresolved input witness"
        } else {
            "unresolved law property"
        };
        failure.append(export.laws()[index].proof_failure(Some(project), &filename, detail));
    }
    failure
}

enum Stream {
    Stdout,
    Stderr,
}

fn capture(pipe: impl Read, send: &mpsc::Sender<(Stream, io::Result<Vec<u8>>)>, stream: Stream) {
    let mut bytes = Vec::new();
    let output = pipe
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .and_then(|count| {
            if count as u64 > OUTPUT_LIMIT {
                Err(io::Error::other(format!(
                    "checker output exceeded {OUTPUT_LIMIT} bytes"
                )))
            } else {
                Ok(bytes)
            }
        });
    let _ = send.send((stream, output));
}

fn is_search_exhausted(error: &str, filename: &str, proposition: &str) -> bool {
    let mut lines = error.lines();
    if !matches!(
        lines.next(),
        Some("Lean Proofs.lean failed (exit code: 1)" | "Lean Proofs.lean failed (exit status: 1)")
    ) {
        return false;
    }
    let expected = format!("{filename}: {SEARCH_EXHAUSTED}");
    let goal = format!("\n⊢ {proposition}");
    let mut found = false;
    for line in lines.filter(|line| !line.trim().is_empty()) {
        let message;
        let (severity, data) = if let Some(location) = line.strip_prefix("Proofs.lean:") {
            let mut fields = location.splitn(3, ':');
            if !(0..2).all(|_| {
                fields.next().is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                })
            }) {
                return false;
            }
            let Some(diagnostic) = fields.next().and_then(|field| field.strip_prefix(' ')) else {
                return false;
            };
            let Some((severity, data)) = diagnostic.split_once(": ") else {
                return false;
            };
            if severity
                .strip_prefix("warning(")
                .and_then(|rest| rest.strip_suffix(')'))
                .is_some_and(|name| !name.is_empty())
            {
                continue;
            }
            (severity, data)
        } else {
            let Some(decoded) = parse_lean_message(line) else {
                return false;
            };
            message = decoded;
            if message.file_name != "Proofs.lean" || message.pos.line == 0 {
                return false;
            }
            (
                message.severity.as_str(),
                message.data.strip_suffix(&goal).unwrap_or(&message.data),
            )
        };
        match severity {
            "error" if !found && data == expected => found = true,
            "warning" => {}
            _ => return false,
        }
    }
    found
}

fn outcome(
    phase: &str,
    status: ExitStatus,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<String, String> {
    let stdout = String::from_utf8_lossy(stdout);
    if status.success() {
        Ok(stdout.into_owned())
    } else {
        let stderr = String::from_utf8_lossy(stderr);
        Err(format!("Lean {phase} failed ({status})\n{stdout}{stderr}")
            .trim_end()
            .to_owned())
    }
}

fn audit<'a>(
    targets: impl IntoIterator<Item = ProofTarget<'a>>,
    proofs: &str,
    obligations: &str,
) -> (String, BTreeSet<&'a str>) {
    let mut source = format!("import {proofs}\n");
    source.push_str("\nopen Lean in\nrun_elab\n  let expected : List (Name × Name) := [\n");
    let mut names = BTreeSet::new();
    for ProofTarget {
        theorem,
        proposition,
        ..
    } in targets
    {
        if !names.is_empty() {
            source.push_str(",\n");
        }
        let _ = write!(source, "    (`{theorem}, `{proposition})");
        names.insert(theorem);
    }
    let _ = writeln!(
        source,
        "
  ]
  let env ← getEnv
  let some proofModule := env.getModuleIdx? `{proofs}
    | throwError \"missing {proofs} module\"
  let some obligationModule := env.getModuleIdx? `{obligations}
    | throwError \"missing {obligations} module\"
  let mut audit : Array (String × Array String) := #[]
  for (theoremName, proposition) in expected do
    let some (.thmInfo info) := env.checked.get.find? theoremName
      | throwError \"expected checked theorem {{theoremName}}\"
    unless env.getModuleIdxFor? theoremName == some proofModule
        && env.getModuleIdxFor? proposition == some obligationModule do
      throwError \"unexpected declaration origin for {{theoremName}} or {{proposition}}\"
    unless info.type == mkConst proposition do
      throwError \"unexpected type for {{theoremName}}\"
    let axioms ← collectAxioms theoremName
    audit := audit.push (theoremName.toString, axioms.map Name.toString)
  for modIdx in [proofModule, obligationModule] do
    for info in env.header.moduleData[modIdx.toNat]!.constants do
      if let .axiomInfo assumption := info then
        throwError \"generated module defines forbidden axiom {{assumption.name}}\"
  IO.println (\"{AUDIT_MARKER}\" ++ (toJson audit).compress)
"
    );
    (source, names)
}

fn read_audit(
    output: &str,
    expected: &BTreeSet<&str>,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut audits = output
        .lines()
        .filter_map(|line| line.strip_prefix(AUDIT_MARKER));
    let audit = audits
        .next()
        .filter(|_| audits.next().is_none())
        .ok_or("Lean did not return exactly one theorem audit")?;
    let rows: Vec<(String, Vec<String>)> = serde_json::from_str(audit)
        .map_err(|error| format!("invalid Lean theorem audit: {error}"))?;
    let identities = rows
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<BTreeSet<_>>();
    if &identities != expected || rows.len() != expected.len() {
        return Err(
            "Lean theorem audit did not include every expected theorem exactly once".into(),
        );
    }
    for (name, axioms) in &rows {
        for axiom in axioms {
            if !PERMITTED_AXIOMS.contains(&axiom.as_str()) {
                return Err(format!(
                    "Lean theorem {name} depends on forbidden axiom {axiom}"
                ));
            }
        }
    }
    Ok(rows
        .into_iter()
        .map(|(name, axioms)| (name, axioms.into_iter().collect()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::is_search_exhausted;

    const FAILURE: &str = "Lean Proofs.lean failed (exit code: 1)\n";
    const EXHAUSTED: &str =
        "Proofs.lean:9:2: error: law-bump.lean: zeo suggestion search exhausted";

    fn exhausted(error: &str) -> bool {
        is_search_exhausted(error, "law-bump.lean", "ZeoLaws.law_bump.property")
    }

    #[test]
    fn recognizes_search_exhaustion_with_a_proof_filename() {
        let error = format!("{FAILURE}{EXHAUSTED}\nProofs.lean:9:4: warning: unused argument");
        assert!(exhausted(&error));
        assert!(exhausted(&error.replace("exit code:", "exit status:")));
    }

    #[test]
    fn rejects_search_exhaustion_for_a_different_proof() {
        let error =
            format!("{FAILURE}Proofs.lean:9:2: error: other.lean: zeo suggestion search exhausted");
        assert!(!exhausted(&error));
    }

    #[test]
    fn rejects_search_exhaustion_without_a_proof_filename() {
        let error = format!("{FAILURE}Proofs.lean:9:2: error: zeo suggestion search exhausted");
        assert!(!exhausted(&error));
    }

    #[test]
    fn rejects_search_exhaustion_from_a_different_module() {
        let error = format!(
            "{FAILURE}Audit.lean:1:1: error: law-bump.lean: zeo suggestion search exhausted"
        );
        assert!(!exhausted(&error));
    }

    #[test]
    fn rejects_search_exhaustion_with_other_errors() {
        let error = format!(
            "{FAILURE}{EXHAUSTED}\nProofs.lean:10:2: error(lean.unknownIdentifier): unknown identifier"
        );
        assert!(!exhausted(&error));
    }

    #[test]
    fn rejects_search_exhaustion_with_a_different_exit_code() {
        assert!(!exhausted(&format!(
            "Lean Proofs.lean failed (exit code: 2)\n{EXHAUSTED}"
        )));
    }

    #[test]
    fn rejects_unrecognized_text_after_search_exhaustion() {
        assert!(!exhausted(&format!(
            "{FAILURE}{EXHAUSTED}\nmore diagnostic text"
        )));
    }

    #[test]
    fn rejects_duplicate_exhaustion_diagnostics() {
        assert!(!exhausted(&format!("{FAILURE}{EXHAUSTED}\n{EXHAUSTED}")));
    }

    #[test]
    fn recognizes_structured_search_exhaustion_with_its_goal_and_warnings() {
        let diagnostic = |severity: &str, data: &str| {
            serde_json::json!({
                "fileName": "Proofs.lean", "pos": { "line": 9, "column": 2 },
                "severity": severity, "data": data,
            })
        };
        let warning = diagnostic("warning", "unused argument\n\nHint: remove it");
        let data = "law-bump.lean: zeo suggestion search exhausted\n⊢ ZeoLaws.law_bump.property";
        let error = diagnostic("error", data);
        assert!(exhausted(&format!("{FAILURE}{warning}\n{error}")));
        let error = diagnostic("error", &format!("{data}\nmore diagnostic text"));
        assert!(!exhausted(&format!("{FAILURE}{error}")));
    }

    #[test]
    fn rejects_positional_json_diagnostic() {
        let error = serde_json::json!([
            "Proofs.lean",
            [3, 2],
            "error",
            "law-bump.lean: zeo suggestion search exhausted",
        ]);
        assert!(!exhausted(&format!("{FAILURE}{error}")));
    }

    #[test]
    fn rejects_json_diagnostic_with_array_position() {
        let error = serde_json::json!({
            "fileName": "Proofs.lean", "pos": [3, 2], "severity": "error",
            "data": "law-bump.lean: zeo suggestion search exhausted",
        });
        assert!(!exhausted(&format!("{FAILURE}{error}")));
    }

    #[test]
    fn rejects_tagged_json_warning_severities() {
        let error = serde_json::json!({
            "fileName": "Proofs.lean", "pos": { "line": 9, "column": 2 }, "severity": "error",
            "data": "law-bump.lean: zeo suggestion search exhausted",
        });
        for severity in ["warning()", "warning(linter.unusedVariables)"] {
            let warning = serde_json::json!({
                "fileName": "Proofs.lean", "pos": { "line": 10, "column": 2 },
                "severity": severity, "data": "unused variable",
            });
            assert!(!exhausted(&format!("{FAILURE}{error}\n{warning}")));
        }
    }

    #[test]
    fn accepts_plain_warnings_and_rejects_an_empty_warning_tag() {
        for severity in ["warning", "warning(linter.unusedVariables)"] {
            assert!(exhausted(&format!(
                "{FAILURE}{EXHAUSTED}\nProofs.lean:10:2: {severity}: unused variable"
            )));
        }
        assert!(!exhausted(&format!(
            "{FAILURE}{EXHAUSTED}\nProofs.lean:10:2: warning(): unused variable"
        )));
    }

    #[test]
    fn rejects_duplicate_json_fields() {
        for json in [
            r#"{"fileName":"Proofs.lean","pos":{"line":3,"column":2},"severity":"error","data":"different error","data":"law-bump.lean: zeo suggestion search exhausted"}"#,
            r#"{"fileName":"Proofs.lean","pos":{"line":3,"column":2},"severity":"warning","severity":"error","data":"law-bump.lean: zeo suggestion search exhausted"}"#,
            r#"{"fileName":"Proofs.lean","pos":{"line":1,"column":1},"pos":{"line":3,"column":2},"severity":"error","data":"law-bump.lean: zeo suggestion search exhausted"}"#,
        ] {
            assert!(!exhausted(&format!("{FAILURE}{json}")), "{json}");
        }
    }
}

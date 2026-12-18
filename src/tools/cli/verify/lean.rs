use crate::fingerprint;
use crate::verification::{LawExport, ProofExport};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const PIN: &str = include_str!("../../../../verification/lean/lean-toolchain");
const COMMIT: &str = "797c613eb9b6d4ec95db23e3e00af9ac6657f24b";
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
        "Zeo",
        include_str!("../../../../verification/lean/Zeo.lean"),
    ),
    (
        "Zeo/LawInput",
        include_str!("../../../../verification/lean/Zeo/LawInput.lean"),
    ),
];
pub(super) const PERMITTED_AXIOMS: &[&str] = &["Classical.choice", "Quot.sound", "propext"];
const AUDIT_MARKER: &str = "ZEO_VERIFY_AUDIT ";
const DEFAULT_TIMEOUT_MS: u64 = 120_000;
const OUTPUT_LIMIT: u64 = 128 * 1024;

#[derive(Serialize)]
pub(super) struct Dependencies {
    toolchain: &'static str,
    lean_commit: &'static str,
    embedded_modules: BTreeMap<String, String>,
}

impl Dependencies {
    pub(super) fn pinned() -> Self {
        Self {
            toolchain: PIN.trim(),
            lean_commit: COMMIT,
            embedded_modules: SUPPORT
                .iter()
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
}

pub(super) struct Checker {
    pub(super) identity: Identity,
    executable: PathBuf,
    stage: PathBuf,
    deadline: Instant,
    timeout_ms: u64,
}

impl Checker {
    pub(super) fn discover(stage: &Path) -> Result<Self, String> {
        let timeout_ms = match std::env::var("ZEO_VERIFY_TIMEOUT_MS") {
            Ok(value) => value
                .parse::<u64>()
                .ok()
                .filter(|&value| (1..=DEFAULT_TIMEOUT_MS).contains(&value))
                .ok_or("ZEO_VERIFY_TIMEOUT_MS must be between 1 and 120000")?,
            Err(std::env::VarError::NotPresent) => DEFAULT_TIMEOUT_MS,
            Err(error) => return Err(format!("ZEO_VERIFY_TIMEOUT_MS: {error}")),
        };
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let expected = PIN
            .trim()
            .strip_prefix("leanprover/lean4:v")
            .expect("pinned Lean version");
        let executable = std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path.join(format!("lean{}", std::env::consts::EXE_SUFFIX)))
            .find_map(|path| path.canonicalize().ok().filter(|p| p.is_file()))
            .ok_or_else(|| {
                format!("Lean {expected} is missing; add its installation bin directory to PATH")
            })?;
        let installation = executable.parent().and_then(Path::parent)
            .filter(|root| root.join("lib/lean/Init.olean").is_file())
            .ok_or_else(|| format!("Lean {expected} requires an installation with bundled libraries; put its bin directory first on PATH"))?;
        let stage = stage
            .canonicalize()
            .map_err(|error| format!("Lean workspace: {error}"))?;
        let mut checker = Self {
            identity: Identity {
                version: String::new(),
                executable_sha256: String::new(),
            },
            executable: executable.clone(),
            stage,
            deadline,
            timeout_ms,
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
        checker.identity = Identity {
            version,
            executable_sha256: fingerprint::file(&executable)?,
        };
        // Check the import root independently of PATH and configuration inherited from the caller.
        let libdir = checker.run("library discovery", &["--print-libdir"])?;
        if Path::new(libdir.trim()).canonicalize().ok()
            != Some(
                installation
                    .join("lib/lean")
                    .canonicalize()
                    .map_err(|error| format!("Lean libraries: {error}"))?,
            )
        {
            return Err(
                "Lean reported a library directory outside the selected installation".into(),
            );
        }
        Ok(checker)
    }

    pub(super) fn check(
        &self,
        export: &LawExport,
        proofs: &ProofExport,
    ) -> Result<BTreeSet<String>, String> {
        fs::create_dir(self.stage.join("Zeo"))
            .map_err(|error| format!("Lean workspace: {error}"))?;
        for (module, source) in SUPPORT.iter().copied().chain([
            ("Model", export.implementation.model.as_str()),
            ("Obligations", export.obligations.as_str()),
        ]) {
            self.compile(module, source)?;
        }
        let (source, expected) = audit(export, proofs);
        let output = self.compile("Proofs", &source)?;
        read_audit(&output, &expected)
    }

    fn compile(&self, module: &str, source: &str) -> Result<String, String> {
        let input = format!("{module}.lean");
        let artifact = format!("{module}.olean");
        fs::write(self.stage.join(&input), source)
            .map_err(|error| format!("Lean input {input}: {error}"))?;
        let output = self.run(
            &input,
            &[
                "-E",
                "hasSorry",
                "-DElab.async=false",
                "-o",
                &artifact,
                &input,
            ],
        )?;
        if !self.stage.join(&artifact).is_file() {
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

fn audit<'a>(export: &'a LawExport, proofs: &ProofExport) -> (String, BTreeSet<&'a str>) {
    let mut source = proofs.lean.clone();
    source.push_str("\nopen Lean in\nrun_elab\n  let expected : List (Name × Name) := [\n");
    let mut names = BTreeSet::new();
    for law in export.laws() {
        for (theorem, proposition) in [
            (&law.theorem, &law.proposition),
            (&law.witness_theorem, &law.witness_proposition),
        ] {
            if !names.is_empty() {
                source.push_str(",\n");
            }
            let _ = write!(source, "    (`{theorem}, `{proposition})");
            names.insert(theorem.as_str());
        }
    }
    let _ = writeln!(
        source,
        "
  ]
  let mut audit : Array (String × Array String) := #[]
  for (theoremName, proposition) in expected do
    let .thmInfo info ← getConstInfo theoremName
      | throwError \"expected checked theorem {{theoremName}}\"
    unless info.type == mkConst proposition do
      throwError \"unexpected type for {{theoremName}}\"
    let axioms ← collectAxioms theoremName
    audit := audit.push (theoremName.toString, axioms.map Name.toString)
  IO.println (\"{AUDIT_MARKER}\" ++ (toJson audit).compress)
"
    );
    (source, names)
}

fn read_audit(output: &str, expected: &BTreeSet<&str>) -> Result<BTreeSet<String>, String> {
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
    let mut used = BTreeSet::new();
    for (name, axioms) in rows {
        for axiom in axioms {
            if !PERMITTED_AXIOMS.contains(&axiom.as_str()) {
                return Err(format!(
                    "Lean theorem {name} depends on forbidden axiom {axiom}"
                ));
            }
            used.insert(axiom);
        }
    }
    Ok(used)
}

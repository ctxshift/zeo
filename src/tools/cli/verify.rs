mod backend;
mod lean;
mod native_c;
mod paths;
mod suggest;

use crate::verification::{Laws, Options, export_contracts, export_inline_laws, export_laws};
use crate::{
    Scratch, check, comptime, config, diagnostics::Failure, fingerprint, packages, project,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

const REPORT_SCHEMA: &str = "zeo-verify-report-v2";
const LOCK_NAME: &str = ".zeo-verify.lock";
const STAGE_NAME: &str = ".zeo-verify";
const ARTIFACTS: &[&str] = &[
    "report.json",
    "manifest.json",
    "Model.lean",
    "Obligations.lean",
    "CheckedIR.lean",
    "Equivalence.lean",
    "EquivalenceProofs.lean",
    "Emitted.c",
    backend::BINARY,
    "X64Machine.lean",
    "Backend.lean",
    "BackendProofs.lean",
];

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Export,
    Check,
    Suggest,
}

struct Args {
    action: Action,
    build: Vec<OsString>,
    output: PathBuf,
    laws: Option<PathBuf>,
    contracts: bool,
    total: bool,
    proofs: Option<PathBuf>,
    validate_c: bool,
    c_input: Option<PathBuf>,
    prove_backend: bool,
    backend_input: Option<PathBuf>,
}

impl Args {
    fn parse(args: &[OsString]) -> Result<Self, String> {
        let (action, rest) = match args.split_first() {
            Some((action, rest)) if action == "export" => (Action::Export, rest),
            Some((action, rest)) if action == "check" => (Action::Check, rest),
            Some((action, rest)) if action == "suggest" => (Action::Suggest, rest),
            _ => return Err("expected verify export, verify check or verify suggest".into()),
        };
        let mut build = vec!["build".into()];
        let (mut input, mut output, mut laws, mut proofs) = (None, None, None, None);
        let mut validate_c = false;
        let mut c_input = None;
        let mut prove_backend = false;
        let mut backend_input = None;
        let mut contracts = false;
        let mut total = false;
        let mut seen = BTreeSet::new();
        let mut tokens = rest.iter();
        while let Some(token) = tokens.next() {
            if !token.to_string_lossy().starts_with('-') {
                if input.replace(token).is_some() {
                    return Err("expected exactly one input file or manifest".into());
                }
                continue;
            }
            let flag = token.to_str().ok_or("option must be UTF-8")?;
            let diagnostic_width = diagnostic_option_width(token);
            if diagnostic_width != 0 {
                if diagnostic_width == 2 {
                    tokens.next();
                }
                continue;
            }
            if flag != "--comptime-input" && !seen.insert(flag) {
                return Err(format!("duplicate option {flag}"));
            }
            if flag == "--locked" {
                build.push(token.clone());
                continue;
            }
            if flag == "--contracts" {
                contracts = true;
                continue;
            }
            if flag == "--total" {
                total = true;
                continue;
            }
            if flag == "--validate-c" && !matches!(action, Action::Suggest) {
                validate_c = true;
                continue;
            }
            if flag == "--prove-backend" {
                if !matches!(action, Action::Check) {
                    return Err("--prove-backend requires verify check".into());
                }
                prove_backend = true;
                continue;
            }
            let value = tokens
                .next()
                .filter(|v| !v.to_string_lossy().starts_with('-'));
            let value = value.ok_or_else(|| format!("{flag} requires a value"))?;
            match flag {
                "-o" => output = Some(PathBuf::from(value)),
                "--laws" => laws = Some(PathBuf::from(value)),
                "--c-input" if !matches!(action, Action::Suggest) => {
                    c_input = Some(PathBuf::from(value));
                }
                "--backend-input" => backend_input = Some(PathBuf::from(value)),
                "--proofs" if matches!(action, Action::Check) => {
                    proofs = Some(PathBuf::from(value));
                }
                "--package-cache" => build.extend([token.clone(), value.clone()]),
                "--target" | "--profile" | "--runtime-checks" | "--native-target"
                | "--platform" | "--comptime-input" | "--comptime-steps" | "--comptime-memory"
                | "--comptime-ms" => {
                    let text = value
                        .to_str()
                        .ok_or_else(|| format!("{flag} must be UTF-8"))?;
                    match flag {
                        "--runtime-checks" if !matches!(text, "on" | "off") => {
                            return Err("--runtime-checks expects on or off".into());
                        }
                        "--native-target" => {
                            comptime::config::NativeTarget::parse(text)?;
                        }
                        "--platform" => {
                            config::Platform::parse(text)?;
                        }
                        _ => {}
                    }
                    build.extend([token.clone(), value.clone()]);
                }
                _ => return Err(format!("unknown option {flag}")),
            }
        }
        if matches!(action, Action::Check) && proofs.is_none() {
            return Err("verify check requires --proofs DIR".into());
        }
        if c_input.is_some() && !validate_c {
            return Err("--c-input requires --validate-c".into());
        }
        if backend_input.is_some() && !prove_backend {
            return Err("--backend-input requires --prove-backend".into());
        }
        let input = input.ok_or("specify an input file or manifest")?;
        let output = output.ok_or("specify an output directory with -o OUT")?;
        if contracts && (laws.is_some() || matches!(action, Action::Suggest) || prove_backend) {
            return Err(
                "--contracts is for export and check, without --laws or --prove-backend".into(),
            );
        }
        if !contracts && laws.is_none() {
            if matches!(action, Action::Suggest) || prove_backend {
                return Err("proof search and backend proof require --laws LAWS.toml".into());
            }
            if validate_c {
                return Err("C validation requires --laws LAWS.toml or --contracts".into());
            }
        }
        if total && !contracts {
            return Err("--total requires --contracts".into());
        }
        build.splice(
            1..1,
            [input.clone(), "-o".into(), output.clone().into_os_string()],
        );
        Ok(Self {
            action,
            build,
            output,
            laws,
            contracts,
            total,
            proofs,
            validate_c,
            c_input,
            prove_backend,
            backend_input,
        })
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    InProgress,
    Failed,
    Exported,
    Verified,
    Candidates,
    Incomplete,
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    command: Action,
    state: State,
    inputs: Option<Value>,
    manifest_sha256: Option<String>,
    dependencies: lean::Dependencies,
    lean: Option<lean::Identity>,
    permitted_axioms: &'static [&'static str],
    used_axioms: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theorem_axioms: Option<BTreeMap<String, BTreeSet<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation_theorem_axioms: Option<BTreeMap<String, BTreeSet<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend_theorem_axioms: Option<BTreeMap<String, BTreeSet<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    suggestions: Option<suggest::Suggestions>,
    trusted_boundaries: &'static [&'static str],
}

#[derive(Serialize)]
struct OutputManifest<'a> {
    #[serde(flatten)]
    export: &'a crate::verification::Manifest,
    laws: &'a [crate::verification::LawEntry],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    contracts: &'a [crate::verification::ContractObligation],
    #[serde(skip_serializing_if = "Option::is_none")]
    contract_mode: Option<&'static str>,
    dependencies: &'a lean::Dependencies,
    effective_profile: &'a config::Profile,
    target_name: Option<&'a str>,
    project: &'a ProjectIdentity,
    comptime_input_sha256: BTreeMap<&'a str, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    laws_sha256: Option<String>,
    obligations_sha256: String,
    zeo_executable_sha256: String,
    translation_validation: TranslationManifest<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    c_translation_validation: Option<&'a crate::verification::native_c::Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backend_preservation: Option<&'a backend::Evidence>,
}

#[derive(Serialize)]
struct TranslationManifest<'a> {
    schema: &'static str,
    covered: &'a [crate::verification::Covered],
    uncovered: &'a [crate::verification::Uncovered],
    artifact_sha256: BTreeMap<&'static str, String>,
    trusted_boundaries: &'static [&'static str],
}

pub(super) struct SourceRequest<'a> {
    pub path: &'a Path,
    pub manifest: Option<&'a config::Manifest>,
    pub package_cache: &'a Path,
    pub locked: bool,
    pub target: Option<&'a str>,
    pub package_laws: bool,
    pub kind: config::ArtifactKind,
    pub settings: comptime::config::Settings,
    pub comptime_inputs: Vec<&'a OsString>,
}

#[derive(Serialize, PartialEq, Eq)]
struct ProjectIdentity {
    resolution_sha256: String,
    source_snapshot_sha256: String,
    root_package: Option<String>,
    lock_sha256: Option<String>,
    packages: BTreeMap<String, PackageIdentity>,
}

#[derive(Serialize, PartialEq, Eq)]
struct PackageIdentity {
    manifest_sha256: String,
    dependencies: BTreeMap<String, String>,
    locked_payload: Option<BTreeMap<String, String>>,
}

impl SourceRequest<'_> {
    fn capture(&self, source_laws: bool) -> Result<(project::Project, ProjectIdentity), Failure> {
        let graph = self
            .manifest
            .map(|manifest| {
                let graph =
                    packages::Graph::load(self.path, self.package_cache, false, self.locked)?;
                if graph.packages[&graph.root].manifest.fingerprint != manifest.fingerprint {
                    return Err("root manifest changed during verification".into());
                }
                if graph
                    .packages
                    .values()
                    .any(|package| !package.manifest.build_steps.is_empty())
                {
                    return Err("Lean verification cannot snapshot package build steps".into());
                }
                Ok::<_, String>(graph)
            })
            .transpose()?;
        let mut law_roots = Vec::new();
        let mut inline = true;
        let input = if let Some(graph) = &graph {
            let manifest = &graph.packages[&graph.root].manifest;
            if self.package_laws {
                law_roots.extend(
                    manifest
                        .law_targets
                        .values()
                        .map(|target| target.root_module.as_str()),
                );
            }
            let primary = match self.target {
                Some(name) => match manifest.law_targets.get(name) {
                    Some(target) => {
                        inline = false;
                        law_roots.push(target.root_module.as_str());
                        &target.root_module
                    }
                    None => &manifest.target(Some(name))?.root_module,
                },
                None => law_roots[0],
            };
            project::Input::Target(graph, primary)
        } else {
            project::Input::Source(self.path)
        };
        let mut project = project::Project::load_verification_input(
            input,
            self.settings.clone(),
            source_laws,
            inline,
            &law_roots,
        )?;
        project.kind = self.kind;
        let snapshot = project.snapshot()?;
        let identity = ProjectIdentity {
            resolution_sha256: fingerprint::bytes(&project::Project::input_identity(input)?),
            source_snapshot_sha256: fingerprint::bytes(
                &serde_json::to_vec(&snapshot).map_err(|error| error.to_string())?,
            ),
            root_package: graph.as_ref().map(|graph| graph.root.clone()),
            lock_sha256: graph.as_ref().and_then(|graph| graph.lock_sha256.clone()),
            packages: graph
                .into_iter()
                .flat_map(|graph| graph.packages)
                .map(|(id, package)| {
                    (
                        id,
                        PackageIdentity {
                            manifest_sha256: package.manifest.fingerprint,
                            dependencies: package.dependencies,
                            locked_payload: package.payload,
                        },
                    )
                })
                .collect(),
        };
        Ok((project, identity))
    }

    fn revalidate(&self, expected: &ProjectIdentity, source_laws: bool) -> Result<(), Failure> {
        let (_, current) = self.capture(source_laws).map_err(|failure| {
            let mut changed = Failure::from("project inputs changed during verification; retry");
            changed.append(failure);
            changed
        })?;
        if &current != expected {
            return Err("project inputs changed during verification; retry".into());
        }
        let mut settings = comptime::config::Settings::default();
        for input in &self.comptime_inputs {
            settings
                .option("--comptime-input", input)
                .map_err(|error| {
                    format!("comptime inputs changed during verification; retry: {error}")
                })?;
        }
        if settings.inputs != self.settings.inputs {
            return Err("comptime inputs changed during verification; retry".into());
        }
        Ok(())
    }
}

pub(super) struct Verification {
    output: PathBuf,
    stage: Scratch,
    laws: Option<PathBuf>,
    contracts: bool,
    total: bool,
    proofs: Option<PathBuf>,
    validate_c: bool,
    c_input: Option<PathBuf>,
    prove_backend: bool,
    backend_input: Option<PathBuf>,
    report: Report,
    // Drop the workspace before releasing the output lock.
    _lock: File,
}

pub(super) fn option_takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "-o" | "--laws"
            | "--c-input"
            | "--backend-input"
            | "--proofs"
            | "--package-cache"
            | "--target"
            | "--profile"
            | "--runtime-checks"
            | "--native-target"
            | "--platform"
            | "--comptime-input"
            | "--comptime-steps"
            | "--comptime-memory"
            | "--comptime-ms"
    )
}

fn diagnostic_option_width(token: &OsString) -> usize {
    match token.to_str() {
        Some("--diagnostic-format") => 2,
        Some(flag) if flag.starts_with("--diagnostic-format=") => 1,
        _ => 0,
    }
}

pub(super) fn has_formatted_help(args: &[OsString]) -> bool {
    args.iter().any(|flag| flag == "--help" || flag == "-h")
        && args.iter().any(|token| diagnostic_option_width(token) != 0)
}

pub(super) fn usage_error(error: &str, format: crate::diagnostics::Format) -> ! {
    /// Exit status used for invalid verification command arguments.
    const USAGE_ERROR: i32 = 2;
    match format {
        crate::diagnostics::Format::Human => {
            eprintln!("error: {error}\n\n{}", super::spec::command_help("verify"));
        }
        _ => format.write_stderr(&Failure::from(error)),
    }
    std::process::exit(USAGE_ERROR);
}

pub(super) fn run(
    mut args: &[OsString],
    format: crate::diagnostics::Format,
) -> Result<(), Failure> {
    if matches!(args, [flag] if flag == "--help" || flag == "-h")
        || matches!(args, [action, flag] if (action == "export" || action == "check" || action == "suggest") && (flag == "--help" || flag == "-h"))
    {
        println!("{}", super::spec::command_help("verify"));
        return Ok(());
    }
    while let Some(first) = args.first() {
        let width = diagnostic_option_width(first);
        if width == 0 {
            break;
        }
        args = &args[width..];
    }
    let args = Args::parse(args).unwrap_or_else(|error| usage_error(&error, format));
    let report_path = args.output.join("report.json");
    let mut verification = Verification::open(&args)?;
    // Replace the previous report before loading inputs or running the checker.
    verification.publish_report(None)?;
    if let Err(mut failure) = super::driver::verify(&args.build, &mut verification) {
        verification.report.state = State::Failed;
        verification.report.used_axioms = None;
        verification.report.theorem_axioms = None;
        verification.report.translation_theorem_axioms = None;
        verification.report.backend_theorem_axioms = None;
        verification.report.manifest_sha256 = None;
        verification.report.suggestions = None;
        if let Err(publication) = verification.publish_report(Some(&failure)) {
            failure.append(publication);
        }
        return Err(failure);
    }
    let status = match args.action {
        Action::Export => "exported (unchecked)",
        Action::Check => "verified",
        Action::Suggest => {
            let suggestions = verification.report.suggestions.as_ref().unwrap();
            println!(
                "candidates: {} solved, {} remaining ({})",
                suggestions.solved.len(),
                suggestions.remaining.len(),
                report_path.display()
            );
            if let Some(error) = &suggestions.error {
                return Err(error.clone().into());
            }
            if !suggestions.remaining.is_empty() {
                return Err("proof search left obligations unresolved".into());
            }
            return Ok(());
        }
    };
    println!("{status}: {}", report_path.display());
    Ok(())
}

impl Verification {
    pub(super) fn discovers_source_laws(&self) -> bool {
        self.laws.is_none() && !self.contracts
    }

    fn open(args: &Args) -> Result<Self, Failure> {
        paths::require_disjoint_inputs(args)?;
        let output_existed = args.output.is_dir();
        fs::create_dir_all(&args.output)
            .map_err(|error| format!("verification output {}: {error}", args.output.display()))?;
        if !output_existed {
            // Once the directory exists, the filesystem can resolve additional
            // spellings such as short names on Windows.
            paths::require_disjoint_inputs(args)?;
        }
        let output = args
            .output
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(output.join(LOCK_NAME))
            .map_err(|error| format!("verification output lock: {error}"))?;
        lock.try_lock()
            .map_err(|error| format!("cannot lock verification output: {error}"))?;
        let report = output.join("report.json");
        let previous = fs::symlink_metadata(&report)
            .is_ok_and(|metadata| metadata.is_file())
            .then(|| fs::read(&report).ok())
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(|report| {
                report["schema"] == REPORT_SCHEMA || report["schema"] == "zeo-verify-report-v1"
            });
        for entry in
            fs::read_dir(&output).map_err(|error| format!("verification output: {error}"))?
        {
            let entry = entry.map_err(|error| format!("verification output: {error}"))?;
            let name = entry.file_name();
            if name != LOCK_NAME
                && !(previous.is_some()
                    && name.to_str().is_some_and(|name| {
                        ARTIFACTS.contains(&name)
                            || name == STAGE_NAME
                            || name == suggest::DIRECTORY
                    }))
            {
                return Err(
                    "verification output must be empty or dedicated to Zeo verification".into(),
                );
            }
        }
        let stage = output.join(STAGE_NAME);
        if let Some(previous) = &previous {
            for name in [STAGE_NAME, suggest::DIRECTORY] {
                let path = output.join(name);
                if let Ok(metadata) = fs::symlink_metadata(&path) {
                    if !metadata.is_dir() || path.canonicalize().ok().as_ref() != Some(&path) {
                        return Err(format!("invalid verification directory {name}").into());
                    }
                    if name == suggest::DIRECTORY {
                        suggest::require_unedited(&path, previous)?;
                    }
                    fs::remove_dir_all(&path).map_err(|error| {
                        format!("cannot clear verification directory {name}: {error}")
                    })?;
                }
            }
        }
        fs::create_dir(&stage)
            .map_err(|error| format!("cannot create verification workspace: {error}"))?;
        Ok(Self {
            output,
            stage: Scratch(stage),
            laws: args.laws.clone(),
            contracts: args.contracts,
            total: args.total,
            proofs: args.proofs.clone(),
            validate_c: args.validate_c,
            c_input: args.c_input.clone(),
            prove_backend: args.prove_backend,
            backend_input: args.backend_input.clone(),
            report: Report {
                schema: REPORT_SCHEMA,
                command: args.action,
                state: State::InProgress,
                inputs: None,
                manifest_sha256: None,
                dependencies: lean::Dependencies::pinned(args.contracts),
                lean: None,
                permitted_axioms: lean::PERMITTED_AXIOMS,
                used_axioms: None,
                theorem_axioms: None,
                translation_theorem_axioms: None,
                backend_theorem_axioms: None,
                suggestions: None,
                trusted_boundaries: &[
                    "Zeo project loading, resolution, checking and compile-time evaluation",
                    "Zeo Lean exporter, semantics library and proof validation",
                    "Lean kernel, bundled libraries and trusted elaboration environment",
                    "Native execution additionally relies on C lowering, toolchain, linker, ABI, runtime and execution environment",
                ],
            },
            _lock: lock,
        })
    }

    pub(super) fn require_runtime_checks(profile: &config::Profile) -> Result<(), Failure> {
        if !profile.runtime_checks {
            return Err(format!(
                "Lean verification requires runtime checks to be enabled (profile {:?})",
                profile.name
            )
            .into());
        }
        Ok(())
    }

    pub(super) fn require_host(settings: &comptime::config::Settings) -> Result<(), Failure> {
        if settings.effective_native_target()
            != Some((std::env::consts::ARCH, std::env::consts::OS))
            || u32::from(settings.pointer_bits) != usize::BITS
        {
            return Err(
                "Lean verification requires the hosted native target and its pointer width".into(),
            );
        }
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        request: &SourceRequest<'_>,
        profile: &config::Profile,
    ) -> Result<(), Failure> {
        let executable =
            std::env::current_exe().map_err(|error| format!("Zeo build identity: {error}"))?;
        let compiler_digest = fingerprint::file(&executable)?;
        let source_laws = self.discovers_source_laws();
        let (project, project_identity) = request.capture(source_laws)?;
        let law_input = self
            .laws
            .as_ref()
            .map(|path| {
                read_text(path)
                    .map_err(|error| format!("cannot read law set {}: {error}", path.display()))
            })
            .transpose()?;
        let law_only = request
            .manifest
            .is_some_and(|manifest| match request.target {
                Some(name) => manifest.law_targets.contains_key(name),
                None => request.package_laws,
            });
        let program = if law_only {
            check::analyze_module(&project, None)?
        } else {
            check::check(&project)?
        };
        let options = Options {
            profile: &profile.name,
            runtime_checks: profile.runtime_checks,
        };
        let mut export = if let Some((_, laws)) = &law_input {
            export_laws(&project, &program, &Laws::parse(laws)?, options)?
        } else if self.contracts {
            export_contracts(&project, &program, options, self.total)?
        } else {
            export_inline_laws(
                &project,
                &program,
                options,
                project_identity.root_package.as_deref(),
            )?
        };
        let c_validation = self
            .validate_c
            .then(|| {
                native_c::Validation::run(
                    request,
                    &project,
                    &program,
                    profile,
                    &export.implementation.manifest.functions,
                    self.c_input.as_deref(),
                )
            })
            .transpose()?;
        let backend = self
            .prove_backend
            .then(|| {
                backend::Backend::lower(
                    &program,
                    &export.implementation.manifest,
                    self.backend_input.as_deref(),
                )
            })
            .transpose()?;
        // The report records digests of user-supplied comptime text.
        export
            .implementation
            .manifest
            .configuration
            .settings
            .inputs
            .clear();
        let executable =
            std::env::current_exe().map_err(|error| format!("Zeo build identity: {error}"))?;
        let translation_artifacts = [
            ("CheckedIR.lean", export.equivalence.ir.as_str()),
            ("Equivalence.lean", export.equivalence.obligations.as_str()),
            ("EquivalenceProofs.lean", export.equivalence.proofs.as_str()),
        ];
        let manifest = OutputManifest {
            export: &export.implementation.manifest,
            laws: export.laws(),
            contracts: &export.contracts,
            contract_mode: self.contracts.then_some(if self.total {
                "total"
            } else {
                "conditional"
            }),
            dependencies: &self.report.dependencies,
            effective_profile: profile,
            target_name: request.target,
            project: &project_identity,
            comptime_input_sha256: request
                .settings
                .inputs
                .iter()
                .map(|(name, text)| (name.as_str(), fingerprint::bytes(text.as_bytes())))
                .collect(),
            laws_sha256: law_input
                .as_ref()
                .map(|(_, laws)| fingerprint::bytes(laws.as_bytes())),
            obligations_sha256: fingerprint::bytes(export.obligations.as_bytes()),
            zeo_executable_sha256: compiler_digest.clone(),
            translation_validation: TranslationManifest {
                schema: "zeo-checked-ir-equivalence-v1",
                covered: &export.equivalence.covered,
                uncovered: &export.equivalence.uncovered,
                artifact_sha256: translation_artifacts
                    .iter()
                    .map(|&(name, source)| (name, fingerprint::bytes(source.as_bytes())))
                    .collect(),
                trusted_boundaries: &[
                    "Final Zeo checked program and independent IR serialization",
                    "Independent scalar interpreter and typed observation of the exported definition",
                    "Lean kernel, bundled libraries, trusted elaboration environment and dependency audit",
                ],
            },
            c_translation_validation: c_validation.as_ref().map(|c| &c.evidence),
            backend_preservation: backend.as_ref().map(|backend| &backend.evidence),
        };
        self.report.inputs = Some(
            serde_json::to_value(&manifest)
                .map_err(|error| format!("cannot serialize verification manifest: {error}"))?,
        );
        let snapshot = suggest::snapshot(self.report.inputs.as_ref().unwrap())
            .map_err(|error| format!("cannot fingerprint verification inputs: {error}"))?;
        let proofs = if let Some(directory) = &self.proofs {
            let mut proof_paths = BTreeMap::new();
            let proofs = export.proofs_with(Some(&project), |filename| {
                let (path, text) = read_text(&directory.join(filename))?;
                suggest::require_current(&text, &snapshot)?;
                proof_paths.insert(filename.to_owned(), path);
                Ok(text)
            })?;
            self.report.inputs.as_mut().unwrap()["proofs"] = json!(proofs.inputs.iter().map(|proof| {
                json!({"filename": proof.filename, "sha256": fingerprint::bytes(proof.text.as_bytes())})
            }).collect::<Vec<_>>());
            Some((directory, proofs, proof_paths))
        } else {
            None
        };
        let checker = if matches!(self.report.command, Action::Export) {
            None
        } else {
            let stage = self.stage.0.join("lean");
            fs::create_dir(&stage)
                .map_err(|error| format!("cannot create Lean workspace: {error}"))?;
            let checker =
                lean::Checker::discover(&stage, matches!(self.report.command, Action::Check))?;
            let identity_sha256 = fingerprint::bytes(
                &serde_json::to_vec(&checker.identity).map_err(|error| error.to_string())?,
            );
            self.report.inputs.as_mut().unwrap()["lean_installation_sha256"] =
                json!(identity_sha256);
            self.report.lean = Some(checker.identity.clone());
            Some(checker)
        };
        if let Some((_, proofs, _)) = &proofs {
            let checker = checker.as_ref().unwrap();
            let (audit, equivalence) = checker.check(&export, proofs, &project)?;
            if let Some(backend) = &backend {
                let backend_audit = checker.check_backend(backend)?;
                self.report.inputs.as_mut().unwrap()["backend_checker_modules"] =
                    json!(backend_audit.modules);
                self.report.backend_theorem_axioms = Some(backend_audit.theorem_axioms);
            }
            self.report.inputs.as_mut().unwrap()["checker_modules"] = json!(audit.modules);
            self.report.inputs.as_mut().unwrap()["translation_checker_modules"] =
                json!(equivalence.modules);
            self.report.used_axioms = Some(
                audit
                    .theorem_axioms
                    .values()
                    .chain(equivalence.theorem_axioms.values())
                    .chain(
                        self.report
                            .backend_theorem_axioms
                            .iter()
                            .flat_map(BTreeMap::values),
                    )
                    .flatten()
                    .cloned()
                    .collect(),
            );
            self.report.translation_theorem_axioms = Some(equivalence.theorem_axioms);
            self.report.theorem_axioms = Some(audit.theorem_axioms);
        }
        if matches!(self.report.command, Action::Suggest) {
            self.report.suggestions = Some(suggest::search(
                checker.as_ref().unwrap(),
                &export,
                snapshot,
                &self.stage.0.join(suggest::DIRECTORY),
            )?);
        }
        let manifest_text = json_text(self.report.inputs.as_ref().unwrap())?;
        self.report.manifest_sha256 = Some(fingerprint::bytes(manifest_text.as_bytes()));
        let artifacts = translation_artifacts
            .into_iter()
            .chain([
                ("Model.lean", export.implementation.model.as_str()),
                ("Obligations.lean", export.obligations.as_str()),
                ("manifest.json", manifest_text.as_str()),
            ])
            .chain(
                c_validation
                    .as_ref()
                    .map(|c| ("Emitted.c", c.source.as_str())),
            );
        let artifacts = artifacts
            .map(|(name, text)| (name, text.as_bytes()))
            .chain(backend.iter().flat_map(backend::Backend::artifacts))
            .chain(
                backend
                    .iter()
                    .map(|backend| (backend::BINARY, backend.bytes.as_slice())),
            );
        for (name, bytes) in artifacts.clone() {
            self.stage_artifact(name, bytes)?;
            self.publish_staged(name)?;
        }
        let search_failure = self
            .report
            .suggestions
            .as_ref()
            .and_then(|suggestions| suggestions.error.as_ref())
            .map(|error| Failure::from(error.clone()));
        self.report.state = match self.report.command {
            Action::Check => State::Verified,
            Action::Export => State::Exported,
            Action::Suggest if search_failure.is_some() => State::Failed,
            Action::Suggest
                if self
                    .report
                    .suggestions
                    .as_ref()
                    .unwrap()
                    .remaining
                    .is_empty() =>
            {
                State::Candidates
            }
            Action::Suggest => State::Incomplete,
        };
        self.write_report(search_failure.as_ref())?;
        if let Some(checker) = checker {
            checker.revalidate()?;
        }
        if let Some((directory, proofs, proof_paths)) = proofs {
            for proof in proofs.inputs {
                if !matches!(read_text(&directory.join(&proof.filename)), Ok((path, text))
                    if path == proof_paths[&proof.filename] && text == proof.text)
                {
                    return Err(format!(
                        "proof input {} changed during verification; retry",
                        proof.filename
                    )
                    .into());
                }
            }
        }
        if fingerprint::file(&executable)? != compiler_digest {
            return Err("Zeo executable changed during verification; retry".into());
        }
        if let (Some(input), Some((laws_path, laws))) = (&self.laws, law_input)
            && !matches!(read_text(input), Ok((path, text)) if path == laws_path && text == laws)
        {
            return Err("law set changed during verification; retry".into());
        }
        request.revalidate(&project_identity, source_laws)?;
        if let Some(c) = &c_validation {
            c.revalidate(self.c_input.as_deref())?;
        }
        if let Some(backend) = &backend {
            backend.revalidate(self.backend_input.as_deref())?;
        }
        for (name, bytes) in artifacts {
            if fingerprint::file(&self.output.join(name))? != fingerprint::bytes(bytes) {
                return Err(format!(
                    "verification artifact {name} changed before publication; retry"
                )
                .into());
            }
        }
        if matches!(self.report.command, Action::Suggest) {
            self.publish_staged(suggest::DIRECTORY)?;
        }
        self.publish_staged("report.json")
    }

    fn publish_report(&self, failure: Option<&Failure>) -> Result<(), Failure> {
        self.write_report(failure)?;
        self.publish_staged("report.json")
    }

    fn write_report(&self, failure: Option<&Failure>) -> Result<(), Failure> {
        #[derive(Serialize)]
        struct ResultReport<'a> {
            #[serde(flatten)]
            report: &'a Report,
            failure: Option<&'a Failure>,
        }
        self.stage_artifact(
            "report.json",
            &json_text(&ResultReport {
                report: &self.report,
                failure,
            })?,
        )
    }

    fn stage_artifact(&self, name: &str, bytes: impl AsRef<[u8]>) -> Result<(), Failure> {
        fs::write(self.stage.0.join(name), bytes)
            .map_err(|error| format!("cannot stage verification artifact {name}: {error}").into())
    }

    fn publish_staged(&self, name: &str) -> Result<(), Failure> {
        fs::rename(self.stage.0.join(name), self.output.join(name))
            .map_err(|error| format!("cannot publish verification artifact {name}: {error}").into())
    }
}

fn read_text(path: &Path) -> std::io::Result<(PathBuf, String)> {
    let path = path.canonicalize()?;
    let text = fs::read_to_string(&path)?;
    Ok((path, text))
}

fn json_text(value: &impl Serialize) -> Result<String, Failure> {
    serde_json::to_string_pretty(value)
        .map(|json| json + "\n")
        .map_err(|error| format!("cannot serialize verification report: {error}").into())
}

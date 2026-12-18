mod lean;

use crate::verification::{Laws, Options, export_laws};
use crate::{Scratch, check, comptime, config, diagnostics::Failure, fingerprint, project};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

const HELP: &str = "zeo verify export INPUT --laws LAWS.toml -o OUT [OPTIONS]
zeo verify check INPUT --laws LAWS.toml --proofs DIR -o OUT [OPTIONS]

Export the checked model and law statements without Lean, or check each law
and precondition witness with pinned Lean. OUT is a dedicated directory.
Options: --target NAME, --profile NAME, --runtime-checks on|off,
--native-target ARCH-OS, --platform PLATFORM.";
const REPORT_SCHEMA: &str = "zeo-verify-report-v1";

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Export,
    Check,
}

struct Args {
    action: Action,
    build: Vec<OsString>,
    output: PathBuf,
    laws: PathBuf,
    proofs: Option<PathBuf>,
}

impl Args {
    fn parse(args: &[OsString]) -> Result<Self, String> {
        let (action, rest) = match args.split_first() {
            Some((action, rest)) if action == "export" => (Action::Export, rest),
            Some((action, rest)) if action == "check" => (Action::Check, rest),
            _ => return Err("expected verify export or verify check".into()),
        };
        let mut build = vec!["build".into()];
        let (mut input, mut output, mut laws, mut proofs) = (None, None, None, None);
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
            if !seen.insert(flag) {
                return Err(format!("duplicate option {flag}"));
            }
            let value = tokens
                .next()
                .filter(|v| !v.to_string_lossy().starts_with('-'));
            let value = value.ok_or_else(|| format!("{flag} requires a value"))?;
            match flag {
                "-o" => output = Some(PathBuf::from(value)),
                "--laws" => laws = Some(PathBuf::from(value)),
                "--proofs" if matches!(action, Action::Check) => {
                    proofs = Some(PathBuf::from(value));
                }
                "--target" | "--profile" | "--runtime-checks" | "--native-target"
                | "--platform" => {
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
        let input = input.ok_or("specify an input file or manifest")?;
        let output = output.ok_or("specify an output directory with -o OUT")?;
        let laws = laws.ok_or("specify a law set with --laws LAWS.toml")?;
        build.extend([input.clone(), "-o".into(), output.clone().into_os_string()]);
        Ok(Self {
            action,
            build,
            output,
            laws,
            proofs,
        })
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Failed,
    Exported,
    Verified,
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    command: Action,
    state: State,
    inputs: Option<Value>,
    dependencies: lean::Dependencies,
    lean: Option<lean::Identity>,
    permitted_axioms: &'static [&'static str],
    used_axioms: Option<BTreeSet<String>>,
    trusted_boundaries: &'static [&'static str],
}

#[derive(Serialize)]
struct OutputManifest<'a> {
    #[serde(flatten)]
    export: &'a crate::verification::Manifest,
    laws: &'a [crate::verification::LawEntry],
    dependencies: &'a lean::Dependencies,
    effective_profile: &'a config::Profile,
    target_name: Option<&'a str>,
    laws_sha256: String,
    obligations_sha256: String,
    zeo_executable_sha256: String,
}

pub(super) struct Verification {
    output: PathBuf,
    stage: Scratch,
    laws: PathBuf,
    proofs: Option<PathBuf>,
    report: Report,
}

pub(super) fn run(args: &[OsString]) -> Result<(), Failure> {
    if matches!(args, [flag] if flag == "--help" || flag == "-h")
        || matches!(args, [action, flag] if (action == "export" || action == "check") && (flag == "--help" || flag == "-h"))
    {
        println!("{HELP}");
        return Ok(());
    }
    let args = Args::parse(args).unwrap_or_else(|error| {
        eprintln!("error: {error}\n\n{HELP}");
        std::process::exit(2);
    });
    let mut verification = Verification::open(args.action, args.output, args.laws, args.proofs)?;
    // Replace the previous report before loading inputs or running the checker.
    verification.publish_report(Some(&Failure::from("verification did not complete")))?;
    let result = super::driver::verify(&args.build, &mut verification);
    verification.report.state = match (&result, args.action) {
        (Ok(()), Action::Export) => State::Exported,
        (Ok(()), Action::Check) => State::Verified,
        (Err(_), _) => State::Failed,
    };
    if let Err(publication) = verification.publish_report(result.as_ref().err()) {
        if let Err(mut failure) = result {
            failure.append(publication);
            return Err(failure);
        }
        return Err(publication);
    }
    result?;
    let status = match args.action {
        Action::Export => "exported (unchecked)",
        Action::Check => "verified",
    };
    println!(
        "{status}: {}",
        verification.output.join("report.json").display()
    );
    Ok(())
}

impl Verification {
    fn open(
        action: Action,
        output: PathBuf,
        laws: PathBuf,
        proofs: Option<PathBuf>,
    ) -> Result<Self, Failure> {
        fs::create_dir_all(&output)
            .map_err(|error| format!("verification output {}: {error}", output.display()))?;
        let stage = output.join(".zeo-verify");
        fs::create_dir(&stage).map_err(|error| {
            format!(
                "cannot create verification workspace {}: {error}",
                stage.display()
            )
        })?;
        let stage = Scratch(stage);
        let report = output.join("report.json");
        let owned = fs::symlink_metadata(&report).is_ok_and(|metadata| metadata.is_file())
            && fs::read(&report)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|report| report["schema"] == REPORT_SCHEMA);
        for entry in
            fs::read_dir(&output).map_err(|error| format!("verification output: {error}"))?
        {
            let entry = entry.map_err(|error| format!("verification output: {error}"))?;
            let name = entry.file_name();
            if name != ".zeo-verify"
                && !(owned
                    && matches!(
                        name.to_str(),
                        Some("Model.lean" | "Obligations.lean" | "manifest.json" | "report.json")
                    ))
            {
                return Err(
                    "verification output must be empty or dedicated to Zeo verification".into(),
                );
            }
        }
        Ok(Self {
            output,
            stage,
            laws,
            proofs,
            report: Report {
                schema: REPORT_SCHEMA,
                command: action,
                state: State::Failed,
                inputs: None,
                dependencies: lean::Dependencies::pinned(),
                lean: None,
                permitted_axioms: lean::PERMITTED_AXIOMS,
                used_axioms: None,
                trusted_boundaries: &[
                    "Zeo project loading, resolution, checking and compile-time evaluation",
                    "Zeo Lean exporter, semantics library and proof validation",
                    "Lean kernel, bundled libraries and trusted elaboration environment",
                    "Native execution additionally relies on C lowering, toolchain, linker, ABI, runtime and execution environment",
                ],
            },
        })
    }

    pub(super) fn scratch(&self) -> &Path {
        &self.stage.0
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
        project: &project::Project,
        program: &check::Program,
        profile: &config::Profile,
        target: Option<&str>,
    ) -> Result<(), Failure> {
        let laws = fs::read_to_string(&self.laws)
            .map_err(|error| format!("cannot read law set {}: {error}", self.laws.display()))?;
        let export = export_laws(
            project,
            program,
            &Laws::parse(&laws)?,
            Options {
                profile: &profile.name,
                runtime_checks: profile.runtime_checks,
            },
        )?;
        let executable =
            std::env::current_exe().map_err(|error| format!("Zeo build identity: {error}"))?;
        let manifest = OutputManifest {
            export: &export.implementation.manifest,
            laws: export.laws(),
            dependencies: &self.report.dependencies,
            effective_profile: profile,
            target_name: target,
            laws_sha256: fingerprint::bytes(laws.as_bytes()),
            obligations_sha256: fingerprint::bytes(export.obligations.as_bytes()),
            zeo_executable_sha256: fingerprint::file(&executable)?,
        };
        self.report.inputs = Some(
            serde_json::to_value(&manifest)
                .map_err(|error| format!("cannot serialize verification manifest: {error}"))?,
        );
        self.publish("Model.lean", &export.implementation.model)?;
        self.publish("Obligations.lean", &export.obligations)?;
        self.publish("manifest.json", &json_text(&manifest)?)?;
        if let Some(directory) = &self.proofs {
            let proofs = export.proofs(directory)?;
            self.report.inputs.as_mut().unwrap()["proofs"] = json!(proofs.inputs.iter().map(|proof| {
                json!({"filename": proof.filename, "sha256": fingerprint::bytes(proof.text.as_bytes())})
            }).collect::<Vec<_>>());
            let stage = self.stage.0.join("lean");
            fs::create_dir(&stage)
                .map_err(|error| format!("cannot create Lean workspace: {error}"))?;
            let checker = lean::Checker::discover(&stage)?;
            self.report.lean = Some(checker.identity.clone());
            self.report.used_axioms = Some(checker.check(&export, &proofs)?);
        }
        Ok(())
    }

    fn publish_report(&self, failure: Option<&Failure>) -> Result<(), Failure> {
        #[derive(Serialize)]
        struct ResultReport<'a> {
            #[serde(flatten)]
            report: &'a Report,
            failure: Option<&'a Failure>,
        }
        self.publish(
            "report.json",
            &json_text(&ResultReport {
                report: &self.report,
                failure,
            })?,
        )
    }

    fn publish(&self, name: &str, text: &str) -> Result<(), Failure> {
        let staged = self.stage.0.join(name);
        fs::write(&staged, text)
            .and_then(|()| fs::rename(&staged, self.output.join(name)))
            .map_err(|error| format!("cannot publish verification artifact {name}: {error}").into())
    }
}

fn json_text(value: &impl Serialize) -> Result<String, Failure> {
    serde_json::to_string_pretty(value)
        .map(|json| json + "\n")
        .map_err(|error| format!("cannot serialize verification report: {error}").into())
}

//! Bind reviewed law inputs to the exported signatures before rendering Lean.

use super::{
    Export, Failure, FunctionEntry, LoopEntry, NAMESPACE, Options, Program, Project, Selector,
    export_implementation, locate, logical_source,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt::Write as _, fs, io, path::Path};

/// A schema-checked law set. Resolve it against a checked project with [`export_laws`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Laws {
    schema: u32,
    law: Vec<Law>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Law {
    id: String,
    source: String,
    function: String,
    parameters: Vec<Argument>,
    result: String,
    mode: LawMode,
    requires: String,
    ensures: String,
    #[serde(rename = "loop")]
    while_loop: Option<LoopClause>,
    recursion: Option<RecursionClause>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecursionClause {
    measure: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoopClause {
    invariant: String,
    measure: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Argument {
    name: String,
    #[serde(rename = "type")]
    ty: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LawMode {
    Conditional,
    Total,
}

impl LawMode {
    fn lean(self) -> &'static str {
        match self {
            Self::Conditional => ".conditional",
            Self::Total => ".total",
        }
    }
}

impl Laws {
    /// Parse law schema 1 and validate names before any proof files are read.
    ///
    /// # Errors
    /// Returns a law diagnostic for malformed TOML, unsupported schema, or invalid laws.
    pub fn parse(text: &str) -> Result<Self, Failure> {
        let mut laws: Self = toml::from_str(text)
            .map_err(|error| Failure::from(format!("invalid laws TOML: {error}")))?;
        if laws.schema != 1 {
            return Err(format!("unsupported law schema {}; expected 1", laws.schema).into());
        }
        if laws.law.is_empty() {
            return Err("declare at least one verification law".into());
        }
        laws.law.sort_by(|a, b| a.id.cmp(&b.id));
        let mut ids = BTreeSet::new();
        for law in &laws.law {
            law.validate()?;
            if !ids.insert(&law.id) {
                return Err(law.error("duplicate law ID"));
            }
        }
        Ok(laws)
    }
}

fn identifier(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
}

fn relative_segments(path: &str) -> bool {
    path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn logical_path(source: &str) -> bool {
    if source.contains('\\')
        || source.chars().any(char::is_control)
        || matches!(source.as_bytes(), [drive, b':', b'/', ..] if drive.is_ascii_alphabetic())
    {
        return false;
    }
    // Read the loader's appended separators from the right. Package names can
    // themselves contain colons, scopes, and other punctuation.
    let Some((package, location)) = source.rsplit_once(':') else {
        return relative_segments(source);
    };
    let Some((package, digest)) = package.rsplit_once(':') else {
        return false;
    };
    let Some((name, revision)) = package.rsplit_once('@') else {
        return false;
    };
    let Some((module, filename)) = location.split_once('/') else {
        return false;
    };
    // Package loader keys include the module separator even for the empty module.
    relative_segments(name)
        && (revision == "editable" || crate::config::version_numbers(revision).is_some())
        && digest.len() == 64
        && digest
            .bytes()
            .all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
        && crate::config::module_path(module).is_ok()
        && !filename.contains('/')
        && !matches!(filename, "" | "." | "..")
}

impl Law {
    fn error(&self, reason: impl std::fmt::Display) -> Failure {
        format!("law {:?}: {reason}", self.id).into()
    }

    fn validate(&self) -> Result<(), Failure> {
        if self.id.len() > 64
            || !self.id.starts_with(|ch: char| ch.is_ascii_lowercase())
            || !self
                .id
                .bytes()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'_')
        {
            return Err(self.error("invalid law ID; expected [a-z][a-z0-9_]{0,63}"));
        }
        if !logical_path(&self.source) || !identifier(&self.function) {
            return Err(self.error("expected a logical source path and plain function name"));
        }
        let mut names = BTreeSet::new();
        for arg in &self.parameters {
            let name = arg.name.as_str();
            if !identifier(name)
                || matches!(
                    name,
                    "_" | "_root_" | "result" | "Zeo" | NAMESPACE | "ZeoLaws" | "ZeoProofs"
                )
            {
                return Err(self.error(format!("invalid or reserved argument name {name:?}")));
            }
            if !names.insert(name) {
                return Err(self.error(format!("duplicate argument name {name:?}")));
            }
        }
        if self.requires.trim().is_empty() || self.ensures.trim().is_empty() {
            return Err(self.error("requires and ensures must each contain a Lean term"));
        }
        if let Some(clause) = &self.while_loop {
            if names.contains("state") {
                return Err(self.error("state is reserved for the loop header binder"));
            }
            if clause.invariant.trim().is_empty() || clause.measure.trim().is_empty() {
                return Err(self.error("loop invariant and measure must each contain a Lean term"));
            }
        }
        if self
            .recursion
            .as_ref()
            .is_some_and(|clause| clause.measure.trim().is_empty())
        {
            return Err(self.error("recursion measure must contain a Lean term"));
        }
        Ok(())
    }

    fn selector(&self) -> Selector {
        Selector::new(&self.source, &self.function)
    }

    fn check_signature(&self, function: &FunctionEntry) -> Result<(), Failure> {
        let expected = function.parameters.len();
        if self.parameters.len() != expected {
            return Err(self.error(format!(
                "signature of {}#{} has {expected} parameters, law declares {}",
                self.source,
                self.function,
                self.parameters.len(),
            )));
        }
        for (position, (arg, param)) in self.parameters.iter().zip(&function.parameters).enumerate()
        {
            if arg.ty != param.ty.zeo {
                return Err(self.error(format!(
                    "signature parameter {} ({}) has checked type {:?}, law declares {:?}",
                    position + 1,
                    arg.name,
                    param.ty.zeo,
                    arg.ty,
                )));
            }
        }
        if self.result != function.result.zeo {
            return Err(self.error(format!(
                "signature result has checked type {:?}, law declares {:?}",
                function.result.zeo, self.result,
            )));
        }
        Ok(())
    }
}

pub struct LawExport {
    /// Write `model` to `Model.lean`.
    pub implementation: Export,
    /// Write to `Obligations.lean`. Imports `Model` and the pinned term elaborator.
    pub obligations: String,
    pub(crate) equivalence: super::Equivalence,
    pub(super) laws: Vec<LawEntry>,
    #[cfg(feature = "host")]
    pub(crate) contracts: Vec<super::contracts::Obligation>,
}

#[derive(Serialize)]
pub struct LawEntry {
    pub id: String,
    pub selector: Selector,
    pub mode: LawMode,
    pub proposition: String,
    pub witness_proposition: String,
    pub theorem: String,
    pub witness_theorem: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) inline: Option<InlineSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loop_proof: Option<CertificateEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recursion_proof: Option<CertificateEntry>,
}

#[derive(Serialize)]
pub(super) struct InlineSource {
    pub(super) name: super::Span,
    pub(super) requires: Option<super::Span>,
    pub(super) ensures: super::Span,
}

#[derive(Serialize)]
pub struct CertificateEntry {
    pub proposition: String,
    pub theorem: String,
}

pub(crate) struct ProofTarget<'a> {
    pub filename: String,
    pub theorem: &'a str,
    pub proposition: &'a str,
}

impl ProofTarget<'_> {
    pub(crate) fn render(&self, out: &mut String, text: &str) {
        let term = term_input(
            &self.filename,
            text.strip_prefix('\u{feff}').unwrap_or(text),
        );
        let _ = writeln!(
            out,
            "theorem {} : _root_.{} :=\n  {term}\n",
            self.theorem, self.proposition
        );
    }
}

pub(crate) const PROOF_HEADER: &str =
    "import Obligations\n\nset_option autoImplicit false\nopen Zeo\n\n";

impl LawEntry {
    fn new(law: &Law) -> Self {
        let id = &law.id;
        Self {
            id: id.clone(),
            selector: law.selector(),
            mode: law.mode,
            proposition: format!("ZeoLaws.law_{id}.property"),
            witness_proposition: format!("ZeoLaws.law_{id}.hasInput"),
            theorem: format!("ZeoProofs.law_{id}.property"),
            witness_theorem: format!("ZeoProofs.law_{id}.hasInput"),
            inline: None,
            loop_proof: law.while_loop.as_ref().map(|_| CertificateEntry {
                proposition: format!("ZeoLaws.law_{id}.loopValid"),
                theorem: format!("ZeoProofs.law_{id}.loopValid"),
            }),
            recursion_proof: law.recursion.as_ref().map(|_| CertificateEntry {
                proposition: format!("ZeoLaws.law_{id}.recursionValid"),
                theorem: format!("ZeoProofs.law_{id}.recursionValid"),
            }),
        }
    }

    pub(crate) fn proof_failure(
        &self,
        project: Option<&Project>,
        filename: &str,
        message: &str,
    ) -> Failure {
        let name = if self.inline.is_some() {
            &self.selector.declaration
        } else {
            &self.id
        };
        let description = format!("law {name:?}: {message}");
        if let (Some(project), Some(source)) = (project, &self.inline) {
            let span = if filename.ends_with(".witness.lean") {
                source.requires.as_ref().unwrap_or(&source.ensures)
            } else if source.requires.is_some() {
                &source.name
            } else {
                &source.ensures
            };
            if let Some(file) = project
                .sources
                .iter()
                .position(|src| super::logical_source(src) == span.source)
            {
                return super::locate(project, file, span.byte_start, description);
            }
        }
        description.into()
    }

    #[cfg(feature = "host")]
    pub(crate) fn is_inline(&self) -> bool {
        self.inline.is_some()
    }

    pub(crate) fn proof_targets(&self) -> impl Iterator<Item = ProofTarget<'_>> {
        self.loop_proof
            .iter()
            .map(|proof| (".loop", proof.theorem.as_str(), proof.proposition.as_str()))
            .chain(self.recursion_proof.iter().map(|proof| {
                (
                    ".recursion",
                    proof.theorem.as_str(),
                    proof.proposition.as_str(),
                )
            }))
            .chain([
                ("", self.theorem.as_str(), self.proposition.as_str()),
                (
                    ".witness",
                    self.witness_theorem.as_str(),
                    self.witness_proposition.as_str(),
                ),
            ])
            .map(|(suffix, theorem, proposition)| ProofTarget {
                filename: format!("law-{}{suffix}.lean", self.id),
                theorem,
                proposition,
            })
    }
}

pub struct ProofExport {
    /// Write to `Proofs.lean`. Imports the generated `Obligations` module.
    pub lean: String,
    /// Retained input bytes (UTF-8), for diagnostics and snapshot fingerprints.
    pub inputs: Vec<ProofInput>,
}

pub struct ProofInput {
    pub filename: String,
    pub text: String,
}

impl LawExport {
    /// The expected proposition and theorem identities, in discovery order.
    #[must_use]
    pub fn laws(&self) -> &[LawEntry] {
        &self.laws
    }

    #[cfg(feature = "host")]
    pub(crate) fn proof_targets(&self) -> impl Iterator<Item = ProofTarget<'_>> {
        self.laws.iter().flat_map(LawEntry::proof_targets).chain(
            self.contracts
                .iter()
                .map(super::contracts::Obligation::target),
        )
    }

    /// Read a proof and precondition witness for every generated law. The returned
    /// source still requires Lean elaboration and a transitive assumption audit.
    ///
    /// # Errors
    /// Returns a diagnostic naming any missing, unreadable or empty proof input.
    pub fn proofs(&self, directory: &Path) -> Result<ProofExport, Failure> {
        self.proofs_with(None, |filename| {
            fs::read_to_string(directory.join(filename))
        })
    }

    pub(crate) fn proofs_with(
        &self,
        project: Option<&Project>,
        mut read: impl FnMut(&str) -> io::Result<String>,
    ) -> Result<ProofExport, Failure> {
        let mut lean = String::from(PROOF_HEADER);
        let mut inputs = Vec::new();
        for law in &self.laws {
            for target in law.proof_targets() {
                let filename = &target.filename;
                let text = read(filename).map_err(|error| {
                    law.proof_failure(
                        project,
                        filename,
                        &format!("cannot read proof {filename}: {error}"),
                    )
                })?;
                if text.trim().is_empty() {
                    return Err(law.proof_failure(
                        project,
                        filename,
                        &format!("empty proof {filename}"),
                    ));
                }
                target.render(&mut lean, &text);
                inputs.push(ProofInput {
                    filename: target.filename,
                    text,
                });
            }
        }
        #[cfg(feature = "host")]
        for contract in &self.contracts {
            let target = contract.target();
            let text = read(&target.filename).map_err(|error| {
                contract.proof_input_failure(
                    project,
                    &format!("cannot read proof {}: {error}", target.filename),
                )
            })?;
            if text.trim().is_empty() {
                return Err(contract
                    .proof_input_failure(project, &format!("empty proof {}", target.filename)));
            }
            target.render(&mut lean, &text);
            inputs.push(ProofInput {
                filename: target.filename,
                text,
            });
        }
        Ok(ProofExport { lean, inputs })
    }
}

/// Export checked implementations and typed law obligations without reading proofs or invoking Lean.
///
/// # Errors
/// Returns the checked export diagnostic for an unresolved or unsupported root or
/// a law diagnostic for a mismatched signature.
pub fn export_laws(
    project: &Project,
    program: &Program,
    laws: &Laws,
    options: Options<'_>,
) -> Result<LawExport, Failure> {
    let roots: Vec<_> = laws.law.iter().map(Law::selector).collect();
    let implementation = export_implementation(project, program, &roots, options, true)?;
    let mut obligations = String::from(
        "import Model\nimport Zeo.LawInput\n\nset_option autoImplicit false\nopen Zeo\n\n",
    );
    let mut entries = Vec::new();
    for law in &laws.law {
        let entry = LawEntry::new(law);
        let function = implementation
            .manifest
            .function(&entry.selector)
            .ok_or_else(|| {
                law.error(format!(
                    "unresolved exported root {}#{}",
                    law.source, law.function
                ))
            })?;
        law.check_signature(function)?;
        match (&law.while_loop, &function.while_loop) {
            (None, Some(loop_entry)) => {
                let file = project
                    .sources
                    .iter()
                    .position(|source| logical_source(source) == law.source)
                    .expect("resolved function source");
                return Err(locate(
                    project,
                    file,
                    loop_entry.condition_offset,
                    format!(
                        "law {:?}: while loop requires a [law.loop] invariant and measure",
                        law.id
                    ),
                ));
            }
            (Some(_), None) => return Err(law.error("[law.loop] requires a checked while loop")),
            _ => {}
        }
        match (&law.recursion, &function.recursion) {
            (None, Some(recursion)) => {
                let file = program.functions[function.checked_index].file;
                return Err(locate(
                    project,
                    file,
                    recursion.call_offsets[0],
                    format!(
                        "law {:?}: direct recursion requires a [law.recursion] measure",
                        law.id
                    ),
                ));
            }
            (Some(_), None) => {
                return Err(law.error("[law.recursion] requires a checked self call"));
            }
            _ => {}
        }
        render_law(&mut obligations, law, function, &entry);
        entries.push(entry);
    }
    let equivalence = super::equivalence::generate(program, &implementation.manifest.functions);
    Ok(LawExport {
        implementation,
        obligations,
        equivalence,
        laws: entries,
        #[cfg(feature = "host")]
        contracts: Vec::new(),
    })
}

fn render_law(out: &mut String, law: &Law, function: &FunctionEntry, entry: &LawEntry) {
    // Keep the clauses' binder scope independent of the argument packaging and
    // place all type expressions outside the scope of user-chosen names.
    let namespace = format!("ZeoLaws.law_{}", law.id);
    let mut binders = String::new();
    let mut domain = String::new();
    let mut types = Vec::new();
    for (arg, param) in law.parameters.iter().zip(&function.parameters) {
        let _ = write!(binders, "{} ", arg.name);
        let _ = write!(domain, "({}) → ", param.ty.lean);
        types.push(param.ty.lean.as_str());
    }
    let pre = term_input(&format!("law {} requires", law.id), &law.requires);
    let post = term_input(&format!("law {} ensures", law.id), &law.ensures);
    let pre_lambda = if binders.is_empty() {
        String::new()
    } else {
        format!("fun {binders}=> ")
    };
    let result = &function.result.lean;
    let args_type = if types.is_empty() {
        "Unit".into()
    } else {
        types.join(" × ")
    };
    let mut args = String::new();
    if types.len() == 1 {
        args.push_str(" args");
    }
    if types.len() > 1 {
        let mut tail = String::from("args");
        for _ in 1..types.len() {
            let _ = write!(args, " {tail}.1");
            tail.push_str(".2");
        }
        let _ = write!(args, " {tail}");
    }
    let implementation = &function.lean_name;
    let mode = law.mode.lean();
    let packaged = if types.is_empty() { "_args" } else { "args" };
    let precondition = format!("fun ({packaged} : {args_type}) => _root_.{namespace}.pre{args}");
    let witness = if types.is_empty() {
        format!("_root_.{namespace}.pre")
    } else {
        format!("Zeo.Law.HasInput ({precondition})")
    };
    let _ = writeln!(
        out,
        "\
def {namespace}.pre : {domain}Prop :=
  {pre_lambda}{pre}

def {namespace}.post : {domain}({result}) → Prop :=
  fun {binders}result => {post}
"
    );
    if let (Some(clause), Some(loop_entry), Some(proof)) =
        (&law.while_loop, &function.while_loop, &entry.loop_proof)
    {
        render_loop(
            out,
            &namespace,
            &binders,
            &domain,
            &args_type,
            &args,
            &precondition,
            law,
            function,
            clause,
            loop_entry,
            proof,
        );
    } else if let (Some(clause), Some(proof)) = (&law.recursion, &entry.recursion_proof) {
        let measure = term_input(
            &format!("law {} recursion measure", law.id),
            &clause.measure,
        );
        let _ = writeln!(
            out,
            "\
def {namespace}.measure : {domain}Nat :=
  {pre_lambda}{measure}

def {namespace}.body ({packaged} : {args_type}) : Zeo.Recursion.Step ({args_type}) ({result}) ({result}) :=
  _root_.{implementation}{args}

def {valid} : Prop :=
  Zeo.Recursion.Valid _root_.{namespace}.body ({precondition})
    (fun ({packaged} : {args_type}) => _root_.{namespace}.measure{args})

def {property} : Prop :=
  Zeo.Recursion.Satisfies {mode} _root_.{namespace}.body
    ({precondition})
    (fun ({packaged} : {args_type}) result => _root_.{namespace}.post{args} result)
",
            valid = proof.proposition,
            property = entry.proposition,
        );
    } else {
        let _ = writeln!(
            out,
            "\
def {namespace}.run ({packaged} : {args_type}) : Zeo.Outcome ({result}) :=
  _root_.{implementation}{args}

def {property} : Prop :=
  Zeo.Law.Satisfies {mode} _root_.{namespace}.run
    ({precondition})
    (fun ({packaged} : {args_type}) result => _root_.{namespace}.post{args} result)
",
            property = entry.proposition,
        );
    }
    let _ = writeln!(
        out,
        "def {} : Prop :=\n  {witness}\n",
        entry.witness_proposition
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "share the same parameter packaging as the law"
)]
fn render_loop(
    out: &mut String,
    namespace: &str,
    binders: &str,
    domain: &str,
    args_type: &str,
    args: &str,
    precondition: &str,
    law: &Law,
    function: &FunctionEntry,
    clause: &LoopClause,
    loop_entry: &LoopEntry,
    proof: &CertificateEntry,
) {
    let invariant = term_input(&format!("law {} loop invariant", law.id), &clause.invariant);
    let measure = term_input(&format!("law {} loop measure", law.id), &clause.measure);
    let result = &function.result.lean;
    let mode = law.mode.lean();
    let id = &law.id;
    let _ = writeln!(
        out,
        "\
def {namespace}.invariant : {domain}{header} → Prop :=
  fun {binders}state => {invariant}

def {namespace}.measure : {domain}{header} → Nat :=
  fun {binders}state => {measure}

def {namespace}.plan : Zeo.Loop.Plan ({args_type}) {header} {exit} ({result}) where
  start := fun {packaged} => _root_.{implementation}{args}
  step := _root_.{step}
  finish := _root_.{finish}

def {valid} : Prop :=
  Zeo.Loop.Valid _root_.{namespace}.plan ({precondition})
    (fun {packaged} state => _root_.{namespace}.invariant{args} state)
    (fun {packaged} state => _root_.{namespace}.measure{args} state)

def ZeoLaws.law_{id}.property : Prop :=
  Zeo.Loop.Satisfies {mode} _root_.{namespace}.plan ({precondition})
    (fun {packaged} result => _root_.{namespace}.post{args} result)
",
        header = loop_entry.header_type,
        exit = loop_entry.exit_type,
        implementation = function.lean_name,
        step = loop_entry.step,
        finish = loop_entry.finish,
        valid = proof.proposition,
        packaged = if args.is_empty() { "_args" } else { "args" },
    );
}

fn term_input(label: &str, text: &str) -> String {
    format!("zeo_law_term% {} {}", lean_string(label), lean_string(text))
}

fn lean_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            ch if ch.is_ascii_control() => {
                let _ = write!(quoted, "\\x{:02x}", u32::from(ch));
            }
            ch => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

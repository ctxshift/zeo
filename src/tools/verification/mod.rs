//! Deterministic, opt-in Lean export from the final checked program.
mod closure;
#[cfg(feature = "host")]
mod contracts;
mod emit;
mod equivalence;
#[cfg(feature = "host")]
mod inline_laws;
mod integer;
mod laws;
mod lift;
#[cfg(feature = "host")]
pub(crate) mod native_c;
#[cfg(test)]
mod tests;

pub use crate::{check::Program, diagnostics::Failure, project::Project};
#[cfg(feature = "host")]
pub(crate) use contracts::{Obligation as ContractObligation, export_contracts};
pub(crate) use equivalence::{Covered, Equivalence, Uncovered};
#[cfg(feature = "host")]
pub(crate) use inline_laws::export_inline_laws;
pub use laws::{LawEntry, LawExport, LawMode, Laws, ProofExport, ProofInput, export_laws};
pub(crate) use laws::{PROOF_HEADER, ProofTarget};

use crate::{fingerprint, syntax};
use serde::Serialize;
use std::{fmt::Write as _, path::Path};

const NAMESPACE: &str = "ZeoGenerated";

/// Selects a plain declaration by logical source identity and declaration name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Selector {
    pub source: String,
    pub declaration: String,
}

impl Selector {
    #[must_use]
    pub fn new(source: impl Into<String>, declaration: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            declaration: declaration.into(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Options<'a> {
    pub profile: &'a str,
    pub runtime_checks: bool,
}

pub struct Export {
    pub model: String,
    pub manifest: Manifest,
}

#[derive(Serialize)]
pub struct Manifest {
    pub schema: &'static str,
    pub state: &'static str,
    pub roots: Vec<Selector>,
    pub sources: Vec<SourceInput>,
    pub functions: Vec<FunctionEntry>,
    pub types: Vec<TypeEntry>,
    pub configuration: Configuration,
    pub model_sha256: String,
}

impl Manifest {
    /// # Errors
    /// Returns a serialization error if the manifest cannot be encoded as JSON.
    pub fn json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self).map(|text| text + "\n")
    }

    #[must_use]
    pub fn function(&self, selector: &Selector) -> Option<&FunctionEntry> {
        self.functions
            .iter()
            .find(|entry| &entry.selector == selector)
    }
}

#[derive(Serialize)]
pub struct SourceInput {
    pub logical: String,
    pub sha256: String,
}

#[derive(Serialize)]
pub struct Configuration {
    pub zeo_version: &'static str,
    pub target: String,
    pub target_kind: crate::config::ArtifactKind,
    pub profile: String,
    pub runtime_checks: bool,
    pub settings: crate::comptime::config::Settings,
}

#[derive(Clone, Serialize)]
pub struct Span {
    pub source: String,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Serialize)]
pub struct FunctionEntry {
    pub selector: Selector,
    pub span: Span,
    pub checked_index: usize,
    pub checked_symbol: String,
    pub lean_name: String,
    pub parameters: Vec<Parameter>,
    pub result: TypeRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub while_loop: Option<LoopEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recursion: Option<RecursionEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub local_borrows: Vec<LocalBorrow>,
}

#[derive(Clone, Copy, Serialize)]
pub struct LocalBorrow {
    pub binding: usize,
    pub owner: usize,
    pub exclusive: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<usize>,
}

#[derive(Serialize)]
pub struct RecursionEntry {
    pub call_offsets: Vec<usize>,
    pub stack_assumption: &'static str,
}

#[derive(Serialize)]
pub struct LoopEntry {
    pub condition_offset: usize,
    pub header_type: String,
    pub exit_type: String,
    pub header_slots: Vec<LoopSlot>,
    pub exit_slots: Vec<LoopSlot>,
    pub step: String,
    pub finish: String,
}

#[derive(Serialize)]
pub struct LoopSlot {
    pub binding: usize,
    pub field_path: Vec<usize>,
    pub lean_name: String,
    pub ty: TypeRef,
}

#[derive(Serialize)]
pub struct Parameter {
    pub name: String,
    pub binding: usize,
    pub ty: TypeRef,
}

#[derive(Clone, Serialize)]
pub struct TypeRef {
    /// The type grammar shared with law signatures.
    pub zeo: String,
    pub lean: String,
}

#[derive(Serialize)]
pub struct TypeEntry {
    pub checked_key: String,
    pub ty: TypeRef,
    pub span: Option<Span>,
    pub shape: TypeShape,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeShape {
    Record {
        fields: Vec<FieldEntry>,
    },
    Enum {
        variants: Vec<VariantEntry>,
    },
    Option {
        element: TypeRef,
    },
    Array {
        element: TypeRef,
        length: usize,
    },
    ReadOnlySlice {
        element: TypeRef,
        input_assumption: &'static str,
    },
    VariantPayload {
        fields: Vec<FieldEntry>,
    },
}

#[derive(Serialize)]
pub struct FieldEntry {
    pub name: String,
    pub lean_name: String,
    pub ty: TypeRef,
}

#[derive(Serialize)]
pub struct VariantEntry {
    pub name: String,
    pub lean_name: String,
    pub payload: Option<TypeRef>,
}

/// Export the selected declarations and their checked dependency closure.
///
/// Pass the resolved project with the corresponding final result of
/// [check][crate::check::check]. The caller owns loading, effective profile
/// selection and artifact publication. The exporter neither runs Lean nor
/// accesses the filesystem.
///
/// # Errors
/// Returns a diagnostic for invalid configuration or selectors and for
/// unsupported or unresolved reachable checked constructs.
pub fn export(
    project: &Project,
    program: &Program,
    roots: &[Selector],
    options: Options<'_>,
) -> Result<Export, Failure> {
    export_implementation(project, program, roots, options, false)
}

fn export_implementation(
    project: &Project,
    program: &Program,
    roots: &[Selector],
    options: Options<'_>,
    with_laws: bool,
) -> Result<Export, Failure> {
    let (roots, closure) = resolve_export(project, program, roots, options, with_laws)?;
    let (model, loops) = emit::model(&closure)?;
    Ok(render_export(&closure, roots, options, model, loops))
}

fn resolve_export<'a>(
    project: &'a Project,
    program: &'a Program,
    roots: &[Selector],
    options: Options<'_>,
    with_laws: bool,
) -> Result<(Vec<Selector>, closure::Closure<'a>), Failure> {
    let host = (std::env::consts::ARCH, std::env::consts::OS);
    if project.settings.effective_native_target() != Some(host)
        || u32::from(project.settings.pointer_bits) != usize::BITS
    {
        return Err("Lean export requires the hosted native target and its pointer width".into());
    }
    if !options.runtime_checks {
        return Err("Lean export requires runtime checks to be enabled".into());
    }
    if roots.is_empty() {
        return Err("select at least one Zeo declaration to export".into());
    }
    let mut roots = roots.to_vec();
    roots.sort();
    roots.dedup();
    let closure = closure::Closure::resolve(project, program, &roots)?;
    if !with_laws && let Some((&index, offsets)) = closure.recursive_calls.iter().next() {
        return Err(locate(
            project,
            program.functions[index].file,
            *offsets.first().expect("checked recursive call"),
            "direct recursion requires a [law.recursion] measure".into(),
        ));
    }
    Ok((roots, closure))
}

fn render_export(
    closure: &closure::Closure<'_>,
    roots: Vec<Selector>,
    options: Options<'_>,
    model: String,
    mut loops: std::collections::BTreeMap<usize, LoopEntry>,
) -> Export {
    let project = closure.project;
    let host = (std::env::consts::ARCH, std::env::consts::OS);
    let mut functions = closure.function_entries();
    for function in &mut functions {
        function.while_loop = loops.remove(&function.checked_index);
    }
    let mut sources = project
        .sources
        .iter()
        .map(|source| SourceInput {
            logical: logical_source(source).into(),
            sha256: fingerprint::bytes(source.text.as_bytes()),
        })
        .collect::<Vec<_>>();
    sources.sort_by(|a, b| a.logical.cmp(&b.logical).then(a.sha256.cmp(&b.sha256)));
    Export {
        manifest: Manifest {
            schema: "zeo-lean-export-v2",
            state: "exported",
            roots,
            sources,
            functions,
            types: closure.type_entries(),
            configuration: Configuration {
                zeo_version: env!("CARGO_PKG_VERSION"),
                target: format!("{}-{}", host.0, host.1),
                target_kind: project.kind,
                profile: options.profile.into(),
                runtime_checks: options.runtime_checks,
                settings: project.settings.clone(),
            },
            model_sha256: fingerprint::bytes(model.as_bytes()),
        },
        model,
    }
}

fn declaration_name(prefix: &str, selector: &Selector) -> String {
    let mut name = format!("{NAMESPACE}.{prefix}_");
    for part in [&selector.source, &selector.declaration] {
        for byte in part.bytes() {
            let _ = write!(name, "{byte:02x}");
        }
        name.push('_');
    }
    name
}

fn span(project: &Project, file: usize, token: &syntax::Token) -> Span {
    Span {
        source: logical_source(&project.sources[file]).into(),
        byte_start: token.offset,
        byte_end: token.end,
    }
}

fn logical_source(source: &crate::project::Source) -> &str {
    // Unpackaged root modules have an empty module key in the project loader.
    source.logical.strip_prefix('/').unwrap_or(&source.logical)
}

fn locate(project: &Project, file: usize, offset: usize, message: String) -> Failure {
    let diagnostic = syntax::Diagnostic::new(offset, message);
    project.sources.get(file).map_or_else(
        || Failure::from("unresolved checked source during Lean export"),
        |source| Failure::source(diagnostic, Path::new(logical_source(source)), &source.text),
    )
}

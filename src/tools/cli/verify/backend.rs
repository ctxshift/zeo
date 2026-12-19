use crate::{
    check::{Expression, ExpressionKind, Function, Program, ReturnMode, Statement, Type},
    diagnostics::Failure,
    fingerprint,
    verification::{Manifest, ProofTarget, Selector},
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
};

pub(super) const BINARY: &str = "Function.x64.bin";
pub(super) const MACHINE: &str = "X64Machine";
pub(super) const OBLIGATIONS: &str = "Backend";
pub(super) const PROOFS: &str = "BackendProofs";
const MACHINE_SOURCE: &str = include_str!("../../../../verification/lean/Zeo/X64.lean");
const PROOF_SOURCE: &str = "import Backend

theorem ZeoBackend.encoding : ZeoBackend.Encoding := by rfl

theorem ZeoBackend.preservation : ZeoBackend.Preservation := by
  intro ecx eax
  change Zeo.X64.execute ecx ZeoBackend.artifact eax = some (Zeo.X64.eval ecx ZeoBackend.body)
  rw [show ZeoBackend.artifact = Zeo.X64.compile ZeoBackend.body from ZeoBackend.encoding]
  exact Zeo.X64.preserves ZeoBackend.body ecx eax
";
const MAX_OPERATORS: usize = 64;
const MAX_BYTES: usize = 5 + 5 * MAX_OPERATORS + 1;
const OUTSIDE: &str = "x86-64 backend supports only a pure fn(u32) -> u32 with one ordinary return of its argument or a literal, followed by at most 64 bitwise operations with right-hand literals";

pub(super) struct Backend {
    pub(super) bytes: Vec<u8>,
    pub(super) evidence: Evidence,
    obligations: String,
    supplied_path: Option<PathBuf>,
}

#[derive(Serialize)]
pub(super) struct Evidence {
    schema: &'static str,
    target: &'static str,
    calling_convention: &'static str,
    function: Selector,
    checked_index: usize,
    checked_function_sha256: String,
    input_bits: u32,
    artifact_bytes: usize,
    artifact_sha256: BTreeMap<&'static str, String>,
    trusted_boundaries: &'static [&'static str],
}

impl Backend {
    pub(super) fn lower(
        program: &Program,
        manifest: &Manifest,
        input: Option<&Path>,
    ) -> Result<Self, Failure> {
        let [root] = manifest.roots.as_slice() else {
            return Err("x86-64 backend requires exactly one distinct law root".into());
        };
        let entry = manifest.function(root).expect("exported root");
        let function = &program.functions[entry.checked_index];
        let (body, generated) = lower(function)
            .map_err(|reason| format!("{}#{}: {reason}", root.source, root.declaration))?;
        let (supplied_path, bytes) = if let Some(path) = input {
            let (path, bytes) = read_artifact(path)?;
            (Some(path), bytes)
        } else {
            (None, generated)
        };
        let encoded = bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let obligations = format!(
            "import {MACHINE}\n\nnamespace ZeoBackend\nopen Zeo.X64\n\n\
             def body : Expr := {body}\n\
             def artifact : List Byte := [{encoded}]\n\n\
             def Encoding : Prop := artifact = compile body\n\
             def Preservation : Prop := ∀ ecx eax : Word, execute ecx artifact eax = some (eval ecx body)\n\n\
             end ZeoBackend\n"
        );
        let mut backend = Self {
            evidence: Evidence {
                schema: "zeo-x86-64-leaf-preservation-v1",
                target: "x86-64-long-mode",
                calling_convention: "u32 in ECX, u32 out in EAX, near RET",
                function: root.clone(),
                checked_index: entry.checked_index,
                checked_function_sha256: fingerprint::bytes(
                    &serde_json::to_vec(function).map_err(|error| error.to_string())?,
                ),
                input_bits: u32::BITS,
                artifact_bytes: bytes.len(),
                artifact_sha256: BTreeMap::from([(BINARY, fingerprint::bytes(&bytes))]),
                trusted_boundaries: &[
                    "Final Zeo checked program, fragment admission and literal and byte serialization",
                    "Model of x86-64 instruction decoding, effects and leaf return convention",
                    "Pinned Lean kernel, libraries, trusted elaboration environment and dependency audit",
                    "Exact byte loading, caller and stack setup, processor and execution environment",
                ],
            },
            bytes,
            obligations,
            supplied_path,
        };
        let lean_digests = backend
            .artifacts()
            .map(|(file, text)| (file, fingerprint::bytes(text)));
        backend.evidence.artifact_sha256.extend(lean_digests);
        Ok(backend)
    }

    pub(super) fn modules(&self) -> [(&'static str, &str); 3] {
        [
            (MACHINE, MACHINE_SOURCE),
            (OBLIGATIONS, &self.obligations),
            (PROOFS, PROOF_SOURCE),
        ]
    }

    pub(super) fn artifacts(&self) -> [(&'static str, &[u8]); 3] {
        [
            ("X64Machine.lean", MACHINE_SOURCE.as_bytes()),
            ("Backend.lean", self.obligations.as_bytes()),
            ("BackendProofs.lean", PROOF_SOURCE.as_bytes()),
        ]
    }

    pub(super) fn revalidate(&self, input: Option<&Path>) -> Result<(), Failure> {
        if let Some(input) = input
            && !matches!(read_artifact(input), Ok((path, bytes))
                if Some(&path) == self.supplied_path.as_ref() && bytes == self.bytes)
        {
            return Err("backend input changed during verification; retry".into());
        }
        Ok(())
    }
}

pub(super) fn targets() -> impl Iterator<Item = ProofTarget<'static>> {
    [
        ("ZeoBackend.encoding", "ZeoBackend.Encoding"),
        ("ZeoBackend.preservation", "ZeoBackend.Preservation"),
    ]
    .into_iter()
    .map(|(theorem, proposition)| ProofTarget {
        filename: "BackendProofs.lean".into(),
        theorem,
        proposition,
    })
}

fn read_artifact(path: &Path) -> Result<(PathBuf, Vec<u8>), Failure> {
    let read = || -> std::io::Result<_> {
        let resolved = path.canonicalize()?;
        if !resolved.metadata()?.is_file() {
            return Err(std::io::Error::other("expected a regular file"));
        }
        let mut bytes = Vec::new();
        File::open(&resolved)?
            .take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        Ok((resolved, bytes))
    };
    let (resolved, bytes) =
        read().map_err(|error| format!("cannot read backend input {}: {error}", path.display()))?;
    if bytes.len() > MAX_BYTES {
        return Err(format!("backend input exceeds {MAX_BYTES} bytes").into());
    }
    Ok((resolved, bytes))
}

fn is_u32(ty: Type) -> bool {
    matches!(ty, Type::Integer(word) if word.bits == 32 && !word.signed && !word.index)
}

fn lower(function: &Function) -> Result<(String, Vec<u8>), &'static str> {
    let (
        [(parameter, ty)],
        [
            Statement::Return {
                value: Some(value),
                cleanup,
                mode: ReturnMode::Ordinary,
            },
        ],
    ) = (function.parameters.as_slice(), function.body.as_slice())
    else {
        return Err(OUTSIDE);
    };
    if !is_u32(*ty)
        || !is_u32(function.result)
        || function.boundary.is_some()
        || function.task.is_some()
        || function.inline
        || !cleanup.normal.is_empty()
        || !cleanup.error.is_empty()
    {
        return Err(OUTSIDE);
    }
    let mut bytes = Vec::new();
    let body = lower_expression(value, *parameter, MAX_OPERATORS, &mut bytes)?;
    bytes.push(0xc3);
    Ok((body, bytes))
}

fn literal(expression: &Expression) -> Result<u32, &'static str> {
    if is_u32(expression.ty)
        && let ExpressionKind::Integer(text) = &expression.kind
    {
        return text.parse().map_err(|_| OUTSIDE);
    }
    Err(OUTSIDE)
}

fn lower_expression(
    expression: &Expression,
    parameter: usize,
    remaining: usize,
    bytes: &mut Vec<u8>,
) -> Result<String, &'static str> {
    if !is_u32(expression.ty) {
        return Err(OUTSIDE);
    }
    match &expression.kind {
        ExpressionKind::Local(id) if *id == parameter => {
            bytes.extend([0x89, 0xc8]);
            Ok(".argument".into())
        }
        ExpressionKind::Integer(_) => {
            let value = literal(expression)?;
            bytes.push(0xb8);
            bytes.extend(value.to_le_bytes());
            Ok(format!("(.literal {value})"))
        }
        ExpressionKind::Binary(op, left, right) if remaining > 0 => {
            let (name, opcode) = match op.as_str() {
                "&" => ("andImm", 0x25),
                "|" => ("orImm", 0x0d),
                "^" => ("xorImm", 0x35),
                _ => return Err(OUTSIDE),
            };
            let right = literal(right)?;
            let left = lower_expression(left, parameter, remaining - 1, bytes)?;
            bytes.push(opcode);
            bytes.extend(right.to_le_bytes());
            Ok(format!("(.{name} {left} {right})"))
        }
        _ => Err(OUTSIDE),
    }
}

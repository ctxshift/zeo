//! Exhaustive comparison of selected checked functions with the hosted C artifact.
mod ir;
mod machine;
mod syntax;
#[cfg(test)]
mod tests;

use super::{FunctionEntry, Selector, Uncovered};
use crate::{check::Program, diagnostics::Failure, fingerprint};
use serde::Serialize;

const INPUT_BITS: u8 = 8;
const MAX_BODY_TOKENS: usize = 2048;

// These fingerprints pin the complete reviewed preprocessor/runtime envelope,
// up to (and excluding) ZEO_EXPORT. The two forms differ in panic locations.
const ENVELOPES: [&str; 2] = [
    "243cf698aece498d2d9d8fbf17f55c091976c02765412dde6dcba5a343f852f7",
    "1c5f9aa38066d50c5ff169cacfa9c100f59faed3f66a4305744b63ca18ce68e9",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trap {
    Overflow,
    DivisionByZero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Trap(Trap),
    Undefined(&'static str),
    OutsideModel(&'static str),
}

type Eval<T> = Result<T, Fault>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl Op {
    fn parse(token: &str) -> Option<Self> {
        Some(match token {
            "+" => Self::Add,
            "-" => Self::Sub,
            "*" => Self::Mul,
            "/" => Self::Div,
            "%" => Self::Rem,
            "==" => Self::Eq,
            "!=" => Self::Ne,
            "<" => Self::Lt,
            "<=" => Self::Le,
            ">" => Self::Gt,
            ">=" => Self::Ge,
            "&&" => Self::And,
            "||" => Self::Or,
            _ => return None,
        })
    }

    fn compare(self, a: i128, b: i128) -> Option<i128> {
        Some(i128::from(match self {
            Self::Eq => a == b,
            Self::Ne => a != b,
            Self::Lt => a < b,
            Self::Le => a <= b,
            Self::Gt => a > b,
            Self::Ge => a >= b,
            _ => return None,
        }))
    }

    fn skips_rhs(self, left: i128) -> bool {
        (self == Self::And && left == 0) || (self == Self::Or && left != 0)
    }
}

#[derive(Serialize)]
pub(crate) struct Evidence {
    schema: &'static str,
    artifact: &'static str,
    c_sha256: String,
    runtime_envelope_sha256: String,
    c_abi: &'static str,
    covered: Vec<Covered>,
    uncovered: Vec<Uncovered>,
    trusted_boundaries: &'static [&'static str],
}

#[derive(Serialize)]
struct Covered {
    function: Selector,
    checked_index: usize,
    c_symbol: String,
    checked_function_sha256: String,
    input_bits: u8,
    inputs_checked: usize,
}

pub(crate) fn validate(
    program: &Program,
    entries: &[FunctionEntry],
    c: &str,
) -> Result<Evidence, Failure> {
    let (envelope, definitions) = c
        .split_once("#define ZEO_EXPORT\n")
        .ok_or("C validation requires the pilot runtime prelude")?;
    let envelope = fingerprint::bytes(envelope.replace("\r\n", "\n").as_bytes());
    if !ENVELOPES.contains(&envelope.as_str()) {
        return Err("C validation runtime envelope differs from the reviewed C subset".into());
    }
    let tokens = syntax::tokens(definitions).map_err(c_error)?;
    let definitions = syntax::Definitions::new(&tokens).map_err(c_error)?;
    let mut covered = Vec::new();
    let mut uncovered = Vec::new();
    for entry in entries {
        let function = &program.functions[entry.checked_index];
        let domain = match ir::admit(function) {
            Ok(domain) => domain,
            Err(reason) => {
                uncovered.push(Uncovered {
                    function: entry.selector.clone(),
                    reason: reason.into(),
                });
                continue;
            }
        };
        let label = format!("{}#{}", entry.selector.source, entry.selector.declaration);
        let body = definitions
            .function(&function.symbol)
            .and_then(syntax::parse)
            .map_err(|reason| format!("C validation of {label}: {reason}"))?;
        let (result, parameters) = domain.c_signature();
        if body.result != result || body.parameters != parameters {
            return Err(format!("C validation of {label}: signature mismatch").into());
        }
        let inputs_checked = 1 << domain.bits;
        for ordinal in 0..inputs_checked {
            let inputs = domain.input(ordinal);
            let expected = ir::run(function, &inputs);
            let observed = machine::run(&body, &inputs);
            if matches!(observed, Err(Fault::Undefined(_) | Fault::OutsideModel(_))) {
                return Err(
                    format!("C validation of {label}: {observed:?} for input {inputs:?}").into(),
                );
            }
            if observed != expected {
                return Err(format!(
                    "C validation of {label}: outcome mismatch for input {inputs:?} (IR {expected:?}, C {observed:?})"
                )
                .into());
            }
        }
        covered.push(Covered {
            function: entry.selector.clone(),
            checked_index: entry.checked_index,
            c_symbol: function.symbol.clone(),
            checked_function_sha256: fingerprint::bytes(
                &serde_json::to_vec(function).map_err(|error| error.to_string())?,
            ),
            input_bits: domain.bits,
            inputs_checked,
        });
    }
    Ok(Evidence {
        schema: "zeo-c-equivalence-v1",
        artifact: "Emitted.c",
        c_sha256: fingerprint::bytes(c.as_bytes()),
        runtime_envelope_sha256: envelope,
        c_abi: "hosted C11, 8-bit bytes, 32-bit int, two's complement, exact stdint types",
        covered,
        uncovered,
        trusted_boundaries: &[
            "Final Zeo checked program and independent scalar IR interpreter",
            "C subset parser, evaluator, and reviewed runtime helper contracts",
            "Hosted C preprocessing environment, standard headers and ABI",
            "Native compilation, linking and execution",
        ],
    })
}

fn c_error(reason: &str) -> Failure {
    format!("C validation: {reason}").into()
}

//! Serialize scalar checked IR for an independent interpreter. Only the
//! identities of exported definitions cross over from the Lean emitter.
use super::{FunctionEntry, Program, ProofTarget, Selector};
use crate::check::{
    Arm, ExprBlock, Expression, ExpressionKind as E, ReturnMode, Statement as S, Type,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

const INPUT_BITS: usize = 8;
const BODY_NODES: usize = 192;

pub(crate) struct Equivalence {
    pub ir: String,
    pub obligations: String,
    pub proofs: String,
    pub covered: Vec<Covered>,
    pub uncovered: Vec<Uncovered>,
}

#[derive(Serialize)]
pub(crate) struct Covered {
    function: Selector,
    input_bits: usize,
    proposition: String,
    theorem: String,
}

#[derive(Serialize)]
pub(crate) struct Uncovered {
    pub(super) function: Selector,
    pub(super) reason: String,
}

impl Equivalence {
    pub(crate) fn targets(&self) -> impl Iterator<Item = ProofTarget<'_>> {
        self.covered.iter().map(|entry| ProofTarget {
            filename: String::new(),
            proposition: &entry.proposition,
            theorem: &entry.theorem,
        })
    }
}

struct Body {
    code: String,
    nodes: usize,
    input_bits: usize,
    calls: BTreeSet<usize>,
}

pub(super) fn generate(program: &Program, entries: &[FunctionEntry]) -> Equivalence {
    let mut accepted = BTreeMap::new();
    let mut uncovered = Vec::new();
    for entry in entries {
        let index = entry.checked_index;
        let body = if entry.local_borrows.is_empty() {
            serialize(&program.functions[index])
        } else {
            Err(
                "local borrow and owned storage effects are outside scalar translation coverage"
                    .into(),
            )
        };
        let body = body.and_then(|body| {
            // The exported closure lists callees ahead of their callers. A
            // self edge and any edge outside independent coverage fail here.
            if let Some(callee) = body
                .calls
                .iter()
                .find(|callee| !accepted.contains_key(*callee))
            {
                let rejected = entries.iter().find(|entry| entry.checked_index == *callee);
                let reason = rejected.map_or_else(
                    || format!("unresolved checked callee {callee}"),
                    |entry| {
                        format!(
                            "uncovered callee {}#{}",
                            entry.selector.source, entry.selector.declaration
                        )
                    },
                );
                return Err(reason);
            }
            Ok(body)
        });
        match body {
            Ok(body) => {
                accepted.insert(index, body);
            }
            Err(reason) => uncovered.push(Uncovered {
                function: entry.selector.clone(),
                reason,
            }),
        }
    }
    let mut ir = String::from(
        "import Zeo.CheckedIR\n\nset_option autoImplicit false\nopen ZeoCheckedIR\n\n\
         def ZeoIR.program : Program := [\n",
    );
    for (index, body) in &accepted {
        let _ = writeln!(ir, "  ({index}, {}),", body.code);
    }
    ir.push_str("]\n");
    // An evaluation stack visits each function at most once. Each source
    // node accounts for its own evaluation and at most one enclosing list
    // step. Reserve extra steps for the synthetic call and its arguments.
    let fuel = 4 * accepted.values().map(|body| body.nodes).sum::<usize>() + 32;
    let _ = writeln!(ir, "\ndef ZeoIR.fuel : Nat := {fuel}");

    let mut obligations = String::from(BRIDGE);
    let mut proofs = String::from(
        "import Equivalence\n\nset_option autoImplicit false\nset_option maxHeartbeats 2000000\n\n",
    );
    let mut covered = Vec::new();
    for entry in entries {
        let index = entry.checked_index;
        if let Some(body) = accepted.get(&index) {
            let proposition = format!("ZeoEquivalence.f_{index}");
            let theorem = format!("ZeoEquivalenceProofs.f_{index}");
            obligation(
                &mut obligations,
                &proposition,
                entry,
                &program.functions[index],
            );
            let _ = writeln!(
                proofs,
                "theorem {theorem} : {proposition} := by unfold {proposition}; decide +kernel"
            );
            covered.push(Covered {
                function: entry.selector.clone(),
                input_bits: body.input_bits,
                proposition,
                theorem,
            });
        }
    }
    Equivalence {
        ir,
        obligations,
        proofs,
        covered,
        uncovered,
    }
}

const BRIDGE: &str = r"import Model
import CheckedIR

set_option autoImplicit false
open ZeoCheckedIR

private def observe {α : Type} (encode : α → Value) : Zeo.Outcome α → Result
  | .ok value => .value (encode value)
  | .failed .integerOverflow => .failed .overflow
  | .failed .divisionByZero => .failed .zeroDivisor
  | .failed .invalidShiftCount => .failed .shiftCount
  | .failed _ => .unexpectedFailure

private def observeWord {ty : Zeo.IntType} (width : Width) :
    Zeo.Outcome (Zeo.Word ty) → Result :=
  observe (fun word => .integer (width.decode word.bits.toNat))

";

fn obligation(
    out: &mut String,
    name: &str,
    entry: &FunctionEntry,
    function: &crate::check::Function,
) {
    let _ = write!(out, "def {name} : Prop :=\n  ");
    let mut reference = Vec::new();
    let mut model = String::new();
    let mut signature = String::new();
    if !function.parameters.is_empty() {
        out.push('∀');
        for (position, &(_, ty)) in function.parameters.iter().enumerate() {
            let _ = write!(signature, "{} → ", model_type(ty));
            match ty {
                Type::Bool => {
                    let _ = write!(out, " (x{position} : Bool)");
                    let _ = write!(model, " x{position}");
                    reference.push(format!(".boolean x{position}"));
                }
                Type::Integer(word) => {
                    let _ = write!(out, " (x{position} : BitVec {})", word.bits);
                    let _ = write!(model, " ⟨x{position}⟩");
                    reference.push(format!(
                        ".integer (Width.decode {} x{position}.toNat)",
                        width(ty)
                    ));
                }
                _ => unreachable!("admitted parameter"),
            }
        }
        out.push_str(",\n    ");
    }
    let observe = match function.result {
        Type::Bool => "observe Value.boolean".into(),
        Type::Void => "observe (fun _ => .unit)".into(),
        Type::Integer(_) => format!("observeWord {}", width(function.result)),
        _ => unreachable!("admitted result"),
    };
    let _ = writeln!(
        out,
        "ZeoCheckedIR.run ZeoIR.program ZeoIR.fuel {} [{}] =\n      \
         {observe} (({} : {signature}Zeo.Outcome {}){model})\n",
        entry.checked_index,
        reference.join(", "),
        entry.lean_name,
        model_type(function.result),
    );
}

fn model_type(ty: Type) -> String {
    match ty {
        Type::Bool => "Bool".into(),
        Type::Void => "Unit".into(),
        Type::Integer(word) => {
            let sign = if word.signed { 'i' } else { 'u' };
            format!("(Zeo.Word (Zeo.IntType.{sign} {}))", word.bits)
        }
        _ => unreachable!("admitted signature"),
    }
}

fn serialize(function: &crate::check::Function) -> Result<Body, String> {
    let mut types = function.parameters.iter().map(|&(_, ty)| match ty {
        Type::Bool => Ok(1),
        Type::Integer(word) => Ok(usize::from(word.bits)),
        _ => Err("non-scalar parameter"),
    });
    let input_bits = types.try_fold(0, |sum, bits| bits.map(|bits| sum + bits))?;
    if input_bits > INPUT_BITS {
        return Err(format!(
            "input width {input_bits} exceeds {INPUT_BITS}-bit domain"
        ));
    }
    scalar(function.result)?;
    let mut tree = Tree::default();
    let code = tree.block(&function.body, None)?;
    let params = function
        .parameters
        .iter()
        .map(|(binding, _)| binding.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Body {
        code: format!("⟨[{params}], {code}⟩"),
        nodes: tree.nodes,
        input_bits,
        calls: tree.calls,
    })
}

type Syntax<T> = Result<T, &'static str>;

fn scalar(ty: Type) -> Syntax<()> {
    match ty {
        Type::Bool | Type::Integer(_) | Type::Void => Ok(()),
        Type::Aggregate(_) | Type::Float(_) => Err("non-scalar checked type"),
    }
}

fn width(ty: Type) -> String {
    let Type::Integer(word) = ty else {
        unreachable!("integer width")
    };
    format!("⟨{}, {}⟩", word.bits, word.signed)
}

fn operand_width(ty: Type) -> String {
    if matches!(ty, Type::Integer(_)) {
        format!("(some {})", width(ty))
    } else {
        "none".into()
    }
}

fn binary(op: &str) -> Syntax<&'static str> {
    Ok(match op {
        "&&" => ".and",
        "||" => ".or",
        "==" => ".eq",
        "!=" => ".ne",
        "<" => ".lt",
        "<=" => ".le",
        ">" => ".gt",
        ">=" => ".ge",
        "+" => ".add",
        "-" => ".sub",
        "*" => ".mul",
        "/" => ".div",
        "%" => ".rem",
        "<<" => ".shl",
        ">>" => ".shr",
        "&" => ".bitAnd",
        "|" => ".bitOr",
        "^" => ".bitXor",
        _ => return Err("unsupported scalar operator"),
    })
}

const UNIT: &str = "(.literal .unit)";

#[derive(Default)]
struct Tree {
    nodes: usize,
    calls: BTreeSet<usize>,
}

impl Tree {
    fn node(&mut self) -> Syntax<()> {
        self.nodes += 1;
        if self.nodes > BODY_NODES {
            return Err("checked body exceeds 192 nodes");
        }
        Ok(())
    }

    fn block(&mut self, body: &[S], tail: Option<&Expression>) -> Syntax<String> {
        self.node()?;
        let stmts = S::reachable_prefix(body)
            .iter()
            .map(|stmt| self.statement(stmt))
            .collect::<Syntax<Vec<_>>>()?;
        let tail = tail.map_or_else(|| Ok(UNIT.into()), |tail| self.expr(tail))?;
        // Keep code linearly sized without building a deep application spine
        // for long statement sequences.
        Ok(format!("(.block [{}] {tail})", stmts.join(", ")))
    }

    fn expression_block(&mut self, block: &ExprBlock) -> Syntax<String> {
        if !block.cleanup.is_empty() {
            return Err("expression block cleanup");
        }
        self.block(&block.statements, block.tail.as_deref())
    }

    fn statement(&mut self, stmt: &S) -> Syntax<String> {
        self.node()?;
        Ok(match stmt {
            S::Local(id, rhs) => format!("(.store {id} {})", self.expr(rhs)?),
            S::Uninitialized(id, ty) => {
                scalar(*ty)?;
                format!("(.declare {id})")
            }
            S::Expression(expr) => self.expr(expr)?,
            S::Return {
                value,
                mode: ReturnMode::Ordinary,
                cleanup,
            } if cleanup.normal.is_empty() && cleanup.error.is_empty() => {
                let value = value
                    .as_ref()
                    .map_or_else(|| Ok(UNIT.into()), |expr| self.expr(expr))?;
                format!("(.ret {value})")
            }
            S::Block(body) => self.block(body, None)?,
            S::If(cond, yes, no) => format!(
                "(.branch {} {} {})",
                self.expr(cond)?,
                self.block(yes, None)?,
                self.block(no, None)?
            ),
            S::Match {
                value,
                arms,
                dispatch: false,
                ..
            } => self.choose(value, arms)?,
            S::While { .. } | S::For { .. } => return Err("loop"),
            _ => return Err("unsupported checked statement or cleanup"),
        })
    }

    fn choose(&mut self, value: &Expression, arms: &[Arm]) -> Syntax<String> {
        let subject = self.expr(value)?;
        let mut rows = Vec::new();
        for arm in arms {
            self.node()?;
            if arm.tag.is_some() || !arm.bindings.is_empty() || !arm.cleanup.is_empty() {
                return Err("match payload or cleanup");
            }
            let literal = arm
                .literal
                .as_ref()
                .map_or_else(|| "none".into(), |n| format!("some ({n})"));
            let guard = arm.guard.as_ref().map_or_else(
                || Ok("(.literal (.boolean true))".into()),
                |guard| self.expr(guard),
            )?;
            let body = self.block(&arm.body, arm.tail.as_deref())?;
            rows.push(format!("({literal}, {guard}, {body})"));
        }
        Ok(format!("(.choose {subject} [{}])", rows.join(", ")))
    }

    fn expr(&mut self, expr: &Expression) -> Syntax<String> {
        self.node()?;
        scalar(expr.ty)?;
        Ok(match &expr.kind {
            E::Void => UNIT.into(),
            E::Bool(value) => format!("(.literal (.boolean {value}))"),
            E::Integer(value) => format!("(.literal (.integer ({value})))"),
            E::Local(id) => format!("(.read {id})"),
            E::Discard(inner) => format!("(.discard {})", self.expr(inner)?),
            E::Not(inner) => format!("(.unary .not none {})", self.expr(inner)?),
            E::Unary(op, inner) => {
                let op = match op.as_str() {
                    "-" => ".neg",
                    "~" => ".complement",
                    _ => return Err("unsupported unary operator"),
                };
                format!(
                    "(.unary {op} {} {})",
                    operand_width(inner.ty),
                    self.expr(inner)?
                )
            }
            E::Binary(op, lhs, rhs) => format!(
                "(.binary {} {} {} {})",
                binary(op)?,
                operand_width(lhs.ty),
                self.expr(lhs)?,
                self.expr(rhs)?
            ),
            E::Assign(lhs, rhs) | E::CompoundAssign(_, lhs, rhs) => {
                let E::Local(binding) = lhs.kind else {
                    return Err("non-local assignment destination");
                };
                let rhs = self.expr(rhs)?;
                if let E::CompoundAssign(op, ..) = &expr.kind {
                    format!(
                        "(.update {binding} {} {} {rhs})",
                        binary(op)?,
                        operand_width(lhs.ty)
                    )
                } else {
                    format!("(.store {binding} {rhs})")
                }
            }
            E::If {
                yes,
                selected: true,
                ..
            } => self.expression_block(yes)?,
            E::If {
                condition, yes, no, ..
            } => format!(
                "(.branch {} {} {})",
                self.expr(condition)?,
                self.expression_block(yes)?,
                self.expression_block(no)?
            ),
            E::Match { value, arms, .. } => self.choose(value, arms)?,
            E::Call(callee, args) => {
                self.calls.insert(*callee);
                let args = args
                    .iter()
                    .map(|arg| self.expr(arg))
                    .collect::<Syntax<Vec<_>>>()?;
                format!("(.call {callee} [{}])", args.join(", "))
            }
            E::Convert(..) | E::ConvertedLiteral(..) => return Err("numeric conversion"),
            E::Numeric(..) => return Err("numeric intrinsic"),
            _ => return Err("unsupported scalar expression"),
        })
    }
}

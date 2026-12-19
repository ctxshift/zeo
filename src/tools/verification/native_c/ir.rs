use super::{Eval, Fault, INPUT_BITS, Op, Trap, machine::Int};
use crate::check::{Expression, ExpressionKind as E, Function, ReturnMode, Statement as S, Type};
use std::collections::BTreeMap;

const MAX_IR_NODES: usize = 192;

#[derive(Clone, Copy)]
struct Scalar {
    bits: u8,
    signed: bool,
    boolean: bool,
}

impl Scalar {
    fn of(ty: Type) -> Result<Self, &'static str> {
        match ty {
            Type::Bool => Ok(Self {
                bits: 1,
                signed: false,
                boolean: true,
            }),
            Type::Integer(word) if !word.index && word.bits <= 32 => Ok(Self {
                bits: word.bits,
                signed: word.signed,
                boolean: false,
            }),
            _ => Err("C validation supports bool and fixed integers of at most 32 bits"),
        }
    }

    fn c_type(self) -> Int {
        if self.boolean {
            Int::BOOL
        } else {
            Int::new(self.bits.next_power_of_two().max(8), self.signed)
        }
    }

    fn decode(self, bits: i128) -> i128 {
        if self.signed && bits >= 1 << (self.bits - 1) {
            bits - (1 << self.bits)
        } else {
            bits
        }
    }

    fn check(self, value: i128) -> Eval<i128> {
        let sign = u8::from(self.signed);
        let limit = 1 << (self.bits - sign);
        if (-(limit * i128::from(sign))..limit).contains(&value) {
            Ok(value)
        } else {
            Err(Fault::Trap(Trap::Overflow))
        }
    }
}

pub(super) struct Domain {
    parameters: Vec<Scalar>,
    result: Scalar,
    pub(super) bits: u8,
}

impl Domain {
    pub(super) fn input(&self, mut index: usize) -> Vec<i128> {
        self.parameters
            .iter()
            .map(|ty| {
                let value = ty.decode((index & ((1 << ty.bits) - 1)) as i128);
                index >>= ty.bits;
                value
            })
            .collect()
    }

    pub(super) fn c_signature(&self) -> (Int, Vec<Int>) {
        (
            self.result.c_type(),
            self.parameters.iter().map(|ty| ty.c_type()).collect(),
        )
    }
}

pub(super) fn admit(function: &Function) -> Result<Domain, &'static str> {
    if function.inline || function.boundary.is_some() {
        return Err("inline and foreign functions are outside C validation coverage");
    }
    let mut bits = 0;
    let mut parameters = Vec::new();
    for &(_, ty) in &function.parameters {
        let ty = Scalar::of(ty)?;
        bits += ty.bits;
        if bits > INPUT_BITS {
            return Err("C validation input domain exceeds eight bits");
        }
        parameters.push(ty);
    }
    let result = Scalar::of(function.result)?;
    if !matches!(
        S::reachable_prefix(&function.body).last(),
        Some(S::Return { .. })
    ) {
        return Err("C validation requires a final explicit return");
    }
    let mut budget = MAX_IR_NODES;
    admit_block(&function.body, &mut budget)?;
    Ok(Domain {
        parameters,
        result,
        bits,
    })
}

fn consume(budget: &mut usize) -> Result<(), &'static str> {
    *budget = budget
        .checked_sub(1)
        .ok_or("C validation IR body exceeds 192 nodes")?;
    Ok(())
}

fn admit_block(body: &[S], budget: &mut usize) -> Result<(), &'static str> {
    for statement in S::reachable_prefix(body) {
        consume(budget)?;
        match statement {
            S::Local(_, value) => admit_expr(value, budget)?,
            S::Return {
                value: Some(value),
                cleanup,
                mode: ReturnMode::Ordinary,
            } if cleanup.normal.is_empty() && cleanup.error.is_empty() => {
                admit_expr(value, budget)?;
            }
            S::If(condition, yes, no) => {
                admit_expr(condition, budget)?;
                admit_block(yes, budget)?;
                admit_block(no, budget)?;
            }
            S::Block(body) => admit_block(body, budget)?,
            S::Expression(value) => {
                if let E::Discard(inner) = &value.kind {
                    admit_expr(inner, budget)?;
                } else {
                    admit_expr(value, budget)?;
                }
            }
            _ => return Err("statement outside C validation coverage"),
        }
    }
    Ok(())
}

fn admit_expr(value: &Expression, budget: &mut usize) -> Result<(), &'static str> {
    consume(budget)?;
    Scalar::of(value.ty)?;
    match &value.kind {
        E::Integer(_) | E::Bool(_) | E::Local(_) => Ok(()),
        E::Not(inner) => admit_expr(inner, budget),
        E::Binary(op, left, right) if Op::parse(op).is_some() => {
            admit_expr(left, budget)?;
            admit_expr(right, budget)
        }
        _ => Err("expression outside C validation coverage"),
    }
}

pub(super) fn run(function: &Function, inputs: &[i128]) -> Eval<i128> {
    let mut locals = function
        .parameters
        .iter()
        .map(|&(id, _)| id)
        .zip(inputs.iter().copied())
        .collect();
    block(&function.body, &mut locals)?.ok_or(Fault::OutsideModel("checked IR fell through"))
}

fn block(body: &[S], locals: &mut BTreeMap<usize, i128>) -> Eval<Option<i128>> {
    for statement in S::reachable_prefix(body) {
        let result = match statement {
            S::Local(id, value) => {
                locals.insert(*id, expr(value, locals)?);
                None
            }
            S::Return {
                value: Some(value), ..
            } => return expr(value, locals).map(Some),
            S::If(condition, yes, no) => {
                let branch = if expr(condition, locals)? != 0 {
                    yes
                } else {
                    no
                };
                block(branch, locals)?
            }
            S::Block(body) => block(body, locals)?,
            S::Expression(value) => {
                expr(
                    if let E::Discard(inner) = &value.kind {
                        inner
                    } else {
                        value
                    },
                    locals,
                )?;
                None
            }
            _ => unreachable!("IR admission"),
        };
        if result.is_some() {
            return Ok(result);
        }
    }
    Ok(None)
}

fn expr(value: &Expression, locals: &BTreeMap<usize, i128>) -> Eval<i128> {
    match &value.kind {
        E::Integer(integer) => Ok(integer.parse().expect("admitted checked literal")),
        E::Bool(boolean) => Ok(i128::from(*boolean)),
        E::Local(id) => locals
            .get(id)
            .copied()
            .ok_or(Fault::OutsideModel("missing checked local")),
        E::Not(inner) => Ok(i128::from(expr(inner, locals)? == 0)),
        E::Binary(op, left, right) => {
            let op = Op::parse(op).expect("IR admission");
            let a = expr(left, locals)?;
            if op.skips_rhs(a) {
                return Ok(a);
            }
            let b = expr(right, locals)?;
            if let Some(flag) = op.compare(a, b) {
                return Ok(flag);
            }
            let result = match op {
                Op::Add => a + b,
                Op::Sub => a - b,
                Op::Mul => a * b,
                Op::Div | Op::Rem if b == 0 => return Err(Fault::Trap(Trap::DivisionByZero)),
                Op::Div => a / b,
                Op::Rem => a % b,
                Op::And | Op::Or => return Ok(b),
                _ => unreachable!("comparison handled"),
            };
            Scalar::of(value.ty).expect("IR admission").check(result)
        }
        _ => unreachable!("IR admission"),
    }
}

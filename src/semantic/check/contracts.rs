use super::Type;
use crate::syntax::{Diagnostic, Expression, ExpressionKind as E, Function, Result};
use num_bigint::BigInt;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContractKind {
    Requires,
    Ensures,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Contract {
    pub kind: ContractKind,
    /// Relative to the declaration name so semantic cache rebasing preserves provenance.
    pub offset: usize,
    pub predicate: ContractExpression,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum ContractExpression {
    Argument(usize, Type),
    Result(Type),
    Integer(String),
    Boolean(bool),
    Unary(String, Box<Self>),
    Binary(String, Box<Self>, Box<Self>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Integer,
    Boolean,
}

impl Sort {
    fn of(ty: Type) -> Option<Self> {
        match ty {
            Type::Integer(_) => Some(Self::Integer),
            Type::Bool => Some(Self::Boolean),
            _ => None,
        }
    }
}

pub(super) fn check(
    function: &Function,
    parameters: &[Type],
    result: Type,
) -> Result<Vec<Contract>> {
    let scope = Scope {
        function,
        parameters,
        result,
    };
    function.contracts.iter().map(|clause| {
        let keyword = &clause.keyword;
        let kind = if keyword.text == "requires" { ContractKind::Requires } else { ContractKind::Ensures };
        if parameters.iter().any(|&ty| Sort::of(ty).is_none())
            || (result != Type::Void && Sort::of(result).is_none())
        {
            return Err(Diagnostic::new(keyword.offset, "contracts require boolean or integer parameters and a boolean, integer or void result").end(keyword.end));
        }
        if kind == ContractKind::Ensures && function.parameters.iter().any(|(name, _)| name.text == "result") {
            return Err(Diagnostic::new(keyword.offset, "'result' is reserved in ensures clauses; rename the parameter").end(keyword.end));
        }
        let (predicate, sort) = scope.expression(&clause.predicate, kind)?;
        if sort != Sort::Boolean {
            let span = clause.predicate.span();
            return Err(Diagnostic::new(span.start, "contract predicate must be boolean").end(span.end));
        }
        Ok(Contract { kind, offset: keyword.offset - function.name.offset, predicate })
    }).collect()
}

struct Scope<'a> {
    function: &'a Function,
    parameters: &'a [Type],
    result: Type,
}

impl Scope<'_> {
    fn expression(
        &self,
        expr: &Expression,
        kind: ContractKind,
    ) -> Result<(ContractExpression, Sort)> {
        use ContractExpression as C;
        let token = &expr.token;
        let op = token.text.as_str();
        let error = |message| Diagnostic::new(token.offset, message).end(token.end);
        let invalid_operator = || error("unsupported operator or operand types in contract");
        Ok(match &expr.kind {
            E::Name => {
                if let Some(index) = self
                    .function
                    .parameters
                    .iter()
                    .position(|(name, _)| name.text == op)
                {
                    let ty = self.parameters[index];
                    (
                        C::Argument(index, ty),
                        Sort::of(ty).expect("scalar argument"),
                    )
                } else if op == "result" {
                    if kind == ContractKind::Requires {
                        return Err(error("'result' is only available in ensures clauses"));
                    }
                    let sort = Sort::of(self.result)
                        .ok_or_else(|| error("'result' requires a non-void return type"))?;
                    (C::Result(self.result), sort)
                } else {
                    return Err(error(
                        "contract references must name a parameter or the successful result",
                    ));
                }
            }
            E::Literal if matches!(op, "true" | "false") => {
                (C::Boolean(op == "true"), Sort::Boolean)
            }
            E::Literal => {
                let (negative, radix, digits) = super::places::integer_parts(op, token.offset)
                    .map_err(|_| error("contract literals must be integers or booleans"))?;
                let magnitude = BigInt::parse_bytes(digits.replace('_', "").as_bytes(), radix)
                    .expect("validated integer literal");
                let value = if negative { -magnitude } else { magnitude };
                (C::Integer(value.to_string()), Sort::Integer)
            }
            E::Unary(inner) | E::Not(inner) => {
                let (value, sort) = self.expression(inner, kind)?;
                if !matches!((op, sort), ("-", Sort::Integer) | ("!", Sort::Boolean)) {
                    return Err(invalid_operator());
                }
                (C::Unary(op.into(), Box::new(value)), sort)
            }
            E::Binary(left, right) => {
                let (left, left_sort) = self.expression(left, kind)?;
                let (right, right_sort) = self.expression(right, kind)?;
                if left_sort != right_sort {
                    return Err(invalid_operator());
                }
                let sort = match (op, left_sort) {
                    ("+" | "-" | "*", Sort::Integer) => Sort::Integer,
                    ("<" | "<=" | ">" | ">=", Sort::Integer)
                    | ("&&" | "||", Sort::Boolean)
                    | ("==" | "!=", _) => Sort::Boolean,
                    _ => return Err(invalid_operator()),
                };
                let op = match (op, left_sort) {
                    ("==", Sort::Boolean) => "iff",
                    ("!=", Sort::Boolean) => "not_iff",
                    _ => op,
                };
                (C::Binary(op.into(), Box::new(left), Box::new(right)), sort)
            }
            _ => return Err(error("unsupported expression in contract")),
        })
    }
}

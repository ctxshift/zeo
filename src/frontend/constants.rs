use crate::arithmetic::integer::Integer;
use crate::check::Type;
use crate::diagnostics::Failure;
use crate::project::Project;
use crate::syntax::{self, Diagnostic, ExpressionKind as E, Token, TypeKind, Visibility};
use num_bigint::BigInt;

// A binding can be absent, present with an unknown value, or known.
pub(crate) type ScalarBinding = Option<Option<ScalarValue>>;

#[derive(Clone)]
pub(crate) struct ScalarValue {
    pub ty: Option<Type>,
    pub data: Data,
}

#[derive(Clone)]
pub enum Data {
    Integer(BigInt),
    Bool(bool),
    Float(u64),
    Text(Vec<u8>),
    PointerSentinel(syntax::TypeExpr, u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Scalar(Type),
    Text,
    Pointer,
}

impl Kind {
    pub fn name(self) -> String {
        match self {
            Self::Scalar(ty) => ty.name(),
            Self::Text => "Text".into(),
            Self::Pointer => "pointer".into(),
        }
    }
}

#[derive(Clone)]
pub struct Value {
    pub ty: Kind,
    pub data: Data,
    pub file: usize,
    pub offset: usize,
}

impl Value {
    pub fn integer(&self, offset: usize) -> syntax::Result<String> {
        let (Kind::Scalar(Type::Integer(ty)), Data::Integer(value)) = (self.ty, &self.data) else {
            return Err(Diagnostic::new(
                offset,
                "integer compile-time constant required",
            ));
        };
        crate::check::integer(&value.to_string(), offset, ty)
    }
}

pub fn validate(project: &Project) -> Result<(), Failure> {
    for (file, source) in project.sources.iter().enumerate() {
        for constant in &source.unit.constants {
            let duplicates = project
                .sources
                .iter()
                .enumerate()
                .any(|(other_file, other)| {
                    let same_scope = other_file == file
                        || (other.module == source.module
                            && constant.visibility != Visibility::Private);
                    same_scope
                        && other.unit.constants.iter().any(|item| {
                            item.name.text == constant.name.text
                                && (other_file != file || item.name.offset != constant.name.offset)
                                && (other_file == file || item.visibility != Visibility::Private)
                        })
                });
            let collides = source
                .unit
                .functions
                .iter()
                .any(|item| item.name.text == constant.name.text)
                || source
                    .unit
                    .statics
                    .iter()
                    .any(|item| item.name.text == constant.name.text);
            if duplicates || collides {
                return Err(source.diagnostic(Diagnostic::new(
                    constant.name.offset,
                    "duplicate compile-time constant or value name",
                )));
            }
            if let Err(error) = evaluate(project, file, constant, &mut Vec::new()) {
                return Err(source.diagnostic(error));
            }
        }
    }
    Ok(())
}

pub fn lookup(project: &Project, file: usize, token: &Token) -> syntax::Result<Option<Value>> {
    resolve(project, file, token, &mut Vec::new())
}

pub(crate) fn static_field_path(project: &Project, file: usize, token: &Token) -> bool {
    token
        .text
        .split_once('.')
        .is_some_and(|(root, _)| project.has_visible_static(file, root))
}

fn expression_constant(
    project: &Project,
    file: usize,
    token: &Token,
    stack: &mut Vec<(usize, usize)>,
) -> syntax::Result<Option<Value>> {
    if static_field_path(project, file, token) {
        return Ok(None);
    }
    resolve(project, file, token, stack)
}

fn resolve(
    project: &Project,
    file: usize,
    token: &Token,
    stack: &mut Vec<(usize, usize)>,
) -> syntax::Result<Option<Value>> {
    let mut found: Option<(Value, bool)> = None;
    for (owner, source) in project.sources.iter().enumerate() {
        for constant in &source.unit.constants {
            if crate::project::visible(
                project,
                file,
                owner,
                &constant.name,
                constant.visibility,
                &token.text,
            ) {
                let private_here = owner == file && constant.visibility == Visibility::Private;
                let value = evaluate(project, owner, constant, stack)?;
                if found.as_ref().is_some_and(|(_, private)| *private) {
                    continue;
                }
                if found.is_some() && !private_here {
                    return Err(Diagnostic::new(
                        token.offset,
                        "ambiguous compile-time constant",
                    ));
                }
                found = Some((value, private_here));
            }
        }
    }
    Ok(found.map(|(value, _)| value))
}

fn evaluate(
    project: &Project,
    file: usize,
    constant: &syntax::Constant,
    stack: &mut Vec<(usize, usize)>,
) -> syntax::Result<Value> {
    if let Some(address) = constant.pointer_sentinel {
        return Ok(Value {
            ty: Kind::Pointer,
            data: Data::PointerSentinel(constant.ty.clone(), address),
            file,
            offset: constant.name.offset,
        });
    }
    let key = (file, constant.name.offset);
    if stack.contains(&key) || stack.len() >= 64 {
        return Err(Diagnostic::new(
            constant.name.offset,
            "compile-time constant cycle or nesting limit",
        ));
    }
    if !matches!(&constant.ty.kind, TypeKind::Name) {
        return Err(Diagnostic::new(
            constant.ty.token.offset,
            "compile-time constants require a scalar type",
        ));
    }
    if constant.ty.token.text == "Text" {
        stack.push(key);
        let data = text_expression(project, file, &constant.value, stack);
        stack.pop();
        return Ok(Value {
            ty: Kind::Text,
            data: data?,
            file,
            offset: constant.name.offset,
        });
    }
    let ty = Type::parse(&constant.ty.token, project.settings.pointer_bits)?;
    if !matches!(ty, Type::Integer(_) | Type::Bool | Type::Float(_)) {
        return Err(Diagnostic::new(
            constant.ty.token.offset,
            "compile-time constants require an integer, bool, float, or Text type",
        ));
    }
    stack.push(key);
    let data = expression(project, file, ty, &constant.value, stack);
    stack.pop();
    Ok(Value {
        ty: Kind::Scalar(ty),
        data: data?,
        file,
        offset: constant.name.offset,
    })
}

pub(crate) const COMPTIME_PROPERTIES: &[&str] = &[
    "pointer_bits",
    "is_host",
    "is_wasm",
    "is_wasi",
    "is_freestanding",
    "is_windows",
    "is_unix",
    "is_linux",
    "is_macos",
    "is_x86_64",
    "is_aarch64",
    "single_threaded",
    "has_atomics",
];

pub fn is_comptime_bool_property(intrinsic: &str) -> bool {
    intrinsic
        .strip_prefix("comptime.")
        .is_some_and(|name| name != "pointer_bits" && COMPTIME_PROPERTIES.contains(&name))
}

pub fn comptime_property_literal(
    project: &Project,
    intrinsic: &str,
    offset: usize,
) -> syntax::Result<Option<String>> {
    let platform = project.settings.platform;
    let is_host = platform == crate::config::Platform::Host;
    let (arch, os) = project
        .settings
        .effective_native_target()
        .unwrap_or_default();
    let bool_text = |flag: bool| if flag { "true" } else { "false" }.to_owned();
    if intrinsic == "comptime.pointer_bits" {
        return Ok(Some(project.settings.pointer_bits.to_string()));
    }
    match intrinsic {
        "comptime.is_host" => return Ok(Some(bool_text(is_host))),
        "comptime.is_wasm" => return Ok(Some(bool_text(platform.is_wasm()))),
        "comptime.is_wasi" => {
            return Ok(Some(bool_text(
                platform == crate::config::Platform::Wasm32Wasip3,
            )));
        }
        "comptime.is_freestanding" => {
            return Ok(Some(bool_text(platform.is_freestanding_wasm())));
        }
        "comptime.is_windows" => return Ok(Some(bool_text(os == "windows"))),
        "comptime.is_unix" => {
            return Ok(Some(bool_text(
                matches!(os, "linux" | "macos") || (os == std::env::consts::OS && cfg!(unix)),
            )));
        }
        "comptime.is_linux" => return Ok(Some(bool_text(os == "linux"))),
        "comptime.is_macos" => return Ok(Some(bool_text(os == "macos"))),
        "comptime.is_x86_64" => return Ok(Some(bool_text(arch == "x86_64"))),
        "comptime.is_aarch64" => return Ok(Some(bool_text(arch == "aarch64"))),
        "comptime.single_threaded" => {
            return Ok(Some(bool_text(project.settings.single_threaded)));
        }
        "comptime.has_atomics" => return Ok(Some(bool_text(project.settings.atomic32))),
        _ => {}
    }
    if let Some(name) = intrinsic.strip_prefix("comptime.input.") {
        let text = project
            .settings
            .inputs
            .get(name)
            .ok_or_else(|| {
                Diagnostic::new(
                    offset,
                    format!(
                        "undeclared comptime input '{name}'; declare it with --comptime-input NAME=FILE"
                    ),
                )
            })?
            .trim()
            .to_owned();
        return Ok(Some(text));
    }
    Ok(None)
}

fn parse_untyped_bigint(text: &str) -> Option<BigInt> {
    let (negative, rest) = text.strip_prefix('-').map_or((false, text), |s| (true, s));
    let (radix, digits) = if let Some(d) = rest.strip_prefix("0x") {
        (16, d)
    } else if let Some(d) = rest.strip_prefix("0o") {
        (8, d)
    } else if let Some(d) = rest.strip_prefix("0b") {
        (2, d)
    } else {
        (10, rest)
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c == '_' || c.is_digit(radix))
    {
        return None;
    }
    let clean = digits.replace('_', "");
    let mag = BigInt::parse_bytes(clean.as_bytes(), radix)?;
    Some(if negative { -mag } else { mag })
}

fn eval_comptime_call(
    project: &Project,
    file: usize,
    callee: &syntax::Expression,
    args: &[syntax::Expression],
    offset: usize,
) -> syntax::Result<Option<Data>> {
    let intrinsic =
        crate::intrinsics::qualified(&callee.token.text, &project.sources[file].imports);
    if intrinsic == callee.token.text && !project.sources[file].imports.contains_key("comptime") {
        return Ok(None);
    }
    let Some(text) = comptime_property_literal(project, &intrinsic, offset)? else {
        return Ok(None);
    };
    if !args.is_empty() {
        return Err(Diagnostic::new(
            offset,
            "comptime property expects no arguments",
        ));
    }
    let data = match text.as_str() {
        "true" => Data::Bool(true),
        "false" => Data::Bool(false),
        _ => Data::Integer(
            parse_untyped_bigint(&text)
                .ok_or_else(|| Diagnostic::new(offset, "malformed compile-time integer"))?,
        ),
    };
    Ok(Some(data))
}

fn compare_or_arith_ast(op: &str, left: Data, right: Data) -> Option<Data> {
    match (left, right, op) {
        (Data::Bool(l), Data::Bool(r), "==") => Some(Data::Bool(l == r)),
        (Data::Bool(l), Data::Bool(r), "!=") => Some(Data::Bool(l != r)),
        (Data::Integer(l), Data::Integer(r), op) => Some(match op {
            "==" => Data::Bool(l == r),
            "!=" => Data::Bool(l != r),
            "<" => Data::Bool(l < r),
            "<=" => Data::Bool(l <= r),
            ">" => Data::Bool(l > r),
            ">=" => Data::Bool(l >= r),
            "+" => Data::Integer(l + r),
            "-" => Data::Integer(l - r),
            "*" => Data::Integer(l * r),
            "/" if r != BigInt::from(0) => Data::Integer(l / r),
            "%" if r != BigInt::from(0) => Data::Integer(l % r),
            "&" => Data::Integer(l & r),
            "|" => Data::Integer(l | r),
            "^" => Data::Integer(l ^ r),
            "<<" | ">>" => {
                let shift: u32 = (&r).try_into().ok()?;
                if shift > 4096 {
                    return None;
                }
                Data::Integer(if op == "<<" { l << shift } else { l >> shift })
            }
            _ => return None,
        }),
        _ => None,
    }
}

const DEFAULT_INTEGER: Type = Type::Integer(Integer {
    signed: true,
    bits: 32,
    index: false,
});

impl ScalarValue {
    fn compatible(&self, expected: Option<Type>) -> bool {
        let ty = match (self.ty, expected) {
            (Some(actual), Some(expected)) if actual != expected => return false,
            (actual, expected) => actual.or(expected),
        };
        match (&self.data, ty) {
            (Data::Bool(_), Some(Type::Bool)) | (Data::Integer(_), None) => true,
            (Data::Integer(value), Some(Type::Integer(integer))) => {
                crate::check::integer(&value.to_string(), 0, integer).is_ok()
            }
            _ => false,
        }
    }
}

struct ScalarEvaluator<'a, L> {
    project: &'a Project,
    file: usize,
    local: &'a L,
    stack: &'a mut Vec<(usize, usize)>,
}

impl<L: Fn(&str) -> ScalarBinding> ScalarEvaluator<'_, L> {
    fn eval(
        &mut self,
        expression: &syntax::Expression,
        expected: Option<Type>,
    ) -> syntax::Result<Option<ScalarValue>> {
        let evaluated = match &expression.kind {
            E::Call(callee, args) => eval_comptime_call(
                self.project,
                self.file,
                callee,
                args,
                expression.token.offset,
            )?
            .map(|data| {
                let ty = if matches!(data, Data::Bool(_)) {
                    Type::Bool
                } else {
                    DEFAULT_INTEGER
                };
                ScalarValue { ty: Some(ty), data }
            }),
            E::Literal => match expression.token.text.as_str() {
                "true" => Some(scalar_bool(true)),
                "false" => Some(scalar_bool(false)),
                text if text.starts_with("b'") => Some(ScalarValue {
                    ty: Some(Type::Integer(Integer {
                        signed: false,
                        bits: 8,
                        index: false,
                    })),
                    data: Data::Integer(BigInt::from(syntax::decode_byte_character(
                        &expression.token,
                    )?)),
                }),
                text => parse_untyped_bigint(text).map(|value| ScalarValue {
                    ty: None,
                    data: Data::Integer(value),
                }),
            },
            E::Name => {
                if let Some(value) = (self.local)(&expression.token.text) {
                    value
                } else if expression
                    .token
                    .text
                    .split_once('.')
                    .is_some_and(|(root, _)| (self.local)(root).is_some())
                {
                    None
                } else {
                    expression_constant(self.project, self.file, &expression.token, self.stack)?
                        .and_then(|value| {
                            let Kind::Scalar(ty) = value.ty else {
                                return None;
                            };
                            Some(ScalarValue {
                                ty: Some(ty),
                                data: value.data,
                            })
                        })
                }
            }
            E::Not(inner) => match self.eval(inner, Some(Type::Bool))? {
                Some(ScalarValue {
                    data: Data::Bool(value),
                    ..
                }) => Some(scalar_bool(!value)),
                _ => None,
            },
            E::Unary(inner) if expression.token.text == "-" => match self.eval(inner, expected)? {
                Some(ScalarValue {
                    ty,
                    data: Data::Integer(value),
                }) if !matches!(ty.or(expected), Some(Type::Integer(integer)) if !integer.signed) => {
                    Some(ScalarValue {
                        ty: ty.or(expected),
                        data: Data::Integer(-value),
                    })
                }
                _ => None,
            },
            E::If {
                comptime: true,
                condition,
                yes,
                no,
            } => {
                let Some(ScalarValue {
                    data: Data::Bool(taken),
                    ..
                }) = self.eval(condition, Some(Type::Bool))?
                else {
                    return Ok(None);
                };
                let branch = if taken { yes } else { no };
                if !branch.statements.is_empty() {
                    return Ok(None);
                }
                let Some(tail) = &branch.tail else {
                    return Ok(None);
                };
                return self.eval(tail, expected);
            }
            E::Binary(left, right) => self.binary(&expression.token.text, left, right, expected)?,
            _ => None,
        };
        Ok(evaluated.filter(|value| value.compatible(expected)))
    }

    fn binary(
        &mut self,
        op: &str,
        left: &syntax::Expression,
        right: &syntax::Expression,
        expected: Option<Type>,
    ) -> syntax::Result<Option<ScalarValue>> {
        if matches!(op, "&&" | "||") {
            let Some(ScalarValue {
                data: Data::Bool(value),
                ..
            }) = self.eval(left, Some(Type::Bool))?
            else {
                return Ok(None);
            };
            if (op == "&&" && !value) || (op == "||" && value) {
                return Ok(Some(scalar_bool(value)));
            }
            return self.eval(right, Some(Type::Bool));
        }

        let comparison = matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=");
        let shift = matches!(op, "<<" | ">>");
        let context = if comparison { None } else { expected };
        let Some(mut lhs) = self.eval(left, context)? else {
            return Ok(None);
        };
        let right_context = if shift { None } else { lhs.ty.or(context) };
        let Some(mut rhs) = self.eval(right, right_context)? else {
            return Ok(None);
        };
        let operand_type = if shift {
            lhs.ty.or(context)
        } else {
            lhs.ty
                .or(rhs.ty)
                .or(context)
                .or(comparison.then_some(DEFAULT_INTEGER))
        };
        // Check untyped subexpressions again when a sibling establishes their width.
        if lhs.ty.is_none() && context.is_none() && operand_type.is_some() {
            let Some(checked) = self.eval(left, operand_type)? else {
                return Ok(None);
            };
            lhs = checked;
        }
        if shift && rhs.ty.is_none() {
            let Some(checked) = self.eval(right, Some(DEFAULT_INTEGER))? else {
                return Ok(None);
            };
            if !checked.compatible(Some(DEFAULT_INTEGER)) {
                return Ok(None);
            }
            rhs = checked;
        } else if !shift && rhs.ty.is_none() && right_context.is_none() && operand_type.is_some() {
            let Some(checked) = self.eval(right, operand_type)? else {
                return Ok(None);
            };
            rhs = checked;
        }
        if !lhs.compatible(operand_type) || (!shift && !rhs.compatible(operand_type)) {
            return Ok(None);
        }
        if shift
            && let (Some(Type::Integer(integer)), Data::Integer(amount)) = (operand_type, &rhs.data)
            && (amount < &BigInt::from(0) || amount >= &BigInt::from(integer.bits))
        {
            return Ok(None);
        }
        Ok(
            compare_or_arith_ast(op, lhs.data, rhs.data).map(|data| ScalarValue {
                ty: if comparison {
                    Some(Type::Bool)
                } else {
                    operand_type
                },
                data,
            }),
        )
    }
}

fn scalar_bool(value: bool) -> ScalarValue {
    ScalarValue {
        ty: Some(Type::Bool),
        data: Data::Bool(value),
    }
}

fn eval_ast_scalar(
    project: &Project,
    file: usize,
    expression: &syntax::Expression,
    stack: &mut Vec<(usize, usize)>,
    local: &impl Fn(&str) -> ScalarBinding,
    expected: Option<Type>,
) -> syntax::Result<Option<ScalarValue>> {
    ScalarEvaluator {
        project,
        file,
        local,
        stack,
    }
    .eval(expression, expected)
}

pub(crate) fn try_eval_local_scalar(
    project: &Project,
    file: usize,
    expr: &syntax::Expression,
    annotation: Option<&syntax::TypeExpr>,
    local: &impl Fn(&str) -> ScalarBinding,
) -> Option<ScalarValue> {
    let expected = match annotation {
        Some(annotation) => {
            Some(Type::parse(&annotation.token, project.settings.pointer_bits).ok()?)
        }
        None => None,
    };
    let mut evaluator = ScalarEvaluator {
        project,
        file,
        local,
        stack: &mut Vec::new(),
    };
    let mut value = evaluator.eval(expr, expected).ok()??;
    if expected.is_none() && value.ty.is_none() {
        value = evaluator.eval(expr, Some(DEFAULT_INTEGER)).ok()??;
        value.ty = Some(DEFAULT_INTEGER);
    } else {
        value.ty = value.ty.or(expected);
    }
    Some(value)
}

pub fn try_eval_comptime_bool_with(
    project: &Project,
    file: usize,
    expr: &syntax::Expression,
    local: &impl Fn(&str) -> ScalarBinding,
) -> syntax::Result<Option<bool>> {
    match eval_ast_scalar(
        project,
        file,
        expr,
        &mut Vec::new(),
        local,
        Some(Type::Bool),
    )? {
        Some(ScalarValue {
            data: Data::Bool(value),
            ..
        }) => Ok(Some(value)),
        _ => Ok(None),
    }
}

fn text_expression(
    project: &Project,
    file: usize,
    value: &syntax::Expression,
    stack: &mut Vec<(usize, usize)>,
) -> syntax::Result<Data> {
    match &value.kind {
        E::Literal if value.token.text.starts_with('"') => {
            Ok(Data::Text(syntax::decode_string(&value.token)?))
        }
        E::Name => {
            let other =
                expression_constant(project, file, &value.token, stack)?.ok_or_else(|| {
                    Diagnostic::new(value.token.offset, "unknown compile-time constant")
                })?;
            if other.ty != Kind::Text {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "compile-time constants require matching types",
                ));
            }
            Ok(other.data)
        }
        E::If {
            comptime: true,
            condition,
            yes,
            no,
        } => {
            let Data::Bool(taken) = expression(project, file, Type::Bool, condition, stack)? else {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "nonconstant compile-time Text expression",
                ));
            };
            let branch = if taken { yes } else { no };
            if !branch.statements.is_empty() {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "nonconstant compile-time Text expression",
                ));
            }
            let Some(tail) = &branch.tail else {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "nonconstant compile-time Text expression",
                ));
            };
            text_expression(project, file, tail, stack)
        }
        _ => Err(Diagnostic::new(
            value.token.offset,
            "nonconstant compile-time Text expression",
        )),
    }
}

fn expression(
    project: &Project,
    file: usize,
    ty: Type,
    value: &syntax::Expression,
    stack: &mut Vec<(usize, usize)>,
) -> syntax::Result<Data> {
    let invalid = || Diagnostic::new(value.token.offset, "nonconstant compile-time expression");
    let data = match &value.kind {
        E::Literal => literal(ty, &value.token)?,
        E::Name => {
            let other = expression_constant(project, file, &value.token, stack)
                .map_err(|error| {
                    Diagnostic::new(
                        value.token.offset,
                        format!("invalid referenced constant: {}", error.message),
                    )
                })?
                .ok_or_else(|| {
                    Diagnostic::new(value.token.offset, "unknown compile-time constant")
                })?;
            if other.ty != Kind::Scalar(ty) {
                return Err(Diagnostic::new(
                    value.token.offset,
                    "compile-time constants require matching types",
                ));
            }
            other.data
        }
        E::Not(inner) if ty == Type::Bool => {
            let Data::Bool(inner) = expression(project, file, ty, inner, stack)? else {
                return Err(invalid());
            };
            Data::Bool(!inner)
        }
        E::Unary(inner) if value.token.text == "-" => {
            if let Type::Float(format) = ty {
                let Data::Float(bits) = expression(project, file, ty, inner, stack)? else {
                    return Err(invalid());
                };
                return Ok(Data::Float(bits ^ (1_u64 << (format.bits() - 1))));
            }
            if matches!(inner.kind, E::Literal)
                && inner.token.text.starts_with(|ch: char| ch.is_ascii_digit())
            {
                let Type::Integer(integer) = ty else {
                    return Err(invalid());
                };
                let text = crate::check::integer(
                    &format!("-{}", inner.token.text),
                    value.token.offset,
                    integer,
                )?;
                return Ok(Data::Integer(
                    BigInt::parse_bytes(text.as_bytes(), 10).ok_or_else(invalid)?,
                ));
            }
            let Data::Integer(inner) = expression(project, file, ty, inner, stack)? else {
                return Err(invalid());
            };
            Data::Integer(-inner)
        }
        E::Call(callee, args) => {
            eval_comptime_call(project, file, callee, args, value.token.offset)?
                .ok_or_else(invalid)?
        }
        E::If {
            comptime: true,
            condition,
            yes,
            no,
        } => {
            let Data::Bool(taken) = expression(project, file, Type::Bool, condition, stack)? else {
                return Err(invalid());
            };
            let branch = if taken { yes } else { no };
            if !branch.statements.is_empty() {
                return Err(invalid());
            }
            let Some(tail) = &branch.tail else {
                return Err(invalid());
            };
            return expression(project, file, ty, tail, stack);
        }
        E::Binary(left, right) => {
            let op = value.token.text.as_str();
            if ty == Type::Bool && (op == "&&" || op == "||") {
                let Data::Bool(lb) = expression(project, file, Type::Bool, left, stack)? else {
                    return Err(invalid());
                };
                if op == "&&" && !lb {
                    Data::Bool(false)
                } else if op == "||" && lb {
                    Data::Bool(true)
                } else {
                    expression(project, file, Type::Bool, right, stack)?
                }
            } else if ty == Type::Bool && matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=") {
                eval_ast_scalar(project, file, value, stack, &|_| None, Some(Type::Bool))?
                    .ok_or_else(invalid)?
                    .data
            } else {
                let left = expression(project, file, ty, left, stack)?;
                let right = expression(project, file, ty, right, stack)?;
                binary(&value.token, left, right)?
            }
        }
        _ => return Err(invalid()),
    };
    match (ty, &data) {
        (Type::Bool, Data::Bool(_)) | (Type::Float(_), Data::Float(_)) => {}
        (Type::Integer(integer), Data::Integer(number)) => {
            crate::check::integer(&number.to_string(), value.token.offset, integer)?;
        }
        _ => {
            return Err(Diagnostic::new(
                value.token.offset,
                "constant type mismatch",
            ));
        }
    }
    Ok(data)
}

fn literal(ty: Type, token: &Token) -> syntax::Result<Data> {
    if let Type::Float(format) = ty {
        return crate::arithmetic::float::literal(&token.text, format)
            .map(Data::Float)
            .map_err(|error| Diagnostic::new(token.offset, error));
    }
    match token.text.as_str() {
        "true" => Ok(Data::Bool(true)),
        "false" => Ok(Data::Bool(false)),
        text if text.starts_with("b'") => {
            if !matches!(ty, Type::Integer(integer) if !integer.signed && integer.bits == 8) {
                return Err(Diagnostic::new(token.offset, "byte character has type u8"));
            }
            Ok(Data::Integer(BigInt::from(syntax::decode_byte_character(
                token,
            )?)))
        }
        text => {
            let Type::Integer(integer) = ty else {
                return Err(Diagnostic::new(token.offset, "constant type mismatch"));
            };
            let text = crate::check::integer(text, token.offset, integer)?;
            Ok(Data::Integer(
                BigInt::parse_bytes(text.as_bytes(), 10).ok_or_else(|| {
                    Diagnostic::new(token.offset, "malformed compile-time integer")
                })?,
            ))
        }
    }
}

fn binary(token: &Token, left: Data, right: Data) -> syntax::Result<Data> {
    let invalid = || Diagnostic::new(token.offset, "nonconstant compile-time expression");
    match (left, right, token.text.as_str()) {
        (Data::Bool(left), Data::Bool(right), "&&") => Ok(Data::Bool(left && right)),
        (Data::Bool(left), Data::Bool(right), "||") => Ok(Data::Bool(left || right)),
        (Data::Integer(left), Data::Integer(right), op) => {
            let result = match op {
                "+" => left + right,
                "-" => left - right,
                "*" => left * right,
                "/" if right != BigInt::from(0) => left / right,
                "%" if right != BigInt::from(0) => left % right,
                _ => return Err(invalid()),
            };
            Ok(Data::Integer(result))
        }
        _ => Err(invalid()),
    }
}

pub fn length(project: &Project, file: usize, token: &Token) -> syntax::Result<usize> {
    if token.text.starts_with(|ch: char| ch.is_ascii_digit()) {
        return crate::aggregate::literal_length(token, project.settings.pointer_bits);
    }
    let value = expression_constant(project, file, token, &mut Vec::new())?.ok_or_else(|| {
        Diagnostic::new(
            token.offset,
            "array length requires a compile-time constant",
        )
    })?;
    integer_length(
        &value.integer(token.offset)?,
        token,
        project.settings.pointer_bits,
    )
}

pub fn integer_length(value: &str, token: &Token, pointer_bits: u8) -> syntax::Result<usize> {
    let integer = crate::arithmetic::integer::Integer {
        signed: false,
        bits: pointer_bits,
        index: true,
    };
    crate::check::integer(value, token.offset, integer)
        .map_err(|_| Diagnostic::new(token.offset, "array length is outside target usize range"))?
        .parse()
        .map_err(|_| Diagnostic::new(token.offset, "array length is outside target usize range"))
}

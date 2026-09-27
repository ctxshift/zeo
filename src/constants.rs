use crate::check::Type;
use crate::diagnostics::Failure;
use crate::project::Project;
use crate::syntax::{self, Diagnostic, ExpressionKind as E, Token, TypeKind, Visibility};
use num_bigint::BigInt;
use std::collections::HashMap;

#[derive(Clone)]
pub enum Data {
    Integer(BigInt),
    Bool(bool),
    Float(u64),
    Text(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Scalar(Type),
    Text,
}

impl Kind {
    pub fn name(self) -> String {
        match self {
            Self::Scalar(ty) => ty.name(),
            Self::Text => "Text".into(),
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
            let other = resolve(project, file, &value.token, stack)?.ok_or_else(|| {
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
            let other = resolve(project, file, &value.token, stack)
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
        E::Binary(left, right) => {
            let left = expression(project, file, ty, left, stack)?;
            let right = expression(project, file, ty, right, stack)?;
            binary(&value.token, left, right)?
        }
        _ => return Err(invalid()),
    };
    match (ty, &data) {
        (Type::Bool, Data::Bool(_)) => {}
        (Type::Float(_), Data::Float(_)) => {}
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
    let value = lookup(project, file, token)?.ok_or_else(|| {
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

pub fn checked(value: &crate::check::Expression, locals: &HashMap<usize, Data>) -> Option<Data> {
    use crate::check::ExpressionKind as E;
    let data = match &value.kind {
        E::Integer(text) => Data::Integer(BigInt::parse_bytes(text.as_bytes(), 10)?),
        E::Bool(value) => Data::Bool(*value),
        E::Local(id) => locals.get(id)?.clone(),
        E::Comptime(inner, _) => checked(inner, locals)?,
        E::Not(inner) => {
            let Data::Bool(inner) = checked(inner, locals)? else {
                return None;
            };
            Data::Bool(!inner)
        }
        E::Unary(op, inner) if op == "-" => {
            let Data::Integer(inner) = checked(inner, locals)? else {
                return None;
            };
            Data::Integer(-inner)
        }
        E::Binary(op, left, right) => {
            let left = checked(left, locals)?;
            let right = checked(right, locals)?;
            match (left, right, op.as_str()) {
                (Data::Bool(left), Data::Bool(right), "&&") => Data::Bool(left && right),
                (Data::Bool(left), Data::Bool(right), "||") => Data::Bool(left || right),
                (Data::Integer(left), Data::Integer(right), "+") => Data::Integer(left + right),
                (Data::Integer(left), Data::Integer(right), "-") => Data::Integer(left - right),
                (Data::Integer(left), Data::Integer(right), "*") => Data::Integer(left * right),
                (Data::Integer(left), Data::Integer(right), "/") if right != BigInt::from(0) => {
                    Data::Integer(left / right)
                }
                (Data::Integer(left), Data::Integer(right), "%") if right != BigInt::from(0) => {
                    Data::Integer(left % right)
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    match (value.ty, &data) {
        (Type::Bool, Data::Bool(_)) => Some(data),
        (Type::Integer(integer), Data::Integer(number))
            if crate::check::integer(&number.to_string(), 0, integer).is_ok() =>
        {
            Some(data)
        }
        _ => None,
    }
}

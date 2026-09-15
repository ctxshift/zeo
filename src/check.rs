use crate::project::{Project, symbol};
use crate::syntax::Visibility;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::syntax::{self, Diagnostic, ExpressionKind as E, Result, Statement as S, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    Bool,
    I32,
    Void,
}

impl Type {
    fn parse(token: &Token) -> Result<Self> {
        match token.text.as_str() {
            "bool" => Ok(Self::Bool),
            "i32" => Ok(Self::I32),
            "void" => Ok(Self::Void),
            _ => Err(Diagnostic::new(
                token.offset,
                format!("unsupported type '{}'", token.text),
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::I32 => "i32",
            Self::Void => "void",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Program {
    pub functions: Vec<Function>,
    pub main: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Function {
    pub offset: usize,
    pub symbol: String,
    pub file: usize,
    pub private: bool,
    pub parameters: Vec<(usize, Type)>,
    pub result: Type,
    pub body: Vec<Statement>,
}

#[derive(Serialize, Deserialize)]
pub enum Statement {
    Local(usize, Expression),
    Return(Option<Expression>),
    If(Expression, Vec<Statement>, Vec<Statement>),
    While(Expression, Vec<Statement>),
    Break,
    Continue,
    Block(Vec<Statement>),
    Expression(Expression),
}

#[derive(Serialize, Deserialize)]
pub struct Expression {
    pub ty: Type,
    pub kind: ExpressionKind,
}

#[derive(Serialize, Deserialize)]
pub enum ExpressionKind {
    Bool(bool),
    Integer(i32),
    Void,
    Local(usize),
    Not(Box<Expression>),
    Binary(String, Box<Expression>, Box<Expression>),
    Call(usize, Vec<Expression>),
    Assign(usize, Box<Expression>),
}

#[derive(Clone)]
struct Signature {
    id: usize,
    parameters: Vec<Type>,
    result: Type,
}

#[derive(Clone, Copy)]
struct Binding {
    id: usize,
    ty: Type,
    mutable: bool,
}

struct Checker<'a> {
    signatures: &'a HashMap<String, Signature>,
    forbidden: &'a HashMap<String, String>,
    scopes: Vec<HashMap<String, Binding>>,
    next_local: usize,
    result: Type,
    loops: usize,
}

pub fn check(project: &Project) -> std::result::Result<Program, String> {
    let declarations: Vec<_> = project
        .sources
        .iter()
        .enumerate()
        .flat_map(|(file, source)| {
            source
                .unit
                .functions
                .iter()
                .map(move |function| (file, function))
        })
        .collect();
    let mut signatures = Vec::new();
    let mut shared = HashMap::new();
    let mut local = HashMap::new();
    for (id, &(file, function)) in declarations.iter().enumerate() {
        let source = &project.sources[file];
        let result = (|| -> Result<Signature> {
            let previous = local.insert((file, function.name.text.clone()), (file, function.name.offset));
            let previous = previous.or_else(|| if function.visibility != Visibility::Private {
                shared.insert((source.module.clone(), function.name.text.clone()), (file, function.name.offset))
            } else { None });
            if let Some((earlier_file, earlier_offset)) = previous {
                return Err(Diagnostic::new(function.name.offset, format!("duplicate function '{}'; each scope permits one declaration with this name\nnote: {}: first declared here", function.name.text, project.sources[earlier_file].location(earlier_offset))));
            }
            let mut parameters = Vec::new();
            for (_, token) in &function.parameters {
                let ty = Type::parse(token)?;
                if ty == Type::Void {
                    return Err(Diagnostic::new(
                        token.offset,
                        "void parameters are not supported",
                    ));
                }
                parameters.push(ty);
            }
            Ok(Signature {
                id,
                parameters,
                result: Type::parse(&function.result)?,
            })
        })()
        .map_err(|e| source.diagnostic(e))?;
        signatures.push(result);
    }
    let entries: Vec<_> = declarations
        .iter()
        .enumerate()
        .filter(|(_, (file, function))| {
            project.sources[*file].module == project.entry && function.name.text == "main"
        })
        .map(|(id, _)| id)
        .collect();
    if entries.len() != 1 {
        return Err(project.sources[0].diagnostic(Diagnostic::new(
            0,
            if entries.is_empty() {
                "missing entry point: fn main() -> i32"
            } else {
                "ambiguous entry point: fn main() -> i32"
            },
        )));
    }
    let main = entries[0];
    if !signatures[main].parameters.is_empty() || signatures[main].result != Type::I32 {
        return Err(
            project.sources[declarations[main].0].diagnostic(Diagnostic::new(
                declarations[main].1.name.offset,
                "entry point must be fn main() -> i32",
            )),
        );
    }
    let mut checked = Vec::new();
    for &(file, function) in &declarations {
        let source = &project.sources[file];
        let mut visible = HashMap::new();
        let mut forbidden = HashMap::new();
        // Shared module declarations first; this file's private declarations
        // then take precedence within their own visibility boundary.
        for private in [false, true] {
            for (id, &(other_file, other)) in declarations.iter().enumerate() {
                if (other.visibility == Visibility::Private) != private {
                    continue;
                }
                if project.sources[other_file].module == source.module {
                    if !private || other_file == file {
                        visible.insert(other.name.text.clone(), signatures[id].clone());
                    } else {
                        forbidden.insert(other.name.text.clone(), format!("function '{}' is not visible: file-private functions can only be called from their defining file\nnote: {}: private function declared here", other.name.text, project.sources[other_file].location(other.name.offset)));
                    }
                }
                for import in &source.unit.imports {
                    if project.sources[other_file].module == source.imports[&import.alias.text] {
                        let name = format!("{}.{}", import.alias.text, other.name.text);
                        if other.visibility == Visibility::Public {
                            visible.insert(name, signatures[id].clone());
                        } else {
                            forbidden.insert(name.clone(), format!("function '{name}' is not visible: only public functions can be called across modules\nnote: {}: {} function declared here", project.sources[other_file].location(other.name.offset), if private { "file-private" } else { "module-visible" }));
                        }
                    }
                }
            }
        }
        let signature = &visible[&function.name.text];
        let body = (|| -> Result<Function> {
            let mut checker = Checker {
                signatures: &visible,
                forbidden: &forbidden,
                scopes: vec![HashMap::new()],
                next_local: 0,
                result: signature.result,
                loops: 0,
            };
            let mut parameters = Vec::new();
            for ((name, _), &ty) in function.parameters.iter().zip(&signature.parameters) {
                parameters.push((checker.bind(name, ty, false)?, ty));
            }
            let (body, returns) = checker.statements(&function.body)?;
            if signature.result != Type::Void && !returns {
                return Err(Diagnostic::new(
                    function.name.offset,
                    format!(
                        "function may reach its end without returning {}",
                        signature.result.name()
                    ),
                ));
            }
            let identity = if function.visibility == Visibility::Private {
                &source.logical
            } else {
                &source.module
            };
            Ok(Function {
                offset: function.name.offset,
                symbol: symbol(&format!("{identity}\0{}", function.name.text)),
                file,
                private: function.visibility == Visibility::Private,
                parameters,
                result: signature.result,
                body,
            })
        })()
        .map_err(|e| source.diagnostic(e))?;
        checked.push(body);
    }
    Ok(Program {
        functions: checked,
        main,
    })
}

impl Checker<'_> {
    fn bind(&mut self, name: &Token, ty: Type, mutable: bool) -> Result<usize> {
        let scope = self.scopes.last_mut().unwrap();
        if scope.contains_key(&name.text) {
            return Err(Diagnostic::new(
                name.offset,
                "duplicate binding in this scope",
            ));
        }
        let id = self.next_local;
        self.next_local += 1;
        scope.insert(name.text.clone(), Binding { id, ty, mutable });
        Ok(id)
    }

    fn lookup(&self, name: &Token) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name.text).copied())
    }

    fn block(&mut self, statements: &[syntax::Statement]) -> Result<(Vec<Statement>, bool)> {
        self.scopes.push(HashMap::new());
        let result = self.statements(statements);
        self.scopes.pop();
        result
    }

    fn statements(&mut self, statements: &[syntax::Statement]) -> Result<(Vec<Statement>, bool)> {
        let mut checked = Vec::new();
        let mut returns = false;
        for statement in statements {
            let mut exits = false;
            checked.push(match statement {
                S::Local {
                    name,
                    mutable,
                    ty,
                    value,
                } => {
                    let value = self.expression(value)?;
                    if value.ty == Type::Void {
                        return Err(Diagnostic::new(
                            name.offset,
                            "void bindings are not supported",
                        ));
                    }
                    if let Some(token) = ty {
                        require(value.ty, Type::parse(token)?, token.offset)?;
                    }
                    Statement::Local(self.bind(name, value.ty, *mutable)?, value)
                }
                S::Return(token, value) => {
                    let value = value
                        .as_ref()
                        .map(|value| self.expression(value))
                        .transpose()?;
                    require(
                        value.as_ref().map_or(Type::Void, |value| value.ty),
                        self.result,
                        token.offset,
                    )?;
                    exits = true;
                    Statement::Return(value)
                }
                S::If(condition, yes, no) => {
                    let condition = self.condition(condition)?;
                    let (yes, yes_returns) = self.block(yes)?;
                    let (no, no_returns) = self.block(no)?;
                    exits = yes_returns && no_returns;
                    Statement::If(condition, yes, no)
                }
                S::While(condition, body) => {
                    let condition = self.condition(condition)?;
                    self.loops += 1;
                    let (body, _) = self.block(body)?;
                    self.loops -= 1;
                    Statement::While(condition, body)
                }
                S::Break(token) | S::Continue(token) => {
                    if self.loops == 0 {
                        return Err(Diagnostic::new(token.offset, "loop control outside a loop"));
                    }
                    if matches!(statement, S::Break(_)) {
                        Statement::Break
                    } else {
                        Statement::Continue
                    }
                }
                S::Block(body) => {
                    let (body, body_returns) = self.block(body)?;
                    exits = body_returns;
                    Statement::Block(body)
                }
                S::Expression(value) => Statement::Expression(self.expression(value)?),
            });
            returns |= exits;
        }
        Ok((checked, returns))
    }

    fn condition(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let checked = self.expression(value)?;
        require(checked.ty, Type::Bool, value.token.offset)?;
        Ok(checked)
    }

    fn expression(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let offset = value.token.offset;
        let (ty, kind) = match &value.kind {
            E::Literal => match value.token.text.as_str() {
                "true" | "false" => (Type::Bool, ExpressionKind::Bool(value.token.text == "true")),
                text => (Type::I32, ExpressionKind::Integer(integer(text, offset)?)),
            },
            E::Void => (Type::Void, ExpressionKind::Void),
            E::Name => {
                let binding = self.lookup(&value.token).ok_or_else(|| {
                    Diagnostic::new(offset, format!("unknown binding '{}'", value.token.text))
                })?;
                (binding.ty, ExpressionKind::Local(binding.id))
            }
            E::Not(inner) => (
                Type::Bool,
                ExpressionKind::Not(Box::new(self.condition(inner)?)),
            ),
            E::Binary(left, right) => {
                let left = self.expression(left)?;
                let right = self.expression(right)?;
                let op = &value.token.text;
                match op.as_str() {
                    "&&" | "||" => {
                        require(left.ty, Type::Bool, offset)?;
                        require(right.ty, Type::Bool, offset)?;
                    }
                    "==" | "!=" if left.ty != Type::Void => require(right.ty, left.ty, offset)?,
                    "<" | "<=" | ">" | ">=" => {
                        require(left.ty, Type::I32, offset)?;
                        require(right.ty, Type::I32, offset)?;
                    }
                    _ => return Err(Diagnostic::new(offset, "cannot compare void values")),
                }
                (
                    Type::Bool,
                    ExpressionKind::Binary(op.clone(), Box::new(left), Box::new(right)),
                )
            }
            E::Call(callee, arguments) => {
                if !matches!(callee.kind, E::Name)
                    || self
                        .lookup(&Token {
                            text: callee.token.text.split('.').next().unwrap().into(),
                            offset: callee.token.offset,
                        })
                        .is_some()
                {
                    return Err(Diagnostic::new(
                        callee.token.offset,
                        "expected a function name",
                    ));
                }
                let signature = self.signatures.get(&callee.token.text).ok_or_else(|| {
                    Diagnostic::new(
                        callee.token.offset,
                        self.forbidden
                            .get(&callee.token.text)
                            .cloned()
                            .unwrap_or_else(|| format!("unknown function '{}'", callee.token.text)),
                    )
                })?;
                if arguments.len() != signature.parameters.len() {
                    return Err(Diagnostic::new(
                        offset,
                        format!(
                            "expected {} arguments, found {}",
                            signature.parameters.len(),
                            arguments.len()
                        ),
                    ));
                }
                let mut checked = Vec::new();
                for (argument, &ty) in arguments.iter().zip(&signature.parameters) {
                    let value = self.expression(argument)?;
                    require(value.ty, ty, argument.token.offset)?;
                    checked.push(value);
                }
                (
                    signature.result,
                    ExpressionKind::Call(signature.id, checked),
                )
            }
            E::Assign(target, value) => {
                if !matches!(target.kind, E::Name) {
                    return Err(Diagnostic::new(
                        offset,
                        "assignment requires a mutable binding",
                    ));
                }
                let binding = self
                    .lookup(&target.token)
                    .ok_or_else(|| Diagnostic::new(target.token.offset, "unknown binding"))?;
                if !binding.mutable {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot assign to a const binding or parameter",
                    ));
                }
                let checked = self.expression(value)?;
                require(checked.ty, binding.ty, value.token.offset)?;
                (
                    Type::Void,
                    ExpressionKind::Assign(binding.id, Box::new(checked)),
                )
            }
        };
        Ok(Expression { ty, kind })
    }
}

fn require(actual: Type, expected: Type, offset: usize) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(Diagnostic::new(
            offset,
            format!("expected {}, found {}", expected.name(), actual.name()),
        ))
    }
}

fn integer(text: &str, offset: usize) -> Result<i32> {
    let (negative, digits) = text
        .strip_prefix('-')
        .map_or((false, text), |digits| (true, digits));
    let (radix, digits) = if let Some(digits) = digits.strip_prefix("0x") {
        (16, digits)
    } else if let Some(digits) = digits.strip_prefix("0o") {
        (8, digits)
    } else if let Some(digits) = digits.strip_prefix("0b") {
        (2, digits)
    } else {
        (10, digits)
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
        || !digits.chars().all(|c| c == '_' || c.is_digit(radix))
    {
        return Err(Diagnostic::new(offset, "malformed integer literal"));
    }
    let magnitude = i64::from_str_radix(&digits.replace('_', ""), radix)
        .map_err(|_| Diagnostic::new(offset, "integer literal is outside i32 range"))?;
    i32::try_from(if negative { -magnitude } else { magnitude })
        .map_err(|_| Diagnostic::new(offset, "integer literal is outside i32 range"))
}

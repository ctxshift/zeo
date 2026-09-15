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
            _ => Err(
                Diagnostic::new(token.offset, format!("unsupported type '{}'", token.text))
                    .end(token.end),
            ),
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
    file: usize,
    offset: usize,
    parameter_offsets: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Binding {
    id: usize,
    ty: Type,
    mutable: bool,
    offset: usize,
    type_offset: usize,
}

struct Checker<'a> {
    project: &'a Project,
    signatures: &'a HashMap<String, Signature>,
    forbidden: &'a HashMap<String, (String, usize, usize, String)>,
    scopes: Vec<HashMap<String, Binding>>,
    next_local: usize,
    result: Type,
    result_offset: usize,
    loops: usize,
}

pub fn check(project: &Project) -> std::result::Result<Program, crate::diagnostics::Failure> {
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
    let mut failures = crate::diagnostics::Failure::default();
    for (id, &(file, function)) in declarations.iter().enumerate() {
        let source = &project.sources[file];
        let result = (|| -> Result<Signature> {
            let previous = local.insert((file, function.name.text.clone()), (file, function.name.offset));
            let previous = previous.or_else(|| if function.visibility != Visibility::Private {
                shared.insert((source.module.clone(), function.name.text.clone()), (file, function.name.offset))
            } else { None });
            if let Some((earlier_file, earlier_offset)) = previous {
                return Err(Diagnostic::new(function.name.offset, format!("duplicate function '{}'; each scope permits one declaration with this name", function.name.text)).code("E0202").related(project.sources[earlier_file].label(earlier_offset, "first declared here")));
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
                file,
                offset: function.name.offset,
                parameter_offsets: function.parameters.iter().map(|(_, ty)| ty.offset).collect(),
            })
        })()
        .map_err(|e| source.diagnostic(e.default_code("E0302")));
        match result {
            Ok(signature) => signatures.push(signature),
            Err(error) => failures.append(error),
        }
        if failures.diagnostics.len() == crate::diagnostics::LIMIT {
            break;
        }
    }
    if !failures.diagnostics.is_empty() {
        return Err(failures);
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
                        forbidden.insert(other.name.text.clone(), (format!("function '{}' is not visible: file-private functions can only be called from their defining file", other.name.text), other_file, other.name.offset, "private function declared here".into()));
                    }
                }
                for import in &source.unit.imports {
                    if project.sources[other_file].module == source.imports[&import.alias.text] {
                        let name = format!("{}.{}", import.alias.text, other.name.text);
                        if other.visibility == Visibility::Public {
                            visible.insert(name, signatures[id].clone());
                        } else {
                            forbidden.insert(name.clone(), (format!("function '{name}' is not visible: only public functions can be called across modules"), other_file, other.name.offset, format!("{} function declared here", if private { "file-private" } else { "module-visible" })));
                        }
                    }
                }
            }
        }
        let signature = &visible[&function.name.text];
        let body = (|| -> Result<Function> {
            let mut checker = Checker {
                project,
                signatures: &visible,
                forbidden: &forbidden,
                scopes: vec![HashMap::new()],
                next_local: 0,
                result: signature.result,
                result_offset: function.result.offset,
                loops: 0,
            };
            let mut parameters = Vec::new();
            for ((name, token), &ty) in function.parameters.iter().zip(&signature.parameters) {
                parameters.push((checker.bind(name, ty, false, token.offset)?, ty));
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
        .map_err(|e| source.diagnostic(e.default_code("E0302")));
        match body {
            Ok(body) => checked.push(body),
            Err(error) => failures.append(error),
        }
        if failures.diagnostics.len() == crate::diagnostics::LIMIT {
            break;
        }
    }
    if !failures.diagnostics.is_empty() {
        return Err(failures);
    }
    Ok(Program {
        functions: checked,
        main,
    })
}

impl Checker<'_> {
    fn unknown<'a>(
        &self,
        token: &Token,
        kind: &str,
        names: impl Iterator<Item = &'a str>,
    ) -> Diagnostic {
        let mut diagnostic =
            Diagnostic::new(token.offset, format!("unknown {kind} '{}'", token.text))
                .end(token.end)
                .code("E0201");
        let mut candidates: Vec<_> = names
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter_map(|name| {
                if token.text.len() > 128 || name.len() > 128 {
                    return None;
                }
                let distance = edit_distance(&token.text, name);
                (distance <= 2).then_some((distance, name))
            })
            .collect();
        candidates.sort();
        if let Some(&(distance, name)) = candidates.first()
            && candidates.get(1).is_none_or(|next| next.0 > distance)
        {
            diagnostic = diagnostic.suggestion(
                token.offset,
                token.end,
                name,
                &format!(
                    "If you meant '{name}', replace '{}' with '{name}'.",
                    token.text
                ),
            );
        } else {
            diagnostic = diagnostic.note(format!(
                "Check the spelling and ensure the {kind} is declared and visible in this scope."
            ));
        }
        diagnostic
    }
    fn bind(&mut self, name: &Token, ty: Type, mutable: bool, type_offset: usize) -> Result<usize> {
        let scope = self.scopes.last_mut().unwrap();
        if let Some(previous) = scope.get(&name.text) {
            return Err(
                Diagnostic::new(name.offset, "duplicate binding in this scope")
                    .code("E0202")
                    .local(previous.offset, "first binding declared here"),
            );
        }
        let id = self.next_local;
        self.next_local += 1;
        scope.insert(
            name.text.clone(),
            Binding {
                id,
                ty,
                mutable,
                offset: name.offset,
                type_offset,
            },
        );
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
                    let value_span = value.span();
                    let value = self.expression(value)?;
                    if value.ty == Type::Void {
                        return Err(Diagnostic::new(
                            name.offset,
                            "void bindings are not supported",
                        ));
                    }
                    if let Some(token) = ty {
                        require(value.ty, Type::parse(token)?, value_span)
                            .map_err(|e| e.local(token.offset, "binding type declared here"))?;
                    }
                    Statement::Local(
                        self.bind(
                            name,
                            value.ty,
                            *mutable,
                            ty.as_ref().map_or(name.offset, |token| token.offset),
                        )?,
                        value,
                    )
                }
                S::Return(token, value) => {
                    let value_span = value
                        .as_ref()
                        .map_or(token.offset..token.end, |value| value.span());
                    let value = value
                        .as_ref()
                        .map(|value| self.expression(value))
                        .transpose()?;
                    require(
                        value.as_ref().map_or(Type::Void, |value| value.ty),
                        self.result,
                        value_span,
                    )
                    .map_err(|e| e.local(self.result_offset, "return type declared here"))?;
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
        require(checked.ty, Type::Bool, value.span())?;
        Ok(checked)
    }

    fn expression(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let offset = value.token.offset;
        let (ty, kind) = match &value.kind {
            E::Literal => match value.token.text.as_str() {
                "true" | "false" => (Type::Bool, ExpressionKind::Bool(value.token.text == "true")),
                text => (
                    Type::I32,
                    ExpressionKind::Integer(
                        integer(text, offset).map_err(|error| error.end(value.token.end))?,
                    ),
                ),
            },
            E::Void => (Type::Void, ExpressionKind::Void),
            E::Name => {
                let binding = self.lookup(&value.token).ok_or_else(|| {
                    self.unknown(
                        &value.token,
                        "binding",
                        self.scopes
                            .iter()
                            .flat_map(|scope| scope.keys().map(String::as_str)),
                    )
                })?;
                (binding.ty, ExpressionKind::Local(binding.id))
            }
            E::Not(inner) => (
                Type::Bool,
                ExpressionKind::Not(Box::new(self.condition(inner)?)),
            ),
            E::Binary(left, right) => {
                let left_span = left.span();
                let right_span = right.span();
                let left = self.expression(left)?;
                let right = self.expression(right)?;
                let op = &value.token.text;
                match op.as_str() {
                    "&&" | "||" => {
                        require(left.ty, Type::Bool, left_span)?;
                        require(right.ty, Type::Bool, right_span)?;
                    }
                    "==" | "!=" if left.ty != Type::Void => require(right.ty, left.ty, right_span)
                        .map_err(|e| {
                            e.local(
                                left_span.start,
                                "left operand establishes the comparison type",
                            )
                        })?,
                    "<" | "<=" | ">" | ">=" => {
                        require(left.ty, Type::I32, left_span)?;
                        require(right.ty, Type::I32, right_span)?;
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
                            end: callee.token.end,
                        })
                        .is_some()
                {
                    return Err(
                        Diagnostic::new(callee.token.offset, "expected a function name")
                            .end(callee.token.end),
                    );
                }
                let signature = self.signatures.get(&callee.token.text).ok_or_else(|| {
                    if let Some((message, file, offset, label)) =
                        self.forbidden.get(&callee.token.text)
                    {
                        Diagnostic::new(callee.token.offset, message.clone())
                            .end(callee.token.end)
                            .code("E0203")
                            .related(self.project.sources[*file].label(*offset, label))
                    } else {
                        self.unknown(
                            &callee.token,
                            "function",
                            self.signatures.keys().map(String::as_str),
                        )
                    }
                })?;
                if arguments.len() != signature.parameters.len() {
                    return Err(Diagnostic::new(
                        offset,
                        format!(
                            "expected {} arguments, found {}",
                            signature.parameters.len(),
                            arguments.len()
                        ),
                    )
                    .code("E0302")
                    .related(
                        self.project.sources[signature.file]
                            .label(signature.offset, "function declared here"),
                    ));
                }
                let mut checked = Vec::new();
                for (index, (argument, &ty)) in
                    arguments.iter().zip(&signature.parameters).enumerate()
                {
                    let value = self.expression(argument)?;
                    require(value.ty, ty, argument.span()).map_err(|e| {
                        e.related(self.project.sources[signature.file].label(
                            signature.parameter_offsets[index],
                            "parameter type declared here",
                        ))
                    })?;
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
                let binding = self.lookup(&target.token).ok_or_else(|| {
                    self.unknown(
                        &target.token,
                        "binding",
                        self.scopes
                            .iter()
                            .flat_map(|scope| scope.keys().map(String::as_str)),
                    )
                })?;
                if !binding.mutable {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot assign to a const binding or parameter",
                    ).code("E0302").local(binding.offset, "immutable binding declared here").note("If this value is intended to change, declare a mutable local with var; parameters cannot be reassigned."));
                }
                let checked = self.expression(value)?;
                require(checked.ty, binding.ty, value.span())
                    .map_err(|e| e.local(binding.type_offset, "binding type established here"))?;
                (
                    Type::Void,
                    ExpressionKind::Assign(binding.id, Box::new(checked)),
                )
            }
        };
        Ok(Expression { ty, kind })
    }
}

fn edit_distance(left: &str, right: &str) -> usize {
    let mut row: Vec<_> = (0..=right.len()).collect();
    for (i, a) in left.bytes().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, b) in right.bytes().enumerate() {
            let old = row[j + 1];
            row[j + 1] = (previous + usize::from(a != b))
                .min(row[j] + 1)
                .min(old + 1);
            previous = old;
        }
    }
    row[right.len()]
}

fn require(actual: Type, expected: Type, span: std::ops::Range<usize>) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(Diagnostic::new(
            span.start,
            format!("expected {}, found {}", expected.name(), actual.name()),
        )
        .end(span.end)
        .code("E0301"))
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

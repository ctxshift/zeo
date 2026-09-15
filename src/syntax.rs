pub use crate::diagnostics::Diagnostic;

pub type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Clone)]
pub struct Token {
    pub text: String,
    pub offset: usize,
    pub end: usize,
}

pub struct Function {
    pub name: Token,
    pub visibility: Visibility,
    pub parameters: Vec<(Token, Token)>,
    pub result: Token,
    pub body: Vec<Statement>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Module,
    Public,
    Private,
}

pub struct Import {
    pub path: Token,
    pub alias: Token,
}

pub struct Unit {
    pub imports: Vec<Import>,
    pub functions: Vec<Function>,
}

pub enum Statement {
    Local {
        name: Token,
        mutable: bool,
        ty: Option<Token>,
        value: Expression,
    },
    Return(Token, Option<Expression>),
    If(Expression, Vec<Statement>, Vec<Statement>),
    While(Expression, Vec<Statement>),
    Break(Token),
    Continue(Token),
    Block(Vec<Statement>),
    Expression(Expression),
}

pub struct Expression {
    pub token: Token,
    pub kind: ExpressionKind,
}

impl Expression {
    pub fn span(&self) -> std::ops::Range<usize> {
        match &self.kind {
            ExpressionKind::Binary(left, right) | ExpressionKind::Assign(left, right) => {
                left.span().start..right.span().end
            }
            ExpressionKind::Call(callee, _) => callee.span().start..self.token.end,
            ExpressionKind::Not(inner) | ExpressionKind::Unary(inner) => {
                self.token.offset..inner.span().end
            }
            _ => self.token.offset..self.token.end,
        }
    }
}

pub enum ExpressionKind {
    Literal,
    Name,
    Void,
    Not(Box<Expression>),
    Unary(Box<Expression>),
    Binary(Box<Expression>, Box<Expression>),
    Call(Box<Expression>, Vec<Expression>),
    Assign(Box<Expression>, Box<Expression>),
}

pub fn parse(source: &str) -> std::result::Result<Unit, Vec<Diagnostic>> {
    let mut parser = Parser {
        tokens: lex(source).map_err(|error| vec![error])?,
        index: 0,
    };
    let mut functions = Vec::new();
    let mut imports = Vec::new();
    let mut errors = Vec::new();
    while !parser.at("") {
        let start = parser.index;
        let result = (|| -> Result<()> {
            if parser.at("use") {
                parser.take();
                let path = parser.path()?;
                let alias = if parser.at("as") {
                    parser.take();
                    parser.name()?
                } else {
                    Token {
                        text: path.text.rsplit('.').next().unwrap().into(),
                        offset: parser.tokens[parser.index - 1].offset,
                        end: path.end,
                    }
                };
                parser.expect(";")?;
                imports.push(Import { path, alias });
                return Ok(());
            }
            let visibility = if parser.at("pub") {
                parser.take();
                Visibility::Public
            } else if parser.at("private") {
                parser.take();
                Visibility::Private
            } else {
                Visibility::Module
            };
            parser.expect("fn")?;
            let name = parser.name()?;
            parser.expect("(")?;
            let mut parameters = Vec::new();
            while !parser.at(")") {
                let name = parser.name()?;
                parser.expect(":")?;
                parameters.push((name, parser.take()));
                if !parser.comma()? {
                    break;
                }
            }
            parser.expect(")")?;
            parser.expect("->")?;
            let result = parser.take();
            let body = parser.block()?;
            functions.push(Function {
                name,
                visibility,
                parameters,
                result,
                body,
            });
            Ok(())
        })();
        if let Err(error) = result {
            errors.push(error);
            if errors.len() == crate::diagnostics::LIMIT {
                break;
            }
            if parser.index == start {
                parser.take();
            }
            while !parser.at("") && !parser.at("fn") && !parser.at("pub") && !parser.at("private") {
                parser.take();
            }
        }
    }
    if errors.is_empty() {
        Ok(Unit { imports, functions })
    } else {
        Err(errors)
    }
}

fn lex(source: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut offset = if source.starts_with('\u{feff}') { 3 } else { 0 };
    while offset < source.len() {
        let rest = &source[offset..];
        let byte = rest.as_bytes()[0];
        if byte.is_ascii_whitespace() {
            offset += 1;
            continue;
        }
        if rest.starts_with("//") {
            offset += rest.find('\n').unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("/*") {
            offset += rest.find("*/").ok_or_else(|| {
                Diagnostic::new(offset, "unterminated comment")
                    .end(source.len())
                    .note("Close this comment with */.")
            })? + 2;
            continue;
        }
        let length = if byte.is_ascii_digit()
            && !["0x", "0o", "0b"]
                .iter()
                .any(|prefix| rest.starts_with(prefix))
        {
            let bytes = rest.as_bytes();
            let mut end = 0;
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_digit() || *b == b'_')
            {
                end += 1;
            }
            if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
                end += 1;
                while bytes
                    .get(end)
                    .is_some_and(|b| b.is_ascii_digit() || *b == b'_')
                {
                    end += 1;
                }
            }
            if bytes.get(end).is_some_and(|b| matches!(b, b'e' | b'E')) {
                end += 1;
                if bytes.get(end).is_some_and(|b| matches!(b, b'+' | b'-')) {
                    end += 1;
                }
            }
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                end += 1;
            }
            end
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            rest.bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count()
        } else if ["->", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>"]
            .iter()
            .any(|op| rest.starts_with(op))
        {
            2
        } else if "(){};:,=!<>-.+*/%~&|^".contains(char::from(byte)) {
            1
        } else {
            return Err(Diagnostic::new(offset, "unexpected character"));
        };
        tokens.push(Token {
            text: rest[..length].into(),
            offset,
            end: offset + length,
        });
        offset += length;
    }
    tokens.push(Token {
        text: String::new(),
        offset: source.len(),
        end: source.len(),
    });
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn path(&mut self) -> Result<Token> {
        let mut name = self.name()?;
        while self.at(".") {
            self.take();
            name.text.push('.');
            let next = self.name()?;
            name.text.push_str(&next.text);
            name.end = next.end;
        }
        Ok(name)
    }
    fn at(&self, text: &str) -> bool {
        self.tokens[self.index].text == text
    }

    fn take(&mut self) -> Token {
        let token = self.tokens[self.index].clone();
        if !token.text.is_empty() {
            self.index += 1;
        }
        token
    }

    fn expect(&mut self, text: &str) -> Result<Token> {
        if self.at(text) {
            Ok(self.take())
        } else {
            let mut diagnostic =
                Diagnostic::new(self.tokens[self.index].offset, format!("expected '{text}'"))
                    .end(self.tokens[self.index].end);
            if text == ";" && self.at("}") {
                diagnostic = diagnostic.insertion(
                    self.tokens[self.index].offset,
                    ";",
                    "Insert the required ';' before this closing brace.",
                );
            }
            Err(diagnostic)
        }
    }

    fn name(&mut self) -> Result<Token> {
        let token = self.take();
        if token
            .text
            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && !reserved(&token.text)
        {
            Ok(token)
        } else {
            Err(Diagnostic::new(token.offset, "expected identifier").end(token.end))
        }
    }
    fn comma(&mut self) -> Result<bool> {
        if self.at(")") {
            return Ok(false);
        }
        self.expect(",")?;
        Ok(true)
    }

    fn block(&mut self) -> Result<Vec<Statement>> {
        self.expect("{")?;
        let mut statements = Vec::new();
        while !self.at("}") {
            if self.at("") {
                return Err(Diagnostic::new(
                    self.tokens[self.index].offset,
                    "expected '}'",
                ));
            }
            statements.push(self.statement()?);
        }
        self.expect("}")?;
        Ok(statements)
    }

    fn statement(&mut self) -> Result<Statement> {
        Ok(match self.tokens[self.index].text.as_str() {
            "const" | "var" => {
                let mutable = self.take().text == "var";
                let name = self.name()?;
                let ty = if self.at(":") {
                    self.take();
                    Some(self.take())
                } else {
                    None
                };
                self.expect("=")?;
                let value = self.expression(0)?;
                self.expect(";")?;
                Statement::Local {
                    name,
                    mutable,
                    ty,
                    value,
                }
            }
            "return" => {
                let token = self.take();
                let value = if self.at(";") {
                    None
                } else {
                    Some(self.expression(0)?)
                };
                self.expect(";")?;
                Statement::Return(token, value)
            }
            "if" => {
                self.take();
                let condition = self.expression(0)?;
                let yes = self.block()?;
                let no = if self.at("else") {
                    self.take();
                    if self.at("if") {
                        vec![self.statement()?]
                    } else {
                        self.block()?
                    }
                } else {
                    Vec::new()
                };
                Statement::If(condition, yes, no)
            }
            "while" => {
                self.take();
                let condition = self.expression(0)?;
                Statement::While(condition, self.block()?)
            }
            "break" | "continue" => {
                let token = self.take();
                self.expect(";")?;
                if token.text == "break" {
                    Statement::Break(token)
                } else {
                    Statement::Continue(token)
                }
            }
            "{" => Statement::Block(self.block()?),
            _ => {
                let expression = self.expression(0)?;
                self.expect(";")?;
                Statement::Expression(expression)
            }
        })
    }

    fn expression(&mut self, minimum: u8) -> Result<Expression> {
        let mut left = self.prefix()?;
        let mut compared = false;
        loop {
            let precedence = match self.tokens[self.index].text.as_str() {
                "=" => 1,
                "||" => 2,
                "&&" => 3,
                "==" | "!=" | "<" | "<=" | ">" | ">=" => 4,
                "|" => 5,
                "^" => 6,
                "&" => 7,
                "<<" | ">>" => 8,
                "+" | "-" => 9,
                "*" | "/" | "%" => 10,
                _ => break,
            };
            if precedence < minimum {
                break;
            }
            let token = self.take();
            if precedence == 4 && compared {
                return Err(Diagnostic::new(
                    token.offset,
                    "comparisons cannot chain; use parentheses",
                ));
            }
            compared |= precedence == 4;
            let right = self.expression(if precedence == 1 { 1 } else { precedence + 1 })?;
            let kind = if token.text == "=" {
                ExpressionKind::Assign(Box::new(left), Box::new(right))
            } else {
                ExpressionKind::Binary(Box::new(left), Box::new(right))
            };
            left = Expression { token, kind };
        }
        Ok(left)
    }

    fn prefix(&mut self) -> Result<Expression> {
        let token = self.take();
        let mut expression = match token.text.as_str() {
            "!" => Expression {
                token,
                kind: ExpressionKind::Not(Box::new(self.prefix()?)),
            },
            "-" if self.tokens[self.index]
                .text
                .starts_with(|c: char| c.is_ascii_digit()) =>
            {
                let number = self.take();
                if !number.text.starts_with(|c: char| c.is_ascii_digit()) {
                    return Err(Diagnostic::new(
                        token.offset,
                        "runtime negation is not supported in the bootstrap",
                    ));
                }
                Expression {
                    token: Token {
                        text: format!("-{}", number.text),
                        offset: token.offset,
                        end: number.end,
                    },
                    kind: ExpressionKind::Literal,
                }
            }
            "-" | "~" => Expression {
                token,
                kind: ExpressionKind::Unary(Box::new(self.prefix()?)),
            },
            "(" => {
                let mut inner = if self.at(")") {
                    Expression {
                        token,
                        kind: ExpressionKind::Void,
                    }
                } else {
                    self.expression(0)?
                };
                let close = self.expect(")")?;
                if matches!(inner.kind, ExpressionKind::Void) {
                    inner.token.end = close.end;
                }
                inner
            }
            "true" | "false" => Expression {
                token,
                kind: ExpressionKind::Literal,
            },
            text if text.starts_with(|c: char| c.is_ascii_digit()) => Expression {
                token,
                kind: ExpressionKind::Literal,
            },
            text if text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && !reserved(text) =>
            {
                Expression {
                    token,
                    kind: ExpressionKind::Name,
                }
            }
            _ => return Err(Diagnostic::new(token.offset, "expected expression").end(token.end)),
        };
        if matches!(expression.kind, ExpressionKind::Name) {
            while self.at(".") {
                self.take();
                expression.token.text.push('.');
                let next = self.name()?;
                expression.token.text.push_str(&next.text);
                expression.token.end = next.end;
            }
        }
        while self.at("(") {
            let mut token = self.take();
            let mut arguments = Vec::new();
            while !self.at(")") {
                arguments.push(self.expression(0)?);
                if !self.comma()? {
                    break;
                }
            }
            token.end = self.expect(")")?.end;
            expression = Expression {
                token,
                kind: ExpressionKind::Call(Box::new(expression), arguments),
            };
        }
        Ok(expression)
    }
}

fn reserved(text: &str) -> bool {
    matches!(
        text,
        "fn" | "const"
            | "var"
            | "return"
            | "if"
            | "else"
            | "while"
            | "break"
            | "continue"
            | "true"
            | "false"
            | "pub"
            | "private"
            | "use"
            | "as"
            | "type"
            | "static"
            | "mut"
            | "resource"
            | "struct"
            | "enum"
            | "interface"
            | "impl"
            | "for"
            | "in"
            | "comptime"
            | "unsafe"
            | "async"
            | "where"
            | "extern"
            | "yield"
            | "match"
            | "defer"
            | "errdefer"
            | "move"
            | "try"
            | "await"
            | "new"
            | "ref"
            | "dyn"
    )
}

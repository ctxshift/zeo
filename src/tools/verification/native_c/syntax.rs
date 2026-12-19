use super::{MAX_BODY_TOKENS, Op, machine::Int};
use std::collections::BTreeMap;

type Parsed<T> = Result<T, &'static str>;

pub(super) struct Function {
    pub(super) result: Int,
    pub(super) parameters: Vec<Int>,
    pub(super) slots: usize,
    pub(super) body: Vec<Statement>,
}

pub(super) enum Statement {
    Store(usize, Int, Option<Expr>),
    If(Expr, Vec<Self>, Vec<Self>),
    Block(Vec<Self>),
    Return(Expr),
    Discard(Expr),
}

pub(super) enum Expr {
    Constant(Int, i128),
    Local(usize),
    Cast(Int, Box<Self>),
    Not(Box<Self>),
    Negate(Box<Self>),
    Binary(Op, Box<Self>, Box<Self>),
    Checked([Box<Self>; 5]),
    Decode(Box<Self>, Box<Self>),
}

impl Expr {
    fn may_trap(&self) -> bool {
        match self {
            Self::Checked(_) => true,
            Self::Cast(_, inner) | Self::Not(inner) | Self::Negate(inner) => inner.may_trap(),
            Self::Decode(bits, _) => bits.may_trap(),
            Self::Binary(_, a, b) => a.may_trap() || b.may_trap(),
            Self::Constant(..) | Self::Local(_) => false,
        }
    }
}

/// The reviewed prelude has already been consumed. The rest of the unit
/// may contain ordinary C tokens and source mappings, but no further macros.
pub(super) fn tokens(mut source: &str) -> Parsed<Vec<&str>> {
    if source.contains("??") || source.contains("\\\n") || source.contains("\\\r") {
        return Err("C trigraphs and line splices are outside the pilot");
    }
    let mut tokens = Vec::new();
    let mut line_start = true;
    while !source.is_empty() {
        let trimmed = source.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
        line_start |= source[..source.len() - trimmed.len()].contains('\n');
        source = trimmed;
        let Some(&first) = source.as_bytes().first() else {
            break;
        };
        let length = match first {
            b'#' => {
                if !line_start {
                    return Err("C directive after a token");
                }
                let (line, rest) = source.split_once('\n').unwrap_or((source, ""));
                let mapping = line
                    .strip_prefix("#line ")
                    .ok_or("unexpected C directive")?;
                let (number, path) = mapping.split_once(' ').ok_or("invalid C source mapping")?;
                if !number.bytes().all(|b| b.is_ascii_digit())
                    || number.is_empty()
                    || !path.starts_with('"')
                    || quoted(path)? != path.len()
                {
                    return Err("invalid C source mapping");
                }
                source = rest;
                continue;
            }
            b'/' if source.starts_with("/*") => {
                let end = source[2..].find("*/").ok_or("unterminated C comment")?;
                source = &source[end + 4..];
                continue;
            }
            b'/' if source.starts_with("//") => {
                source = source.split_once('\n').map_or("", |(_, rest)| rest);
                line_start = true;
                continue;
            }
            b'"' | b'\'' => quoted(source)?,
            b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => source
                .bytes()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == b'_')
                .count(),
            b'%' if source.starts_with("%:") => return Err("unexpected C directive digraph"),
            b'<' if source.starts_with("<%") || source.starts_with("<:") => {
                return Err("C digraph outside the pilot");
            }
            b'%' | b':' if source.starts_with("%>") || source.starts_with(":>") => {
                return Err("C digraph outside the pilot");
            }
            b'<' | b'>' if source.starts_with("<<=") || source.starts_with(">>=") => 3,
            b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'!' | b'<' | b'>' | b'&' | b'|' | b'^'
                if source.as_bytes().get(1) == Some(&b'=') =>
            {
                2
            }
            b'&' | b'|' | b'+' | b'-' | b'<' | b'>' if source.as_bytes().get(1) == Some(&first) => {
                2
            }
            b'-' if source.starts_with("->") => 2,
            _ if first.is_ascii_graphic() => 1,
            _ => return Err("unsupported byte in emitted C"),
        };
        tokens.push(&source[..length]);
        source = &source[length..];
        line_start = false;
    }
    Ok(tokens)
}

fn quoted(source: &str) -> Parsed<usize> {
    let mut bytes = source.bytes().enumerate();
    let (_, delimiter) = bytes.next().ok_or("missing C literal")?;
    while let Some((index, byte)) = bytes.next() {
        if byte == delimiter {
            return Ok(index + 1);
        }
        if byte == b'\r' || byte == b'\n' {
            break;
        }
        if byte == b'\\' {
            bytes.next();
        }
    }
    Err("unterminated C literal")
}

pub(super) struct Definitions<'a>(BTreeMap<&'a str, &'a [&'a str]>);

impl<'a> Definitions<'a> {
    pub(super) fn new(tokens: &'a [&'a str]) -> Parsed<Self> {
        let mut definitions = BTreeMap::new();
        let mut start = 0;
        let mut i = 0;
        while i < tokens.len() {
            match tokens[i] {
                "(" => {
                    let end = close(tokens, i, "(", ")")?;
                    if tokens.get(end + 1) == Some(&"{") {
                        let name = *tokens
                            .get(i.wrapping_sub(1))
                            .ok_or("missing C function name")?;
                        let body_end = close(tokens, end + 1, "{", "}")?;
                        if definitions
                            .insert(name, &tokens[start..=body_end])
                            .is_some()
                        {
                            return Err("duplicate C function definition");
                        }
                        i = body_end;
                        start = i + 1;
                    } else {
                        i = end;
                    }
                }
                "{" => i = close(tokens, i, "{", "}")?,
                ";" => start = i + 1,
                _ => {}
            }
            i += 1;
        }
        Ok(Self(definitions))
    }

    pub(super) fn function(&self, symbol: &str) -> Parsed<&'a [&'a str]> {
        self.0
            .get(symbol)
            .copied()
            .ok_or("definition missing from emitted C")
    }
}

fn close(tokens: &[&str], start: usize, open: &str, close: &str) -> Parsed<usize> {
    let mut depth = 1;
    for (index, &token) in tokens.iter().enumerate().skip(start + 1) {
        if token == open {
            depth += 1;
        } else if token == close {
            depth -= 1;
            if depth == 0 {
                return Ok(index);
            }
        }
    }
    Err("unbalanced emitted C")
}

pub(super) fn parse(tokens: &[&str]) -> Parsed<Function> {
    if tokens.len() > MAX_BODY_TOKENS {
        return Err("C definition exceeds the pilot token limit");
    }
    // Bound recursion before parsing nested C statements and expressions.
    let mut depth: i32 = 0;
    for token in tokens {
        match *token {
            "(" | "{" => depth += 1,
            ")" | "}" => depth -= 1,
            _ => {}
        }
        if !(0..=48).contains(&depth) {
            return Err("C definition exceeds the pilot nesting limit");
        }
    }
    let mut p = Parser {
        tokens,
        scopes: vec![BTreeMap::new()],
        slots: 0,
    };
    p.accept("static");
    let result = p.ty()?;
    p.name()?;
    p.require("(")?;
    let mut parameters = Vec::new();
    if !p.accept("void") {
        loop {
            let ty = p.ty()?;
            let name = p.name()?;
            p.declare(name, ty)?;
            parameters.push(ty);
            if !p.accept(",") {
                break;
            }
        }
    }
    p.require(")")?;
    let body = p.block(false)?;
    if !p.tokens.is_empty() {
        return Err("unexpected tokens after C definition");
    }
    Ok(Function {
        result,
        parameters,
        body,
        slots: p.slots,
    })
}

struct Parser<'a> {
    tokens: &'a [&'a str],
    scopes: Vec<BTreeMap<&'a str, (usize, Int)>>,
    slots: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &'a str {
        self.tokens.first().copied().unwrap_or("")
    }

    fn next(&mut self) -> Parsed<&'a str> {
        let (&token, rest) = self
            .tokens
            .split_first()
            .ok_or("unexpected end of C definition")?;
        self.tokens = rest;
        Ok(token)
    }

    fn accept(&mut self, token: &str) -> bool {
        if self.peek() == token {
            self.tokens = &self.tokens[1..];
            true
        } else {
            false
        }
    }

    fn require(&mut self, token: &str) -> Parsed<()> {
        if self.accept(token) {
            Ok(())
        } else {
            Err("unexpected token in C subset")
        }
    }

    fn name(&mut self) -> Parsed<&'a str> {
        let name = self.next()?;
        if name.starts_with("zeo_")
            && name
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
        {
            Ok(name)
        } else {
            Err("identifier outside the C subset")
        }
    }

    fn ty(&mut self) -> Parsed<Int> {
        Int::parse(self.next()?).ok_or("type outside the C subset")
    }

    fn declare(&mut self, name: &'a str, ty: Int) -> Parsed<usize> {
        if !name
            .strip_prefix("zeo_v")
            .or_else(|| name.strip_prefix("zeo_t"))
            .is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|ch| ch.is_ascii_digit())
            })
        {
            return Err("local identifier outside the C subset");
        }
        let slot = self.slots;
        self.slots += 1;
        if self
            .scopes
            .last_mut()
            .expect("scope")
            .insert(name, (slot, ty))
            .is_some()
        {
            return Err("duplicate C local declaration");
        }
        Ok(slot)
    }

    fn local(&self, name: &str) -> Parsed<(usize, Int)> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .copied()
            .ok_or("unknown C local")
    }

    fn block(&mut self, nested: bool) -> Parsed<Vec<Statement>> {
        self.require("{")?;
        if nested {
            self.scopes.push(BTreeMap::new());
        }
        let mut statements = Vec::new();
        while !self.accept("}") {
            statements.push(self.statement()?);
        }
        if nested {
            self.scopes.pop();
        }
        Ok(statements)
    }

    fn statement(&mut self) -> Parsed<Statement> {
        let statement = match self.peek() {
            "{" => return self.block(true).map(Statement::Block),
            "if" => {
                self.next()?;
                self.require("(")?;
                let test = self.expression(0)?;
                self.require(")")?;
                let yes = self.block(true)?;
                let no = if self.accept("else") {
                    self.block(true)?
                } else {
                    Vec::new()
                };
                return Ok(Statement::If(test, yes, no));
            }
            "return" => {
                self.next()?;
                Statement::Return(self.expression(0)?)
            }
            "(" => {
                self.require("(")?;
                self.require("void")?;
                self.require(")")?;
                Statement::Discard(self.expression(0)?)
            }
            token if Int::parse(token).is_some() => {
                let ty = self.ty()?;
                let name = self.name()?;
                let slot = self.declare(name, ty)?;
                let value = if self.accept("=") {
                    Some(self.expression(0)?)
                } else {
                    None
                };
                Statement::Store(slot, ty, value)
            }
            _ => {
                let name = self.name()?;
                let (slot, ty) = self.local(name)?;
                self.require("=")?;
                Statement::Store(slot, ty, Some(self.expression(0)?))
            }
        };
        self.require(";")?;
        Ok(statement)
    }

    fn expression(&mut self, minimum: u8) -> Parsed<Expr> {
        let mut left = self.prefix(0)?;
        while let Some(op) = Op::parse(self.peek()) {
            let precedence = match op {
                Op::Or => 1,
                Op::And => 2,
                Op::Eq | Op::Ne => 3,
                Op::Lt | Op::Le | Op::Gt | Op::Ge => 4,
                Op::Add | Op::Sub => 5,
                Op::Mul | Op::Div | Op::Rem => 6,
            };
            if precedence < minimum {
                break;
            }
            self.next()?;
            let right = self.expression(precedence + 1)?;
            if !matches!(op, Op::And | Op::Or) && (left.may_trap() || right.may_trap()) {
                return Err("checked helper in unsequenced C operands");
            }
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn prefix(&mut self, depth: u8) -> Parsed<Expr> {
        if depth == 48 {
            return Err("C unary expression exceeds the pilot nesting limit");
        }
        let token = self.next()?;
        Ok(match token {
            "(" => {
                if let Some(ty) = Int::parse(self.peek()) {
                    self.next()?;
                    self.require(")")?;
                    Expr::Cast(ty, Box::new(self.prefix(depth + 1)?))
                } else {
                    let expression = self.expression(0)?;
                    self.require(")")?;
                    expression
                }
            }
            "!" => Expr::Not(Box::new(self.prefix(depth + 1)?)),
            "-" => Expr::Negate(Box::new(self.prefix(depth + 1)?)),
            "true" | "false" => Expr::Constant(Int::INT, i128::from(token == "true")),
            "UINT64_C" | "INT64_C" => {
                let ty = Int::new(64, token == "INT64_C");
                self.require("(")?;
                let number = decimal(self.next()?, ty)?;
                self.require(")")?;
                Expr::Constant(ty, number)
            }
            "zeo_require_number" => self.checked()?,
            "zeo_decode_signed" => {
                self.require("(")?;
                let bits = self.expression(0)?;
                self.require(",")?;
                let width = self.pure()?;
                self.require(")")?;
                // Only the first argument may trap. A literal width is total.
                if !matches!(width, Expr::Constant(..)) {
                    return Err("C decode requires a literal width");
                }
                Expr::Decode(Box::new(bits), Box::new(width))
            }
            token if token.as_bytes().first().is_some_and(u8::is_ascii_digit) => {
                Expr::Constant(Int::INT, decimal(token, Int::INT)?)
            }
            name => Expr::Local(self.local(name)?.0),
        })
    }

    fn pure(&mut self) -> Parsed<Expr> {
        let expression = self.expression(0)?;
        if expression.may_trap() {
            return Err("checked helper in unsequenced C arguments");
        }
        Ok(expression)
    }

    fn checked(&mut self) -> Parsed<Expr> {
        self.require("(")?;
        self.require("zeo_calculate")?;
        self.require("(")?;
        let op = self.pure()?;
        self.require(",")?;
        let a = self.pure()?;
        self.require(",")?;
        let b = self.pure()?;
        self.require(",")?;
        let width = self.pure()?;
        self.require(",")?;
        let signed = self.pure()?;
        self.require(")")?;
        self.require(",")?;
        let site = self.next()?;
        if site != "NULL" && !site.starts_with('"') {
            return Err("C helper requires a literal panic location");
        }
        self.require(",")?;
        decimal(self.next()?, Int::INT)?;
        self.require(")")?;
        Ok(Expr::Checked([
            Box::new(op),
            Box::new(a),
            Box::new(b),
            Box::new(width),
            Box::new(signed),
        ]))
    }
}

fn decimal(token: &str, ty: Int) -> Parsed<i128> {
    if !token.bytes().all(|ch| ch.is_ascii_digit()) || (token.len() > 1 && token.starts_with('0')) {
        return Err("only canonical decimal C integers are admitted");
    }
    let number = token.parse().map_err(|_| "invalid C integer literal")?;
    if ty.contains(number) {
        Ok(number)
    } else {
        Err("C integer literal outside its modeled type")
    }
}

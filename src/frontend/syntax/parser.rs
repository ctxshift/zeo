use super::lexer::{decode_string, is_identifier};
use super::{
    Arm, AssociatedConstant, AssociatedType, Block, CImport, CppImport, CppSelection, Diagnostic,
    Expression, ExpressionKind, Function, GenericParameter, PatternBindings, Result, Statement,
    Token, TypeExpr, TypeKind, Visibility,
};

pub(super) struct Parser {
    pub(super) tokens: Vec<Token>,
    pub(super) index: usize,
}

impl Parser {
    pub(super) fn c_import(&mut self) -> Result<CImport> {
        self.expect("c")?;
        self.expect("import")?;
        let alias = self.name()?;
        self.expect("from")?;
        let header = self.take();
        if !header.text.starts_with('"') {
            return Err(
                Diagnostic::new(header.offset, "C import requires a quoted header").end(header.end),
            );
        }
        let decoded = decode_string(&header)?;
        if decoded.is_empty() || decoded.contains(&0) || String::from_utf8(decoded).is_err() {
            return Err(Diagnostic::new(
                header.offset,
                "C header must be nonempty UTF-8 without NUL",
            )
            .end(header.end));
        }
        self.expect("{")?;
        let mut selections = Vec::new();
        while !self.at("}") && !self.at("") {
            let macro_constant = self.at("macro");
            if macro_constant {
                self.take();
            }
            let name = self.name()?;
            let rename = if self.at("as") {
                self.take();
                Some(self.name()?)
            } else {
                None
            };
            self.expect(";")?;
            selections.push(CppSelection {
                name,
                alias: rename,
                macro_constant,
            });
        }
        self.expect("}")?;
        if selections.is_empty() {
            return Err(Diagnostic::new(
                alias.offset,
                "C import must select at least one declaration",
            )
            .end(alias.end));
        }
        Ok(CImport {
            alias,
            header,
            selections,
        })
    }

    pub(super) fn cpp_import(&mut self) -> Result<CppImport> {
        self.expect("cpp")?;
        self.expect("import")?;
        let alias = self.name()?;
        self.expect("from")?;
        let header = self.take();
        if !header.text.starts_with('"') {
            return Err(
                Diagnostic::new(header.offset, "C++ import requires a quoted header")
                    .end(header.end),
            );
        }
        let decoded = decode_string(&header)?;
        if decoded.is_empty() || decoded.contains(&0) || String::from_utf8(decoded).is_err() {
            return Err(Diagnostic::new(
                header.offset,
                "C++ header must be nonempty UTF-8 without NUL",
            )
            .end(header.end));
        }
        if self.at(";") {
            self.take();
            return Ok(CppImport {
                alias,
                header,
                selections: Vec::new(),
            });
        }
        self.expect("{")?;
        let mut selections = Vec::new();
        while !self.at("}") && !self.at("") {
            let macro_constant = self.at("macro");
            if macro_constant {
                self.take();
            }
            let name = self.cpp_name()?;
            let rename = if self.at("as") {
                self.take();
                Some(self.name()?)
            } else {
                None
            };
            self.expect(";")?;
            selections.push(CppSelection {
                name,
                alias: rename,
                macro_constant,
            });
        }
        self.expect("}")?;
        if selections.is_empty() {
            return Err(Diagnostic::new(
                alias.offset,
                "C++ import must select at least one declaration",
            )
            .end(alias.end));
        }
        Ok(CppImport {
            alias,
            header,
            selections,
        })
    }

    fn cpp_name(&mut self) -> Result<Token> {
        let mut name = self.tokens[self.index].clone();
        if !name
            .text
            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        {
            return Err(
                Diagnostic::new(name.offset, "expected a qualified C++ name").end(name.end),
            );
        }
        name.text.clear();
        let mut depth = 0i32;
        while !(self.at("") || self.at(";") || self.at("}") || depth == 0 && self.at("as")) {
            let token = self.take();
            match token.text.as_str() {
                "<" => depth += 1,
                ">" => depth -= 1,
                ">>" => depth -= 2,
                ":" | "," | "*" | "&" => {}
                part if part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') => {}
                _ => {
                    return Err(
                        Diagnostic::new(token.offset, "invalid C++ name token").end(token.end)
                    );
                }
            }
            if depth < 0 {
                return Err(
                    Diagnostic::new(token.offset, "unmatched '>' in C++ name").end(token.end)
                );
            }
            name.text.push_str(&token.text);
            name.end = token.end;
        }
        if depth != 0 {
            return Err(Diagnostic::new(name.offset, "unclosed '<' in C++ name").end(name.end));
        }
        if name.text.is_empty() || name.text.ends_with([':', ',', '<', '*', '&']) {
            return Err(Diagnostic::new(name.offset, "expected a complete C++ name").end(name.end));
        }
        if name
            .text
            .split("::")
            .any(|part| part.is_empty() || part.contains(':'))
        {
            return Err(
                Diagnostic::new(name.offset, "invalid C++ namespace separator").end(name.end),
            );
        }
        Ok(name)
    }

    pub(super) fn associated_type(&mut self, requirement: bool) -> Result<AssociatedType> {
        self.expect("type")?;
        let name = self.name()?;
        let value = if self.at("=") {
            self.take();
            Some(self.type_expr()?)
        } else if requirement {
            None
        } else {
            return Err(Diagnostic::new(
                name.offset,
                "implementation associated type requires a definition",
            ));
        };
        self.expect(";")?;
        Ok(AssociatedType { name, value })
    }

    pub(super) fn associated_constant(&mut self, requirement: bool) -> Result<AssociatedConstant> {
        self.expect("const")?;
        let name = self.name()?;
        self.expect(":")?;
        let ty = self.type_expr()?;
        let value = if self.at("=") {
            self.take();
            Some(self.expression(0)?)
        } else if requirement {
            None
        } else {
            return Err(Diagnostic::new(
                name.offset,
                "implementation associated constant requires a value",
            ));
        };
        self.expect(";")?;
        Ok(AssociatedConstant { name, ty, value })
    }

    pub(super) fn function(
        &mut self,
        visibility: Visibility,
        requirement: bool,
        generated: bool,
    ) -> Result<Function> {
        let portable = self.at("portable");
        if portable {
            self.take();
        }
        let asynchronous = self.at("async");
        if asynchronous {
            self.take();
        }
        if portable && !asynchronous {
            return Err(Diagnostic::new(
                self.tokens[self.index].offset,
                "portable requires an async function",
            ));
        }
        self.expect("fn")?;
        let name = self.name()?;
        let (lifetimes, generics) = self.generic_parameters()?;
        if asynchronous && requirement {
            return Err(Diagnostic::new(
                name.offset,
                "async interface requirements and foreign imports are not supported",
            ));
        }
        self.expect("(")?;
        let mut parameters = Vec::new();
        while !self.at(")") {
            let name = self.name()?;
            self.expect(":")?;
            parameters.push((name, self.type_expr()?));
            if !self.comma()? {
                break;
            }
        }
        self.expect(")")?;
        self.expect("->")?;
        let result = self.type_expr()?;
        let mut outlives = Vec::new();
        if self.at("where") {
            self.take();
            loop {
                let longer = self.lifetime()?;
                self.expect(":")?;
                outlives.push((longer, self.lifetime()?));
                if !self.at(",") {
                    break;
                }
                self.take();
            }
        }
        let signature_only = requirement && self.at(";");
        let generator = if generated {
            self.expect("=")?;
            let expression = self.expression(0)?;
            self.expect(";")?;
            Some(expression)
        } else {
            None
        };
        let body = if generated {
            Vec::new()
        } else if signature_only {
            self.take();
            Vec::new()
        } else {
            self.block()?
        };
        Ok(Function {
            portable,
            asynchronous,
            boundary: None,
            link_name: None,
            unsafe_call: false,
            name,
            visibility,
            parameters,
            result,
            body,
            lifetimes,
            outlives,
            generics,
            signature_only,
            methods: Vec::new(),
            generator,
        })
    }

    pub(super) fn fields(&mut self) -> Result<Vec<(Token, TypeExpr, Visibility)>> {
        self.expect("{")?;
        let mut fields = Vec::new();
        while !self.at("}") {
            let visibility = if self.at("pub") {
                self.take();
                Visibility::Public
            } else if self.at("private") {
                self.take();
                Visibility::Private
            } else {
                Visibility::Module
            };
            let name = self.name()?;
            self.expect(":")?;
            fields.push((name, self.type_expr()?, visibility));
            if !self.comma()? {
                break;
            }
        }
        self.expect("}")?;
        Ok(fields)
    }
    pub(super) fn generic_parameters(&mut self) -> Result<(Vec<Token>, Vec<GenericParameter>)> {
        self.generic_parameters_named("duplicate generic parameter")
    }
    pub(super) fn generic_parameters_named(
        &mut self,
        duplicate_error: &str,
    ) -> Result<(Vec<Token>, Vec<GenericParameter>)> {
        let mut lifetimes = Vec::new();
        let mut generics = Vec::new();
        if !self.at("<") {
            return Ok((lifetimes, generics));
        }
        self.take();
        loop {
            if self.tokens[self.index].text.starts_with('\'') {
                let name = self.lifetime()?;
                if lifetimes.iter().any(|old: &Token| old.text == name.text) {
                    return Err(Diagnostic::new(name.offset, "duplicate lifetime parameter"));
                }
                lifetimes.push(name);
            } else if self.at("comptime") {
                self.take();
                let name = self.name()?;
                if generics.iter().any(|old| match old {
                    GenericParameter::Type(old, _) | GenericParameter::Value(old, _) => {
                        old.text == name.text
                    }
                }) {
                    return Err(Diagnostic::new(name.offset, duplicate_error));
                }
                self.expect(":")?;
                generics.push(GenericParameter::Value(name, self.type_expr()?));
            } else {
                let name = self.name()?;
                if generics.iter().any(|old| match old {
                    GenericParameter::Type(old, _) | GenericParameter::Value(old, _) => {
                        old.text == name.text
                    }
                }) {
                    return Err(Diagnostic::new(name.offset, duplicate_error));
                }
                let mut bounds = Vec::new();
                if self.at(":") {
                    self.take();
                    loop {
                        bounds.push(self.path()?);
                        if !self.at("+") {
                            break;
                        }
                        self.take();
                    }
                }
                generics.push(GenericParameter::Type(name, bounds));
            }
            if self.at_angle_close() {
                self.expect_angle_close()?;
                break;
            }
            self.expect(",")?;
        }
        Ok((lifetimes, generics))
    }

    pub(super) fn length_token(&mut self) -> Result<Token> {
        if self.tokens[self.index]
            .text
            .starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        {
            self.path()
        } else {
            Ok(self.take())
        }
    }

    pub(super) fn type_expr(&mut self) -> Result<TypeExpr> {
        let mut token = self.tokens[self.index].clone();
        if token.text == "-"
            && self
                .tokens
                .get(self.index + 1)
                .is_some_and(|next| next.text.starts_with(|c: char| c.is_ascii_digit()))
        {
            self.take();
            let digits = self.take();
            token.text = format!("-{}", digits.text);
            token.end = digits.end;
            return Ok(TypeExpr {
                token,
                kind: TypeKind::Name,
            });
        }
        if token.text.starts_with(|c: char| c.is_ascii_digit()) {
            self.take();
            return Ok(TypeExpr {
                token,
                kind: TypeKind::Name,
            });
        }
        if token.text.starts_with('\'') {
            self.lifetime()?;
            return Ok(TypeExpr {
                token,
                kind: TypeKind::Name,
            });
        }
        let kind = if self.at("[") {
            self.take();
            let element = self.type_expr()?;
            self.expect(";")?;
            let count = self.length_token()?;
            token.end = self.expect("]")?.end;
            TypeKind::Array(Box::new(element), count)
        } else if self.at("(") {
            self.take();
            let mut elements = vec![self.type_expr()?];
            self.expect(",")?;
            while !self.at(")") {
                elements.push(self.type_expr()?);
                if !self.comma()? {
                    break;
                }
            }
            token.end = self.expect(")")?.end;
            TypeKind::Tuple(elements)
        } else if self.at("&") {
            self.take();
            let lifetime = if self.tokens[self.index].text.starts_with('\'') {
                Some(self.lifetime()?)
            } else {
                None
            };
            let mutable = self.at("mut");
            if mutable {
                self.take();
            }
            let inner = self.type_expr()?;
            token.end = inner.token.end;
            TypeKind::Reference {
                inner: Box::new(inner),
                mutable,
                lifetime,
            }
        } else {
            token = self.path()?;
            if self.at("<") {
                self.take();
                let mut arguments = Vec::new();
                loop {
                    if self.at("comptime") {
                        self.take();
                    }
                    if self.at("true") || self.at("false") {
                        arguments.push(TypeExpr {
                            token: self.take(),
                            kind: TypeKind::Name,
                        });
                    } else {
                        arguments.push(self.type_expr()?);
                    }
                    if self.at_angle_close() {
                        break;
                    }
                    self.expect(",")?;
                }
                self.expect_angle_close()?;
                TypeKind::Applied(arguments)
            } else {
                TypeKind::Name
            }
        };
        Ok(TypeExpr { token, kind })
    }
    pub(super) fn path(&mut self) -> Result<Token> {
        let mut name = self.name()?;
        while self.at(".") {
            self.take();
            name.text.push('.');
            let next = if matches!(
                self.tokens[self.index].text.as_str(),
                "comptime" | "test" | "closure" | "var"
            ) {
                self.take()
            } else {
                self.name()?
            };
            name.text.push_str(&next.text);
            name.end = next.end;
        }
        Ok(name)
    }
    pub(super) fn at(&self, text: &str) -> bool {
        self.tokens[self.index].text == text
    }

    pub(super) fn at_angle_close(&self) -> bool {
        self.at(">") || self.at(">>")
    }

    pub(super) fn expect_angle_close(&mut self) -> Result<Token> {
        if self.at(">>") {
            let mut token = self.tokens[self.index].clone();
            token.text = ">".into();
            token.end = token.offset + 1;
            self.tokens[self.index].text = ">".into();
            self.tokens[self.index].offset += 1;
            Ok(token)
        } else {
            self.expect(">")
        }
    }

    pub(super) fn take(&mut self) -> Token {
        let token = self.tokens[self.index].clone();
        if !token.text.is_empty() {
            self.index += 1;
        }
        token
    }

    pub(super) fn expect(&mut self, text: &str) -> Result<Token> {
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

    pub(super) fn name(&mut self) -> Result<Token> {
        let token = self.take();
        if is_identifier(&token.text) {
            Ok(token)
        } else {
            Err(Diagnostic::new(token.offset, "expected identifier").end(token.end))
        }
    }
    fn lifetime(&mut self) -> Result<Token> {
        let token = self.take();
        if token.text.starts_with('\'') {
            Ok(token)
        } else {
            Err(Diagnostic::new(
                token.offset,
                "expected a lifetime name such as 'a",
            ))
        }
    }
    pub(super) fn comma(&mut self) -> Result<bool> {
        if self.at(")") || self.at("]") || self.at("}") {
            return Ok(false);
        }
        self.expect(",")?;
        Ok(true)
    }

    pub(super) fn block(&mut self) -> Result<Vec<Statement>> {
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

    pub(super) fn expr_block(&mut self) -> Result<Block> {
        self.expect("{")?;
        let mut statements = Vec::new();
        let mut tail = None;
        while !self.at("}") {
            if self.at("") {
                return Err(Diagnostic::new(
                    self.tokens[self.index].offset,
                    "expected '}'",
                ));
            }
            match self.tokens[self.index].text.as_str() {
                "unsafe" | "defer" | "errdefer" | "const" | "var" | "return" | "while"
                | "break" | "continue" | "{" | "dispatch" => {
                    statements.push(self.statement()?);
                }
                "tail"
                    if self
                        .tokens
                        .get(self.index + 1)
                        .is_some_and(|t| t.text == "return") =>
                {
                    statements.push(self.statement()?);
                }
                token
                    if token.starts_with('\'')
                        && self
                            .tokens
                            .get(self.index + 1)
                            .is_some_and(|next| next.text == ":") =>
                {
                    statements.push(self.statement()?);
                }
                "if" => {
                    let token = self.take();
                    let condition = self.expression(0)?;
                    let yes = self.expr_block()?;
                    if self.at("else") {
                        self.take();
                        let no = if self.at("if") {
                            let else_if_token = self.take();
                            let nested = self.parse_if_expr(else_if_token)?;
                            Block {
                                statements: Vec::new(),
                                tail: Some(Box::new(nested)),
                            }
                        } else {
                            self.expr_block()?
                        };
                        let end = self.tokens[self.index.saturating_sub(1)].end;
                        let expr = Expression {
                            token: Token { end, ..token },
                            kind: ExpressionKind::If {
                                condition: Box::new(condition),
                                yes,
                                no,
                            },
                        };
                        if self.at("}") {
                            tail = Some(Box::new(expr));
                            break;
                        }
                        if self.at(";") {
                            self.take();
                        }
                        statements.push(Statement::Expression(expr));
                    } else {
                        if let Some(t) = yes.tail {
                            return Err(Diagnostic::new(t.token.offset, "expected ';'"));
                        }
                        statements.push(Statement::If(condition, yes.statements, Vec::new()));
                    }
                }
                "match" => {
                    let token = self.take();
                    let expr = self.parse_match_expr(token)?;
                    if self.at("}") {
                        tail = Some(Box::new(expr));
                        break;
                    }
                    if self.at(";") {
                        self.take();
                    }
                    statements.push(Statement::Expression(expr));
                }
                _ => {
                    let expr = self.expression(0)?;
                    if self.at("}") {
                        tail = Some(Box::new(expr));
                        break;
                    }
                    self.expect(";")?;
                    statements.push(Statement::Expression(expr));
                }
            }
        }
        self.expect("}")?;
        Ok(Block { statements, tail })
    }

    fn statement(&mut self) -> Result<Statement> {
        Ok(match self.tokens[self.index].text.as_str() {
            "unsafe" => {
                self.take();
                Statement::Unsafe(self.block()?)
            }
            "defer" | "errdefer" => {
                let token = self.take();
                let error_only = token.text == "errdefer";
                let body = if self.at("{") {
                    self.block()?
                } else {
                    let value = self.expression(0)?;
                    self.expect(";")?;
                    vec![Statement::Expression(value)]
                };
                Statement::Defer {
                    token,
                    error_only,
                    body,
                }
            }
            "const" | "var" => {
                let mutable = self.take().text == "var";
                let name = self.name()?;
                let ty = if self.at(":") {
                    self.take();
                    Some(self.type_expr()?)
                } else {
                    None
                };
                let value = if self.at("=") {
                    self.take();
                    Some(self.expression(0)?)
                } else {
                    None
                };
                self.expect(";")?;
                Statement::Local {
                    name,
                    mutable,
                    ty,
                    value,
                }
            }
            "tail"
                if self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|t| t.text == "return") =>
            {
                let token = self.take();
                self.take();
                if self.at(";") {
                    return Err(Diagnostic::new(
                        self.tokens[self.index].offset,
                        "tail return requires a call expression",
                    ));
                }
                let value = self.expression(0)?;
                self.expect(";")?;
                Statement::TailReturn(token, value)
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
            token
                if token.starts_with('\'')
                    && self
                        .tokens
                        .get(self.index + 1)
                        .is_some_and(|next| next.text == ":") =>
            {
                let label = self.take();
                self.take();
                if self.at("for") {
                    self.parse_for(Some(label))?
                } else {
                    self.expect("while")?;
                    let condition = self.expression(0)?;
                    Statement::While(Some(label), condition, self.block()?)
                }
            }
            "while" => {
                self.take();
                let condition = self.expression(0)?;
                Statement::While(None, condition, self.block()?)
            }
            "for" => self.parse_for(None)?,
            "dispatch"
                if self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|next| next.text == "match") =>
            {
                self.take();
                self.parse_match(true)?
            }
            "match" => self.parse_match(false)?,
            "break" | "continue" => {
                let token = self.take();
                let label = if self.tokens[self.index].text.starts_with('\'') {
                    Some(self.take())
                } else {
                    None
                };
                self.expect(";")?;
                if token.text == "break" {
                    Statement::Break(token, label)
                } else {
                    Statement::Continue(token, label)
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

    fn parse_for(&mut self, label: Option<Token>) -> Result<Statement> {
        self.take();
        let var = self.name()?;
        self.expect("in")?;
        let start = self.expression(0)?;
        let inclusive = if self.at("..=") {
            self.take();
            true
        } else {
            self.expect("..")?;
            false
        };
        let end = self.expression(0)?;
        let body = self.block()?;
        Ok(Statement::For {
            label,
            var,
            start,
            end,
            inclusive,
            body,
        })
    }

    fn parse_match(&mut self, dispatch: bool) -> Result<Statement> {
        self.take();
        let value = self.expression(0)?;
        let (arms, _) = self.parse_match_arms()?;
        Ok(Statement::Match {
            dispatch,
            value,
            arms,
        })
    }

    pub(super) fn parse_match_arms(&mut self) -> Result<(Vec<Arm>, usize)> {
        self.expect("{")?;
        let mut arms = Vec::new();
        while !self.at("}") {
            let (name, integer, bindings) = if self.at("-")
                && self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|t| t.text.starts_with(|c: char| c.is_ascii_digit()))
            {
                let minus = self.take();
                let mut token = self.take();
                token.offset = minus.offset;
                (token, Some(true), PatternBindings::Unit)
            } else if self.tokens[self.index]
                .text
                .starts_with(|c: char| c.is_ascii_digit())
            {
                (self.take(), Some(false), PatternBindings::Unit)
            } else {
                let name = self.path()?;
                let bindings = if self.at("(") {
                    self.take();
                    let mut values = Vec::new();
                    while !self.at(")") {
                        values.push(self.name()?);
                        if !self.comma()? {
                            break;
                        }
                    }
                    self.expect(")")?;
                    PatternBindings::Tuple(values)
                } else if self.at("{") {
                    self.take();
                    let mut fields = Vec::new();
                    while !self.at("}") {
                        let field = self.name()?;
                        self.expect(":")?;
                        fields.push((field, self.name()?));
                        if !self.comma()? {
                            break;
                        }
                    }
                    self.expect("}")?;
                    PatternBindings::Record(fields)
                } else {
                    PatternBindings::Unit
                };
                (name, None, bindings)
            };
            let guard = if self.at("if") {
                self.take();
                Some(self.expression(0)?)
            } else {
                None
            };
            self.expect("=>")?;
            let (body, tail) = if self.at("{") {
                let block = self.expr_block()?;
                if self.at(",") {
                    self.take();
                }
                (block.statements, block.tail)
            } else {
                let (body, tail) = match self.tokens[self.index].text.as_str() {
                    "return" => {
                        let token = self.take();
                        let value = if self.at(",") || self.at("}") {
                            None
                        } else {
                            Some(self.expression(0)?)
                        };
                        (vec![Statement::Return(token, value)], None)
                    }
                    "break" | "continue" => {
                        let token = self.take();
                        let label = if self.tokens[self.index].text.starts_with('\'') {
                            Some(self.take())
                        } else {
                            None
                        };
                        let stmt = if token.text == "break" {
                            Statement::Break(token, label)
                        } else {
                            Statement::Continue(token, label)
                        };
                        (vec![stmt], None)
                    }
                    _ => (Vec::new(), Some(Box::new(self.expression(0)?))),
                };
                if !self.at("}") {
                    self.expect(",")?;
                }
                (body, tail)
            };
            arms.push(Arm {
                name,
                integer,
                bindings,
                guard,
                body,
                tail,
            });
        }
        let close = self.expect("}")?;
        Ok((arms, close.end))
    }
}

use super::lexer::{decode_string, is_identifier};
use super::{
    Arm, AssociatedConstant, AssociatedType, Block, CImport, ContractClause, CppExceptionMapping,
    CppImport, CppMemberSelection, CppSelection, CppSignature, Diagnostic, Expression, Function,
    GenericParameter, LawDeclaration, PatternBindings, Result, Statement, Token, TypeExpr,
    TypeKind, Visibility,
};

pub(super) struct Parser {
    pub(super) tokens: Vec<Token>,
    pub(super) index: usize,
    pub(super) allow_struct_literal: bool,
    #[cfg(feature = "host")]
    pub(super) grouped_callee_starts: std::collections::BTreeMap<usize, usize>,
    #[cfg(feature = "host")]
    pub(super) declaration_ranges: std::collections::BTreeMap<usize, std::ops::Range<usize>>,
}

impl Parser {
    pub(super) fn record_declaration(&mut self, start: usize, name: usize) {
        #[cfg(feature = "host")]
        self.declaration_ranges.insert(
            name,
            self.tokens[start].offset..self.tokens[self.index - 1].end,
        );
        #[cfg(not(feature = "host"))]
        let _ = (start, name);
    }

    fn with_struct_literals<T>(
        &mut self,
        allow: bool,
        parse: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let saved = self.allow_struct_literal;
        self.allow_struct_literal = allow;
        let result = parse(self);
        self.allow_struct_literal = saved;
        result
    }

    pub(super) fn expression_no_struct(&mut self) -> Result<Expression> {
        self.with_struct_literals(false, |this| this.expression(0))
    }

    pub(super) fn expression_allow_struct(&mut self) -> Result<Expression> {
        self.with_struct_literals(true, |this| this.expression(0))
    }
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
            let value_struct = self.at("value")
                && self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|token| token.text != "as" && is_identifier(&token.text));
            if value_struct {
                let token = self.take();
                if macro_constant || self.at("macro") {
                    return Err(Diagnostic::new(
                        token.offset,
                        "C import cannot combine 'macro' and 'value'",
                    ));
                }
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
                value_struct,
                signature: None,
                members: None,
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
                exception_mappings: Vec::new(),
                capture_what: None,
            });
        }
        self.expect("{")?;
        let mut selections = Vec::new();
        let mut exception_mappings = Vec::new();
        let mut capture_what = None;
        while !self.at("}") && !self.at("") {
            if self.at("catch") {
                self.take();
                let cpp_type = self.cpp_name()?;
                self.expect("as")?;
                let variant = self.name()?;
                self.expect(";")?;
                exception_mappings.push(CppExceptionMapping { cpp_type, variant });
                continue;
            }
            if self.at("capture")
                && self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|token| token.text == "what")
            {
                let capture = self.take();
                self.expect("what")?;
                self.expect(";")?;
                if capture_what.replace(capture.clone()).is_some() {
                    return Err(
                        Diagnostic::new(capture.offset, "duplicate C++ message capture")
                            .end(capture.end),
                    );
                }
                continue;
            }
            let macro_constant = self.at("macro");
            if macro_constant {
                self.take();
            }
            let value_struct = self.at("value")
                && self.tokens.get(self.index + 1).is_some_and(|token| {
                    token.text != "as"
                        && token
                            .text
                            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                });
            if value_struct {
                let modifier = self.take();
                if macro_constant || self.at("macro") {
                    return Err(Diagnostic::new(
                        modifier.offset,
                        "C++ value selection cannot be combined with macro",
                    )
                    .end(modifier.end));
                }
            }
            let name = self.cpp_name()?;
            let signature = self.cpp_signature()?;
            let rename = if self.at("as") {
                self.take();
                Some(self.name()?)
            } else {
                None
            };
            let members = if self.at("{") {
                if value_struct {
                    return Err(Diagnostic::new(
                        name.offset,
                        "C++ value selection cannot list class members",
                    )
                    .end(name.end));
                }
                if macro_constant {
                    return Err(Diagnostic::new(
                        name.offset,
                        "C++ macro selection cannot list class members",
                    )
                    .end(name.end));
                }
                Some(self.cpp_members()?)
            } else {
                self.expect(";")?;
                None
            };
            if let Some(signature) = &signature {
                let message = if value_struct || macro_constant || members.is_some() {
                    Some("C++ signatures can only select functions or individual class members")
                } else if signature.const_method {
                    Some("C++ free function selections cannot specify const")
                } else {
                    None
                };
                if let Some(message) = message {
                    return Err(Diagnostic::new(name.offset, message).end(name.end));
                }
            }
            selections.push(CppSelection {
                name,
                alias: rename,
                macro_constant,
                value_struct,
                signature,
                members,
            });
        }
        self.expect("}")?;
        if selections.is_empty() && exception_mappings.is_empty() && capture_what.is_none() {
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
            exception_mappings,
            capture_what,
        })
    }

    fn cpp_members(&mut self) -> Result<Vec<CppMemberSelection>> {
        let open = self.expect("{")?;
        let mut members = Vec::new();
        while !self.at("}") && !self.at("") {
            let template = self.tokens[self.index].text != "operator"
                && self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|token| token.text == "<");
            let mut name = if template {
                self.cpp_template_name(true)?
            } else {
                self.name()?
            };
            let operator = name.text == "operator";
            if operator {
                let symbol = self.take();
                name.end = symbol.end;
                if matches!(symbol.text.as_str(), "(" | "[") {
                    let close = self.expect(if symbol.text == "(" { ")" } else { "]" })?;
                    name.text.push_str(&symbol.text);
                    name.text.push_str(&close.text);
                    name.end = close.end;
                } else if is_identifier(&symbol.text) && symbol.text != "as" {
                    name.text.push(' ');
                    name.text.push_str(&symbol.text);
                } else {
                    let mut spelling = symbol.text;
                    while self.tokens[self.index].offset == name.end
                        && !matches!(self.tokens[self.index].text.as_str(), "" | ";" | "}" | "(")
                        && !is_identifier(&self.tokens[self.index].text)
                    {
                        let part = self.take();
                        spelling.push_str(&part.text);
                        name.end = part.end;
                    }
                    if !matches!(
                        spelling.as_str(),
                        "+" | "-"
                            | "*"
                            | "/"
                            | "%"
                            | "^"
                            | "&"
                            | "|"
                            | "~"
                            | "!"
                            | "="
                            | "<"
                            | ">"
                            | "+="
                            | "-="
                            | "*="
                            | "/="
                            | "%="
                            | "^="
                            | "&="
                            | "|="
                            | "<<"
                            | ">>"
                            | "<<="
                            | ">>="
                            | "=="
                            | "!="
                            | "<="
                            | ">="
                            | "<=>"
                            | "&&"
                            | "||"
                            | "++"
                            | "--"
                            | ","
                            | "->"
                            | "->*"
                    ) {
                        return Err(
                            Diagnostic::new(symbol.offset, "expected a C++ operator name")
                                .end(name.end),
                        );
                    }
                    name.text.push_str(&spelling);
                }
            }
            let signature = self.cpp_signature()?;
            if template && (name.text.starts_with("new<") || signature.is_none()) {
                return Err(Diagnostic::new(
                    name.offset,
                    "C++ member template selection requires a method name and a signature",
                )
                .end(name.end));
            }
            if name.text == "new" && signature.as_ref().is_some_and(|sig| sig.const_method) {
                return Err(
                    Diagnostic::new(name.offset, "C++ constructors cannot specify const")
                        .end(name.end),
                );
            }
            let alias = if self.at("as") {
                self.take();
                Some(self.name()?)
            } else if operator || template {
                return Err(Diagnostic::new(
                    name.offset,
                    if operator {
                        "C++ operator selection requires an alias"
                    } else {
                        "C++ member template selection requires an alias"
                    },
                )
                .end(name.end));
            } else {
                None
            };
            self.expect(";")?;
            members.push(CppMemberSelection {
                name,
                alias,
                signature,
            });
        }
        let close = self.expect("}")?;
        if members.is_empty() {
            return Err(Diagnostic::new(
                open.offset,
                "C++ class selection block must list at least one member",
            )
            .end(close.end));
        }
        Ok(members)
    }

    fn cpp_signature(&mut self) -> Result<Option<CppSignature>> {
        if !self.at("(") {
            return Ok(None);
        }
        self.take();
        let mut params = Vec::new();
        if !self.at(")") {
            loop {
                params.push(self.cpp_parameter_type()?);
                if !self.at(",") {
                    break;
                }
                self.take();
            }
        }
        self.expect(")")?;
        let const_method = self.at("const");
        if const_method {
            self.take();
        }
        if matches!(params.as_slice(), [ty] if ty == "void") {
            params.clear();
        }
        Ok(Some(CppSignature {
            params,
            const_method,
        }))
    }

    fn cpp_parameter_type(&mut self) -> Result<String> {
        let mut ty = String::new();
        let mut previous_word = false;
        let mut closing = Vec::new();
        loop {
            let token = &self.tokens[self.index];
            let part = token.text.as_str();
            if closing.is_empty() && matches!(part, "," | ")") && !ty.is_empty() {
                return Ok(ty);
            }
            let word = !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            let valid = match part {
                "<" => {
                    closing.push(">");
                    true
                }
                "(" => {
                    closing.push(")");
                    true
                }
                "[" => {
                    closing.push("]");
                    true
                }
                ">" | ")" | "]" => closing.pop() == Some(part),
                ">>" => closing.pop() == Some(">") && closing.pop() == Some(">"),
                "," => !closing.is_empty(),
                ":" => {
                    if self
                        .tokens
                        .get(self.index + 1)
                        .is_some_and(|next| next.text == ":")
                    {
                        ty.push_str("::");
                        previous_word = false;
                        self.index += 2;
                        continue;
                    }
                    false
                }
                "*" | "&" | "&&" | "+" | "-" => true,
                _ => word,
            };
            if !valid {
                return Err(
                    Diagnostic::new(token.offset, "expected a C++ parameter type").end(token.end),
                );
            }
            if word && (previous_word || ty.ends_with('*')) {
                ty.push(' ');
            } else if ty.ends_with('>') && part.starts_with('>') {
                // Adjacent template closers remain valid under older C++ standards.
                ty.push(' ');
            }
            ty.push_str(part);
            previous_word = word;
            self.index += 1;
        }
    }

    fn cpp_name(&mut self) -> Result<Token> {
        self.cpp_template_name(false)
    }

    fn cpp_template_name(&mut self, member: bool) -> Result<Token> {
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
        while !(self.at("")
            || self.at(";")
            || self.at("}")
            || depth == 0 && (self.at("as") || self.at("{") || self.at("(")))
        {
            let token = self.take();
            match token.text.as_str() {
                "<" => depth += 1,
                ">" => depth -= 1,
                ">>" => depth -= 2,
                ":" | "," | "*" | "&" => {}
                "+" | "-" if depth > 0 && name.text.ends_with(['<', ',']) => {}
                part if part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') => {}
                _ => {
                    let message = if depth > 0 {
                        format!(
                            "unsupported token '{}' in C++ template argument; use a concrete type or constant",
                            token.text
                        )
                    } else {
                        "invalid C++ name token".into()
                    };
                    return Err(Diagnostic::new(token.offset, message).end(token.end));
                }
            }
            if depth < 0 {
                return Err(
                    Diagnostic::new(token.offset, "unmatched '>' in C++ name").end(token.end)
                );
            }
            let identifier_byte = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
            if name.text.as_bytes().last().is_some_and(identifier_byte)
                && token.text.as_bytes().first().is_some_and(identifier_byte)
            {
                name.text.push(' ');
            }
            name.text.push_str(&token.text);
            name.end = token.end;
            if member && depth == 0 && matches!(token.text.as_str(), ">" | ">>") {
                break;
            }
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

    pub(super) fn law(&mut self) -> Result<LawDeclaration> {
        let start = self.expect("law")?.offset;
        let name = self.name()?;
        let parameters = self.parameters()?;
        let requires = if self.at("requires") {
            let keyword = self.take();
            Some(self.predicate_clause(keyword, Self::expression_allow_struct)?)
        } else {
            None
        };
        let keyword = self.expect("ensures")?;
        let ensures = self.predicate_clause(keyword, Self::expression_allow_struct)?;
        let end = self.expect(";")?.end;
        Ok(LawDeclaration {
            name,
            parameters,
            requires,
            ensures,
            start,
            end,
        })
    }

    fn parameters(&mut self) -> Result<Vec<(Token, TypeExpr)>> {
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
        Ok(parameters)
    }

    fn predicate_clause(
        &mut self,
        keyword: Token,
        expression: fn(&mut Self) -> Result<Expression>,
    ) -> Result<ContractClause> {
        self.expect("(")?;
        let predicate = expression(self)?;
        self.expect(")")?;
        Ok(ContractClause { keyword, predicate })
    }

    pub(super) fn function(
        &mut self,
        visibility: Visibility,
        requirement: bool,
        generated: bool,
    ) -> Result<Function> {
        let inline = self.at("inline");
        if inline {
            self.take();
        }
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
        if inline && asynchronous {
            return Err(Diagnostic::new(
                self.tokens[self.index].offset,
                "inline cannot be used on async functions",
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
        let parameters = self.parameters()?;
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
        let mut contracts: Vec<ContractClause> = Vec::new();
        while self.at("requires") || self.at("ensures") {
            let keyword = self.take();
            if requirement
                || generated
                || asynchronous
                || !generics.is_empty()
                || !lifetimes.is_empty()
            {
                return Err(Diagnostic::new(
                    keyword.offset,
                    "contracts require a plain synchronous function with a body",
                )
                .end(keyword.end));
            }
            if contracts
                .iter()
                .any(|clause| clause.keyword.text == keyword.text)
            {
                return Err(Diagnostic::new(
                    keyword.offset,
                    format!("duplicate '{}' clause", keyword.text),
                )
                .end(keyword.end));
            }
            contracts.push(self.predicate_clause(keyword, Self::expression_no_struct)?);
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
            inline,
            asynchronous,
            boundary: None,
            link_name: None,
            unsafe_call: false,
            name,
            visibility,
            parameters,
            result,
            contracts,
            body,
            lifetimes,
            outlives,
            generics,
            signature_only,
            associated_constant: false,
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

    pub(super) fn tuple_fields(&mut self) -> Result<Vec<(Token, TypeExpr, Visibility)>> {
        self.expect("(")?;
        let mut fields = Vec::new();
        let mut index = 0usize;
        while !self.at(")") {
            let visibility = if self.at("pub") {
                self.take();
                Visibility::Public
            } else if self.at("private") {
                self.take();
                Visibility::Private
            } else {
                Visibility::Module
            };
            let ty = self.type_expr()?;
            let name = Token {
                text: index.to_string(),
                offset: ty.token.offset,
                end: ty.token.end,
            };
            fields.push((name, ty, visibility));
            index += 1;
            if !self.comma()? {
                break;
            }
        }
        self.expect(")")?;
        self.expect(";")?;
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
            } else if self.at("comptime") || self.at("const") {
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
        let statements = self.with_struct_literals(true, |this| {
            let mut statements = Vec::new();
            while !this.at("}") {
                if this.at("") {
                    return Err(Diagnostic::new(
                        this.tokens[this.index].offset,
                        "expected '}'",
                    ));
                }
                statements.push(this.statement()?);
            }
            Ok(statements)
        })?;
        self.expect("}")?;
        Ok(statements)
    }

    pub(super) fn expr_block(&mut self) -> Result<Block> {
        self.expect("{")?;
        let (statements, tail) = self.with_struct_literals(true, |this| {
            let mut statements = Vec::new();
            let mut tail = None;
            while !this.at("}") {
                if this.at("") {
                    return Err(Diagnostic::new(
                        this.tokens[this.index].offset,
                        "expected '}'",
                    ));
                }
                match this.tokens[this.index].text.as_str() {
                    "unsafe" | "defer" | "errdefer" | "const" | "var" | "return" | "while"
                    | "break" | "continue" | "{" | "dispatch" => {
                        statements.push(this.statement()?);
                    }
                    "tail"
                        if this
                            .tokens
                            .get(this.index + 1)
                            .is_some_and(|t| t.text == "return") =>
                    {
                        statements.push(this.statement()?);
                    }
                    token
                        if token.starts_with('\'')
                            && this
                                .tokens
                                .get(this.index + 1)
                                .is_some_and(|next| next.text == ":") =>
                    {
                        statements.push(this.statement()?);
                    }
                    "if" => {
                        let token = this.take();
                        if let Some(expr) = this.parse_block_if(token, false, &mut statements)? {
                            tail = Some(Box::new(expr));
                            break;
                        }
                    }
                    "comptime" if this.at_comptime_if() => {
                        let token = this.take();
                        this.take();
                        if let Some(expr) = this.parse_block_if(token, true, &mut statements)? {
                            tail = Some(Box::new(expr));
                            break;
                        }
                    }
                    "match" => {
                        let token = this.take();
                        let expr = this.parse_match_expr(token)?;
                        if this.at("}") {
                            tail = Some(Box::new(expr));
                            break;
                        }
                        if this.at(";") {
                            this.take();
                        }
                        statements.push(Statement::Expression(expr));
                    }
                    _ => {
                        let expr = this.expression(0)?;
                        if this.at("}") {
                            tail = Some(Box::new(expr));
                            break;
                        }
                        this.expect(";")?;
                        statements.push(Statement::Expression(expr));
                    }
                }
            }
            Ok((statements, tail))
        })?;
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
            "comptime" if self.at_comptime_if() => {
                self.take();
                self.take();
                self.parse_if_stmt(true)?
            }
            "if" => {
                self.take();
                self.parse_if_stmt(false)?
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
                    let condition = self.expression_no_struct()?;
                    Statement::While(Some(label), condition, self.block()?)
                }
            }
            "while" => {
                self.take();
                let condition = self.expression_no_struct()?;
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
        let start = self.expression_no_struct()?;
        let inclusive = if self.at("..=") {
            self.take();
            true
        } else {
            self.expect("..")?;
            false
        };
        let end = self.expression_no_struct()?;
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
        let value = self.expression_no_struct()?;
        let (arms, _) = self.parse_match_arms()?;
        Ok(Statement::Match {
            dispatch,
            value,
            arms,
        })
    }

    pub(super) fn parse_match_arms(&mut self) -> Result<(Vec<Arm>, usize)> {
        self.expect("{")?;
        let arms = self.with_struct_literals(true, |this| {
            let mut arms = Vec::new();
            while !this.at("}") {
                let (name, integer, bindings) = if this.at("-")
                    && this
                        .tokens
                        .get(this.index + 1)
                        .is_some_and(|t| t.text.starts_with(|c: char| c.is_ascii_digit()))
                {
                    let minus = this.take();
                    let mut token = this.take();
                    token.offset = minus.offset;
                    (token, Some(true), PatternBindings::Unit)
                } else if this.tokens[this.index]
                    .text
                    .starts_with(|c: char| c.is_ascii_digit())
                {
                    (this.take(), Some(false), PatternBindings::Unit)
                } else {
                    let name = this.path()?;
                    let bindings = if this.at("(") {
                        this.take();
                        let mut values = Vec::new();
                        while !this.at(")") {
                            values.push(this.name()?);
                            if !this.comma()? {
                                break;
                            }
                        }
                        this.expect(")")?;
                        PatternBindings::Tuple(values)
                    } else if this.at("{") {
                        this.take();
                        let mut fields = Vec::new();
                        while !this.at("}") {
                            let field = this.name()?;
                            let binding = if this.at(":") {
                                this.take();
                                this.name()?
                            } else {
                                field.clone()
                            };
                            fields.push((field, binding));
                            if !this.comma()? {
                                break;
                            }
                        }
                        this.expect("}")?;
                        PatternBindings::Record(fields)
                    } else {
                        PatternBindings::Unit
                    };
                    (name, None, bindings)
                };
                let guard = if this.at("if") {
                    this.take();
                    Some(this.expression(0)?)
                } else {
                    None
                };
                this.expect("=>")?;
                let (body, tail) = if this.at("{") {
                    let block = this.expr_block()?;
                    if this.at(",") {
                        this.take();
                    }
                    (block.statements, block.tail)
                } else {
                    let (body, tail) = match this.tokens[this.index].text.as_str() {
                        "return" => {
                            let token = this.take();
                            let value = if this.at(",") || this.at("}") {
                                None
                            } else {
                                Some(this.expression(0)?)
                            };
                            (vec![Statement::Return(token, value)], None)
                        }
                        "break" | "continue" => {
                            let token = this.take();
                            let label = if this.tokens[this.index].text.starts_with('\'') {
                                Some(this.take())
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
                        _ => (Vec::new(), Some(Box::new(this.expression(0)?))),
                    };
                    if !this.at("}") {
                        this.expect(",")?;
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
            Ok(arms)
        })?;
        let close = self.expect("}")?;
        Ok((arms, close.end))
    }
}

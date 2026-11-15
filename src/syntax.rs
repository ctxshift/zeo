pub use crate::diagnostics::Diagnostic;

pub type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Clone, serde::Serialize)]
pub struct Token {
    pub text: String,
    pub offset: usize,
    pub end: usize,
}

#[derive(Clone, serde::Serialize)]
pub struct Function {
    pub asynchronous: bool,
    pub portable: bool,
    pub boundary: Option<Boundary>,
    pub link_name: Option<String>,
    pub unsafe_call: bool,
    pub name: Token,
    pub visibility: Visibility,
    pub parameters: Vec<(Token, TypeExpr)>,
    pub result: TypeExpr,
    pub body: Vec<Statement>,
    pub lifetimes: Vec<Token>,
    pub outlives: Vec<(Token, Token)>,
    pub generics: Vec<GenericParameter>,
    pub signature_only: bool,
    pub methods: Vec<Method>,
    pub generator: Option<Expression>,
}

#[derive(Clone, serde::Serialize)]
pub struct NamedTest {
    pub name: String,
    pub offset: usize,
    pub function: Function,
}

#[derive(Clone, serde::Serialize)]
pub struct Method {
    pub interface: usize,
    pub receiver: crate::check::Type,
    pub name: String,
    pub target: (usize, String),
    pub qualification: String,
    pub binding: Option<String>,
    pub operator: Option<String>,
}

#[derive(Clone, serde::Serialize)]
pub enum GenericParameter {
    Type(Token, Vec<Token>),
    Value(Token, TypeExpr),
}

#[derive(Clone, serde::Serialize)]
pub enum GenericArgument {
    Type(TypeExpr),
    Value(Expression),
}

#[derive(Clone, serde::Serialize)]
pub struct Interface {
    pub name: Token,
    pub visibility: Visibility,
    pub methods: Vec<Function>,
    pub types: Vec<AssociatedType>,
    pub constants: Vec<AssociatedConstant>,
}

#[derive(Clone, serde::Serialize)]
pub struct AssociatedType {
    pub name: Token,
    pub value: Option<TypeExpr>,
}

#[derive(Clone, serde::Serialize)]
pub struct AssociatedConstant {
    pub name: Token,
    pub ty: TypeExpr,
    pub value: Option<Expression>,
}

#[derive(Clone, serde::Serialize)]
pub struct Implementation {
    pub lifetimes: Vec<Token>,
    pub generics: Vec<GenericParameter>,
    pub interface: Token,
    pub ty: TypeExpr,
    pub methods: Vec<Function>,
    pub types: Vec<AssociatedType>,
    pub constants: Vec<AssociatedConstant>,
}

#[derive(Clone, serde::Serialize)]
pub struct TypeExpr {
    pub token: Token,
    pub kind: TypeKind,
}

#[derive(Clone, serde::Serialize)]
pub enum TypeKind {
    Resolved(crate::check::Type),
    Name,
    Applied(Vec<TypeExpr>),
    Tuple(Vec<TypeExpr>),
    Array(Box<TypeExpr>, Token),
    Reference {
        inner: Box<TypeExpr>,
        mutable: bool,
        lifetime: Option<Token>,
    },
}

#[derive(Clone, serde::Serialize)]
pub struct Record {
    pub local: bool,
    pub representation: Option<Representation>,
    pub name: Token,
    pub lifetimes: Vec<Token>,
    pub generics: Vec<GenericParameter>,
    pub visibility: Visibility,
    pub fields: Vec<(Token, TypeExpr, Visibility)>,
    pub resource: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Boundary {
    Import,
    Export,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Representation {
    pub packed: bool,
    pub alignment: Option<usize>,
}

#[derive(Clone, serde::Serialize)]
pub struct Enumeration {
    pub name: Token,
    pub lifetimes: Vec<Token>,
    pub generics: Vec<GenericParameter>,
    pub visibility: Visibility,
    pub variants: Vec<(Token, Payload)>,
}

#[derive(Clone, serde::Serialize)]
pub enum Payload {
    Unit,
    Tuple(Vec<TypeExpr>),
    Record(Vec<(Token, TypeExpr, Visibility)>),
}

#[derive(Clone, serde::Serialize)]
pub struct Arm {
    pub name: Token,
    pub bindings: PatternBindings,
    pub guard: Option<Expression>,
    pub body: Vec<Statement>,
}

#[derive(Clone, serde::Serialize)]
pub enum PatternBindings {
    Unit,
    Tuple(Vec<Token>),
    Record(Vec<(Token, Token)>),
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Visibility {
    Module,
    Public,
    Private,
}

#[derive(Clone, serde::Serialize)]
pub struct Import {
    pub path: Token,
    pub alias: Token,
}

#[derive(Clone, serde::Serialize)]
pub struct CppImport {
    pub alias: Token,
    pub header: Token,
    pub selections: Vec<CppSelection>,
}

#[derive(Clone, serde::Serialize)]
pub struct CImport {
    pub alias: Token,
    pub header: Token,
    pub selections: Vec<CppSelection>,
}

#[derive(Clone, serde::Serialize)]
pub struct CppSelection {
    pub name: Token,
    pub alias: Option<Token>,
    pub macro_constant: bool,
}

#[derive(Clone, serde::Serialize)]
pub struct Static {
    pub name: Token,
    pub mutable: bool,
    pub visibility: Visibility,
    pub initializer: String,
}

#[derive(Clone, serde::Serialize)]
pub struct Constant {
    pub name: Token,
    pub visibility: Visibility,
    pub ty: TypeExpr,
    pub value: Expression,
}

#[derive(Clone, Default, serde::Serialize)]
pub struct Unit {
    pub tests: Vec<NamedTest>,
    pub constants: Vec<Constant>,
    pub statics: Vec<Static>,
    pub runtime_implementations: Vec<RuntimeImplementation>,
    pub imports: Vec<Import>,
    pub cpp_imports: Vec<CppImport>,
    pub c_imports: Vec<CImport>,
    pub functions: Vec<Function>,
    pub records: Vec<Record>,
    pub enumerations: Vec<Enumeration>,
    pub interfaces: Vec<Interface>,
    pub implementations: Vec<Implementation>,
    pub methods: Vec<Method>,
    pub schemas: Vec<Generator>,
    pub generated_records: Vec<Generator>,
}

#[derive(Clone, serde::Serialize)]
pub struct RuntimeImplementation {
    pub interface_file: usize,
    pub interface_name: String,
    pub concrete: crate::check::Type,
    pub associated: Vec<crate::check::Type>,
    pub methods: std::collections::BTreeMap<String, (usize, String)>,
}

#[derive(Clone, serde::Serialize)]
pub struct Generator {
    pub name: Token,
    pub visibility: Visibility,
    pub expression: Expression,
}

#[derive(Clone, serde::Serialize)]
pub enum Statement {
    Local {
        name: Token,
        mutable: bool,
        ty: Option<TypeExpr>,
        value: Option<Expression>,
    },
    Return(Token, Option<Expression>),
    If(Expression, Vec<Statement>, Vec<Statement>),
    While(Expression, Vec<Statement>),
    Break(Token),
    Continue(Token),
    Block(Vec<Statement>),
    Unsafe(Vec<Statement>),
    Expression(Expression),
    Match(Expression, Vec<Arm>),
    Defer {
        token: Token,
        error_only: bool,
        body: Vec<Statement>,
    },
}

#[derive(Clone, serde::Serialize)]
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
            ExpressionKind::Call(callee, _)
            | ExpressionKind::Field(callee, _)
            | ExpressionKind::Index(callee, _) => callee.span().start..self.token.end,
            ExpressionKind::Not(inner)
            | ExpressionKind::Unary(inner)
            | ExpressionKind::Deref(inner) => self.token.offset..inner.span().end,
            ExpressionKind::Borrow { inner, .. } => self.token.offset..inner.span().end,
            ExpressionKind::Try(inner)
            | ExpressionKind::Await(inner)
            | ExpressionKind::Move(inner) => self.token.offset..inner.span().end,
            _ => self.token.offset..self.token.end,
        }
    }
}

#[derive(Clone, serde::Serialize)]
pub enum ExpressionKind {
    Literal,
    Name,
    Void,
    Not(Box<Expression>),
    Unary(Box<Expression>),
    Binary(Box<Expression>, Box<Expression>),
    Call(Box<Expression>, Vec<Expression>),
    Specialize(Box<Expression>, Vec<GenericArgument>),
    Assign(Box<Expression>, Box<Expression>),
    Record(TypeExpr, Vec<(Token, Expression)>),
    Tuple(Vec<Expression>),
    Array(Vec<Expression>),
    Repeat(Box<Expression>, Token),
    Field(Box<Expression>, Token),
    Index(Box<Expression>, Box<Expression>),
    Borrow {
        inner: Box<Expression>,
        mutable: bool,
    },
    Deref(Box<Expression>),
    Try(Box<Expression>),
    Await(Box<Expression>),
    Move(Box<Expression>),
}

pub(crate) fn parse_recover(source: &str) -> (Unit, Vec<Diagnostic>) {
    let tokens = match lex(source) {
        Ok(tokens) => tokens,
        Err(error) => {
            let (unit, _) = parse_recover(&source[..error.offset]);
            return (unit, vec![error]);
        }
    };
    let mut parser = Parser { tokens, index: 0 };
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    let mut constants = Vec::new();
    let mut statics = Vec::new();
    let mut imports = Vec::new();
    let mut cpp_imports = Vec::new();
    let mut c_imports = Vec::new();
    let mut records = Vec::new();
    let mut enumerations = Vec::new();
    let mut interfaces = Vec::new();
    let mut implementations = Vec::new();
    let mut schemas = Vec::new();
    let mut generated_records = Vec::new();
    let mut errors = Vec::new();
    while !parser.at("") {
        let start = parser.index;
        let result = (|| -> Result<()> {
            if parser.at("cpp") {
                cpp_imports.push(parser.cpp_import()?);
                return Ok(());
            }
            if parser.at("c") {
                c_imports.push(parser.c_import()?);
                return Ok(());
            }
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
            if parser.at("test") {
                parser.take();
                let label = parser.take();
                if !label.text.starts_with('"') {
                    return Err(Diagnostic::new(label.offset, "test requires a quoted name"));
                }
                let name = String::from_utf8(decode_string(&label)?)
                    .map_err(|_| Diagnostic::new(label.offset, "test name must be valid UTF-8"))?;
                if name.is_empty() {
                    return Err(Diagnostic::new(label.offset, "test name must not be empty"));
                }
                if name.chars().any(char::is_control) {
                    return Err(Diagnostic::new(
                        label.offset,
                        "test name must not contain control characters",
                    ));
                }
                let mut body = parser.block()?;
                let result_token = Token {
                    text: "Result.Ok".into(),
                    offset: label.offset,
                    end: label.offset,
                };
                body.push(Statement::Return(
                    result_token.clone(),
                    Some(Expression {
                        token: result_token,
                        kind: ExpressionKind::Name,
                    }),
                ));
                tests.push(NamedTest {
                    name,
                    offset: label.offset,
                    function: Function {
                        asynchronous: false,
                        portable: false,
                        boundary: None,
                        link_name: None,
                        unsafe_call: false,
                        name: Token {
                            text: "main".into(),
                            offset: label.offset,
                            end: label.end,
                        },
                        visibility: Visibility::Module,
                        parameters: Vec::new(),
                        result: TypeExpr {
                            token: Token {
                                text: "Result".into(),
                                offset: label.offset,
                                end: label.end,
                            },
                            kind: TypeKind::Applied(vec![
                                TypeExpr {
                                    token: Token {
                                        text: "void".into(),
                                        offset: label.offset,
                                        end: label.end,
                                    },
                                    kind: TypeKind::Name,
                                },
                                TypeExpr {
                                    token: Token {
                                        text: "i32".into(),
                                        offset: label.offset,
                                        end: label.end,
                                    },
                                    kind: TypeKind::Name,
                                },
                            ]),
                        },
                        body,
                        lifetimes: Vec::new(),
                        outlives: Vec::new(),
                        generics: Vec::new(),
                        signature_only: false,
                        methods: Vec::new(),
                        generator: None,
                    },
                });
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
            if parser.at("const") {
                parser.take();
                let name = parser.name()?;
                parser.expect(":")?;
                let ty = parser.type_expr()?;
                parser.expect("=")?;
                let value = parser.expression(0)?;
                parser.expect(";")?;
                constants.push(Constant {
                    name,
                    visibility,
                    ty,
                    value,
                });
                return Ok(());
            }
            if parser.at("static") {
                parser.take();
                let mutable = if parser.at("mut") {
                    parser.take();
                    true
                } else {
                    false
                };
                let name = parser.name()?;
                parser.expect(":")?;
                let result = parser.type_expr()?;
                parser.expect("=")?;
                let value = parser.expression(0)?;
                parser.expect(";")?;
                let initializer = format!("$static_{}", name.text);
                functions.push(Function {
                    asynchronous: false,
                    portable: false,
                    boundary: None,
                    link_name: None,
                    unsafe_call: false,
                    name: Token {
                        text: initializer.clone(),
                        ..name.clone()
                    },
                    visibility: Visibility::Private,
                    parameters: Vec::new(),
                    result,
                    body: vec![Statement::Return(name.clone(), Some(value))],
                    lifetimes: Vec::new(),
                    outlives: Vec::new(),
                    generics: Vec::new(),
                    signature_only: false,
                    methods: Vec::new(),
                    generator: None,
                });
                statics.push(Static {
                    name,
                    mutable,
                    visibility,
                    initializer,
                });
                return Ok(());
            }
            if parser.at("schema") || parser.at("comptime") {
                let schema = parser.take().text == "schema";
                if !schema && parser.at("fn") {
                    functions.push(parser.function(visibility, false, true)?);
                    return Ok(());
                }
                if !schema {
                    parser.expect("struct")?;
                }
                let name = parser.name()?;
                parser.expect("=")?;
                let expression = parser.expression(0)?;
                parser.expect(";")?;
                let generator = Generator {
                    name,
                    visibility,
                    expression,
                };
                if schema {
                    schemas.push(generator);
                } else {
                    generated_records.push(generator);
                }
                return Ok(());
            }
            if parser.at("extern") || parser.at("export") {
                let boundary = if parser.take().text == "extern" {
                    Boundary::Import
                } else {
                    Boundary::Export
                };
                parser.expect("C")?;
                let mut function =
                    parser.function(visibility, boundary == Boundary::Import, false)?;
                if boundary == Boundary::Import && !function.signature_only {
                    return Err(Diagnostic::new(
                        function.name.offset,
                        "extern C declarations require a semicolon, without a body",
                    ));
                }
                if !function.generics.is_empty() {
                    return Err(Diagnostic::new(
                        function.name.offset,
                        "C boundaries cannot have generic parameters",
                    ));
                }
                function.boundary = Some(boundary);
                functions.push(function);
                return Ok(());
            }
            let representation = if parser.at("repr") {
                parser.take();
                parser.expect("(")?;
                parser.expect("C")?;
                let mut representation = Representation {
                    packed: false,
                    alignment: None,
                };
                while parser.at(",") {
                    parser.take();
                    let option = parser.take();
                    match option.text.as_str() {
                        "packed" if !representation.packed => representation.packed = true,
                        "align" if representation.alignment.is_none() => {
                            parser.expect("(")?;
                            let value = parser.take();
                            let alignment: usize = value.text.parse().map_err(|_| {
                                Diagnostic::new(
                                    value.offset,
                                    "alignment must be a decimal power of two",
                                )
                            })?;
                            if !alignment.is_power_of_two() || alignment > 8192 {
                                return Err(Diagnostic::new(
                                    value.offset,
                                    "alignment must be a power of two up to 8192",
                                ));
                            }
                            representation.alignment = Some(alignment);
                            parser.expect(")")?;
                        }
                        _ => {
                            return Err(Diagnostic::new(
                                option.offset,
                                "unknown or duplicate C representation option",
                            ));
                        }
                    }
                }
                parser.expect(")")?;
                if representation.packed && representation.alignment.is_some() {
                    return Err(Diagnostic::new(
                        parser.tokens[parser.index - 1].offset,
                        "packed and explicit alignment cannot be combined",
                    ));
                }
                if !parser.at("struct") {
                    return Err(Diagnostic::new(
                        parser.tokens[parser.index].offset,
                        "repr(C) requires a struct",
                    ));
                }
                Some(representation)
            } else {
                None
            };
            let local = parser.at("local");
            if local {
                parser.take();
            }
            if parser.at("struct") || parser.at("resource") {
                let resource = parser.at("resource");
                if resource {
                    parser.take();
                    parser.expect("struct")?;
                } else {
                    parser.take();
                }
                let name = parser.name()?;
                let (lifetimes, generics) =
                    parser.generic_parameters_named("duplicate type parameter")?;
                let fields = parser.fields()?;
                records.push(Record {
                    local,
                    representation,
                    name,
                    lifetimes,
                    generics,
                    visibility,
                    fields,
                    resource,
                });
                return Ok(());
            }
            if local {
                return Err(Diagnostic::new(
                    parser.tokens[parser.index].offset,
                    "local requires a struct declaration",
                ));
            }
            if parser.at("enum") {
                parser.take();
                let name = parser.name()?;
                let (lifetimes, generics) =
                    parser.generic_parameters_named("duplicate type parameter")?;
                parser.expect("{")?;
                let mut variants = Vec::new();
                while !parser.at("}") {
                    let name = parser.name()?;
                    let payload = if parser.at("(") {
                        parser.take();
                        let mut elements = Vec::new();
                        while !parser.at(")") {
                            elements.push(parser.type_expr()?);
                            if !parser.comma()? {
                                break;
                            }
                        }
                        parser.expect(")")?;
                        Payload::Tuple(elements)
                    } else if parser.at("{") {
                        Payload::Record(parser.fields()?)
                    } else {
                        Payload::Unit
                    };
                    variants.push((name, payload));
                    if !parser.comma()? {
                        break;
                    }
                }
                parser.expect("}")?;
                enumerations.push(Enumeration {
                    name,
                    lifetimes,
                    generics,
                    visibility,
                    variants,
                });
                return Ok(());
            }
            if parser.at("interface") {
                parser.take();
                let name = parser.name()?;
                parser.expect("{")?;
                let mut methods = Vec::new();
                let mut types = Vec::new();
                let mut constants = Vec::new();
                while !parser.at("}") {
                    if parser.at("type") {
                        types.push(parser.associated_type(true)?);
                    } else if parser.at("const") {
                        constants.push(parser.associated_constant(true)?);
                    } else {
                        methods.push(parser.function(Visibility::Public, true, false)?);
                    }
                }
                parser.expect("}")?;
                interfaces.push(Interface {
                    name,
                    visibility,
                    methods,
                    types,
                    constants,
                });
            } else if parser.at("impl") {
                parser.take();
                let (lifetimes, generics) = parser.generic_parameters()?;
                let interface = parser.path()?;
                parser.expect("for")?;
                let ty = parser.type_expr()?;
                parser.expect("{")?;
                let mut methods = Vec::new();
                let mut types = Vec::new();
                let mut constants = Vec::new();
                while !parser.at("}") {
                    if parser.at("type") {
                        types.push(parser.associated_type(false)?);
                    } else if parser.at("const") {
                        constants.push(parser.associated_constant(false)?);
                    } else {
                        if parser.at("async") {
                            return Err(Diagnostic::new(
                                parser.tokens[parser.index].offset,
                                "async interface implementations require an explicit task-storage contract and are not supported yet",
                            ));
                        }
                        methods.push(parser.function(Visibility::Module, false, false)?);
                    }
                }
                parser.expect("}")?;
                implementations.push(Implementation {
                    lifetimes,
                    generics,
                    interface,
                    ty,
                    methods,
                    types,
                    constants,
                });
            } else {
                functions.push(parser.function(visibility, false, false)?);
            }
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
            while !parser.at("")
                && !parser.at("fn")
                && !parser.at("test")
                && !parser.at("pub")
                && !parser.at("private")
                && !parser.at("struct")
                && !parser.at("enum")
                && !parser.at("static")
                && !parser.at("const")
                && !parser.at("cpp")
            {
                parser.take();
            }
        }
    }
    (
        Unit {
            tests,
            constants,
            statics,
            runtime_implementations: Vec::new(),
            imports,
            cpp_imports,
            c_imports,
            functions,
            records,
            enumerations,
            interfaces,
            implementations,
            methods: Vec::new(),
            schemas,
            generated_records,
        },
        errors,
    )
}

pub(crate) fn lex(source: &str) -> Result<Vec<Token>> {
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
        let length = if byte == b'"' || rest.starts_with("b\"") || rest.starts_with("b'") {
            let quote = usize::from(byte == b'b');
            let character = rest.starts_with("b'");
            let delimiter = if character { b'\'' } else { b'"' };
            let bytes = rest.as_bytes();
            let mut end = quote + 1;
            let mut closed = false;
            while end < bytes.len() {
                if bytes[end] == b'\\' {
                    end += 1;
                    if end < bytes.len() {
                        end += 1;
                    }
                } else if bytes[end] == delimiter {
                    end += 1;
                    closed = true;
                    break;
                } else if matches!(bytes[end], b'\n' | b'\r') {
                    return Err(Diagnostic::new(
                        offset + end,
                        if character {
                            "newline in byte character literal"
                        } else {
                            "newline in string literal"
                        },
                    ));
                } else {
                    end += 1;
                }
            }
            if !closed {
                return Err(Diagnostic::new(
                    offset,
                    if character {
                        "unterminated byte character literal"
                    } else {
                        "unterminated string literal"
                    },
                )
                .end(source.len()));
            }
            end
        } else if byte.is_ascii_digit()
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
        } else if byte == b'\''
            && rest
                .as_bytes()
                .get(1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            1 + rest[1..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count()
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            rest.bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count()
        } else if ["->", "=>", "==", "!=", "<=", ">=", "&&", "||", "<<", ">>"]
            .iter()
            .any(|op| rest.starts_with(op))
        {
            2
        } else if "(){}[];:,=!<>-.+*/%~&|^".contains(char::from(byte)) {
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

pub(crate) fn decode_string(token: &Token) -> Result<Vec<u8>> {
    let raw = token.text.as_bytes();
    let bytes_literal = raw.first() == Some(&b'b');
    let start = if bytes_literal { 2 } else { 1 };
    let mut decoded = Vec::with_capacity(raw.len().saturating_sub(start + 1));
    let mut index = start;
    while index + 1 < raw.len() {
        if raw[index] != b'\\' {
            if bytes_literal && !raw[index].is_ascii() {
                return Err(Diagnostic::new(
                    token.offset + index,
                    if raw.get(1) == Some(&b'\'') {
                        "byte character requires ASCII or escapes"
                    } else {
                        "byte string requires ASCII or escapes"
                    },
                ));
            }
            decoded.push(raw[index]);
            index += 1;
            continue;
        }
        let escape = index;
        index += 1;
        let Some(&kind) = raw.get(index) else {
            return Err(Diagnostic::new(
                token.offset + escape,
                "incomplete string escape",
            ));
        };
        index += 1;
        match kind {
            b'0' => decoded.push(0),
            b'n' => decoded.push(b'\n'),
            b'r' => decoded.push(b'\r'),
            b't' => decoded.push(b'\t'),
            b'"' => decoded.push(b'"'),
            b'\'' => decoded.push(b'\''),
            b'\\' => decoded.push(b'\\'),
            b'x' => {
                let digits = raw.get(index..index + 2).ok_or_else(|| {
                    Diagnostic::new(token.offset + escape, "byte escape requires two hex digits")
                })?;
                let hex = |byte: u8| -> Option<u8> {
                    match byte {
                        b'0'..=b'9' => Some(byte - b'0'),
                        b'a'..=b'f' => Some(byte - b'a' + 10),
                        b'A'..=b'F' => Some(byte - b'A' + 10),
                        _ => None,
                    }
                };
                let (Some(high), Some(low)) = (hex(digits[0]), hex(digits[1])) else {
                    return Err(Diagnostic::new(
                        token.offset + escape,
                        "invalid hex byte escape",
                    ));
                };
                decoded.push(high * 16 + low);
                index += 2;
            }
            b'u' if !bytes_literal => {
                if raw.get(index) != Some(&b'{') {
                    return Err(Diagnostic::new(
                        token.offset + escape,
                        "Unicode escape requires braces",
                    ));
                }
                index += 1;
                let digits_start = index;
                let mut scalar = 0u32;
                while let Some(&byte) = raw.get(index) {
                    if byte == b'}' {
                        break;
                    }
                    let digit = match byte {
                        b'0'..=b'9' => u32::from(byte - b'0'),
                        b'a'..=b'f' => u32::from(byte - b'a' + 10),
                        b'A'..=b'F' => u32::from(byte - b'A' + 10),
                        _ => {
                            return Err(Diagnostic::new(
                                token.offset + index,
                                "invalid Unicode escape digit",
                            ));
                        }
                    };
                    scalar = scalar
                        .checked_mul(16)
                        .and_then(|value| value.checked_add(digit))
                        .ok_or_else(|| {
                            Diagnostic::new(token.offset + escape, "Unicode escape is too large")
                        })?;
                    index += 1;
                    if index - digits_start > 6 {
                        return Err(Diagnostic::new(
                            token.offset + escape,
                            "Unicode escape has more than six digits",
                        ));
                    }
                }
                if index == digits_start || raw.get(index) != Some(&b'}') {
                    return Err(Diagnostic::new(
                        token.offset + escape,
                        "incomplete Unicode escape",
                    ));
                }
                index += 1;
                let ch = char::from_u32(scalar).ok_or_else(|| {
                    Diagnostic::new(token.offset + escape, "invalid Unicode scalar value")
                })?;
                let mut encoded = [0u8; 4];
                decoded.extend_from_slice(ch.encode_utf8(&mut encoded).as_bytes());
            }
            _ => {
                return Err(Diagnostic::new(
                    token.offset + escape,
                    "unknown string escape",
                ));
            }
        }
    }
    if !bytes_literal && std::str::from_utf8(&decoded).is_err() {
        return Err(Diagnostic::new(
            token.offset,
            "text literal is not valid UTF-8",
        ));
    }
    Ok(decoded)
}

pub(crate) fn decode_byte_character(token: &Token) -> Result<u8> {
    let bytes = decode_string(token)?;
    if bytes.len() != 1 {
        return Err(Diagnostic::new(
            token.offset,
            "byte character literal must contain exactly one byte",
        )
        .end(token.end));
    }
    Ok(bytes[0])
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn c_import(&mut self) -> Result<CImport> {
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

    fn cpp_import(&mut self) -> Result<CppImport> {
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

    fn associated_type(&mut self, requirement: bool) -> Result<AssociatedType> {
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

    fn associated_constant(&mut self, requirement: bool) -> Result<AssociatedConstant> {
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

    fn function(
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

    fn fields(&mut self) -> Result<Vec<(Token, TypeExpr, Visibility)>> {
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
    fn generic_parameters(&mut self) -> Result<(Vec<Token>, Vec<GenericParameter>)> {
        self.generic_parameters_named("duplicate generic parameter")
    }
    fn generic_parameters_named(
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

    fn length_token(&mut self) -> Result<Token> {
        if self.tokens[self.index]
            .text
            .starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        {
            self.path()
        } else {
            Ok(self.take())
        }
    }

    fn type_expr(&mut self) -> Result<TypeExpr> {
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
    fn path(&mut self) -> Result<Token> {
        let mut name = self.name()?;
        while self.at(".") {
            self.take();
            name.text.push('.');
            let next = if matches!(
                self.tokens[self.index].text.as_str(),
                "comptime" | "test" | "closure"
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
    fn at(&self, text: &str) -> bool {
        self.tokens[self.index].text == text
    }

    fn at_angle_close(&self) -> bool {
        self.at(">") || self.at(">>")
    }

    fn expect_angle_close(&mut self) -> Result<Token> {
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
    fn comma(&mut self) -> Result<bool> {
        if self.at(")") || self.at("]") || self.at("}") {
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
            "match" => {
                self.take();
                let value = self.expression(0)?;
                self.expect("{")?;
                let mut arms = Vec::new();
                while !self.at("}") {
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
                    let guard = if self.at("if") {
                        self.take();
                        Some(self.expression(0)?)
                    } else {
                        None
                    };
                    self.expect("=>")?;
                    let body = self.block()?;
                    if self.at(",") {
                        self.take();
                    }
                    arms.push(Arm {
                        name,
                        bindings,
                        guard,
                        body,
                    });
                }
                self.expect("}")?;
                Statement::Match(value, arms)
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
            "closure" | "test" if self.at(".") => Expression {
                token,
                kind: ExpressionKind::Name,
            },
            "closure" => {
                self.expect("[")?;
                let mut captures = Vec::new();
                while !self.at("]") {
                    if !self.at("&") && !self.at("move") {
                        return Err(Diagnostic::new(
                            self.tokens[self.index].offset,
                            "captures require explicit & or move",
                        ));
                    }
                    captures.push(self.expression(0)?);
                    if !self.at(",") {
                        break;
                    }
                    self.take();
                }
                self.expect("]")?;
                let mut function = self.path()?;
                function.text = format!("$closure.{}", function.text);
                Expression {
                    token,
                    kind: ExpressionKind::Call(
                        Box::new(Expression {
                            token: function,
                            kind: ExpressionKind::Name,
                        }),
                        captures,
                    ),
                }
            }
            "dyn" => {
                let owned = self.at("own");
                if owned {
                    self.take();
                }
                let mut interface = self.path()?;
                interface.text = format!(
                    "${}.{}",
                    if owned { "owner_view" } else { "view" },
                    interface.text
                );
                self.expect("(")?;
                let value = self.expression(0)?;
                self.expect(")")?;
                Expression {
                    token,
                    kind: ExpressionKind::Call(
                        Box::new(Expression {
                            token: interface,
                            kind: ExpressionKind::Name,
                        }),
                        vec![value],
                    ),
                }
            }
            "try" => Expression {
                token,
                kind: ExpressionKind::Try(Box::new(self.prefix()?)),
            },
            "move" => Expression {
                token,
                kind: ExpressionKind::Move(Box::new(self.prefix()?)),
            },
            "await" => Expression {
                token,
                kind: ExpressionKind::Await(Box::new(self.prefix()?)),
            },
            "&" => {
                let mutable = self.at("mut");
                if mutable {
                    self.take();
                }
                Expression {
                    token,
                    kind: ExpressionKind::Borrow {
                        inner: Box::new(self.prefix()?),
                        mutable,
                    },
                }
            }
            "*" => Expression {
                token,
                kind: ExpressionKind::Deref(Box::new(self.prefix()?)),
            },
            "new" => {
                let name = self.type_expr()?;
                self.expect("{")?;
                let mut fields = Vec::new();
                while !self.at("}") {
                    let field = self.name()?;
                    self.expect(":")?;
                    fields.push((field, self.expression(0)?));
                    if !self.comma()? {
                        break;
                    }
                }
                let end = self.expect("}")?.end;
                Expression {
                    token: Token { end, ..token },
                    kind: ExpressionKind::Record(name, fields),
                }
            }
            "[" => {
                let mut values = Vec::new();
                while !self.at("]") {
                    values.push(self.expression(0)?);
                    if values.len() == 1 && self.at(";") {
                        break;
                    }
                    if !self.comma()? {
                        break;
                    }
                }
                let kind = if self.at(";") {
                    self.take();
                    ExpressionKind::Repeat(Box::new(values.pop().unwrap()), self.length_token()?)
                } else {
                    ExpressionKind::Array(values)
                };
                let end = self.expect("]")?.end;
                Expression {
                    token: Token { end, ..token },
                    kind,
                }
            }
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
                if self.at(",") {
                    self.take();
                    let mut values = vec![inner];
                    while !self.at(")") {
                        values.push(self.expression(0)?);
                        if !self.comma()? {
                            break;
                        }
                    }
                    inner = Expression {
                        token: self.tokens[self.index].clone(),
                        kind: ExpressionKind::Tuple(values),
                    };
                }
                let close = self.expect(")")?;
                if matches!(inner.kind, ExpressionKind::Void | ExpressionKind::Tuple(_)) {
                    inner.token.end = close.end;
                }
                inner
            }
            "true" | "false" => Expression {
                token,
                kind: ExpressionKind::Literal,
            },
            text if text.starts_with('"') || text.starts_with("b\"") || text.starts_with("b'") => {
                Expression {
                    token,
                    kind: ExpressionKind::Literal,
                }
            }
            text if text.starts_with(|c: char| c.is_ascii_digit()) => Expression {
                token,
                kind: ExpressionKind::Literal,
            },
            text if text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && (!reserved(text) || text == "comptime") =>
            {
                Expression {
                    token,
                    kind: ExpressionKind::Name,
                }
            }
            _ => return Err(Diagnostic::new(token.offset, "expected expression").end(token.end)),
        };
        loop {
            if self.at(".") {
                self.take();
                let next = if self.tokens[self.index]
                    .text
                    .starts_with(|c: char| c.is_ascii_digit())
                    || matches!(
                        self.tokens[self.index].text.as_str(),
                        "comptime" | "test" | "closure"
                    ) {
                    self.take()
                } else {
                    self.name()?
                };
                if matches!(expression.kind, ExpressionKind::Name) {
                    expression.token.text.push('.');
                    expression.token.text.push_str(&next.text);
                    expression.token.end = next.end;
                } else {
                    for part in next.text.split('.') {
                        let field = Token {
                            text: part.into(),
                            ..next.clone()
                        };
                        expression = Expression {
                            token: field.clone(),
                            kind: ExpressionKind::Field(Box::new(expression), field),
                        };
                    }
                }
            } else if self.at(":")
                && self
                    .tokens
                    .get(self.index + 1)
                    .is_some_and(|t| t.text == ":")
            {
                self.take();
                self.take();
                self.expect("<")?;
                let mut arguments = Vec::new();
                loop {
                    arguments.push(if self.at("comptime") {
                        self.take();
                        GenericArgument::Value(self.prefix()?)
                    } else {
                        GenericArgument::Type(self.type_expr()?)
                    });
                    if self.at_angle_close() {
                        self.expect_angle_close()?;
                        break;
                    }
                    self.expect(",")?;
                }
                expression = Expression {
                    token: expression.token.clone(),
                    kind: ExpressionKind::Specialize(Box::new(expression), arguments),
                };
            } else if self.at("[") {
                let mut token = self.take();
                let index = self.expression(0)?;
                token.end = self.expect("]")?.end;
                expression = Expression {
                    token,
                    kind: ExpressionKind::Index(Box::new(expression), Box::new(index)),
                };
            } else if self.at("(") {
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
            } else {
                break;
            }
        }
        Ok(expression)
    }
}

pub(crate) fn is_identifier(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !reserved(text)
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
            | "cpp"
            | "import"
            | "from"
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
            | "closure"
    )
}

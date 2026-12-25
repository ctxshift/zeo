pub use crate::diagnostics::Diagnostic;

pub type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Token {
    pub text: String,
    pub offset: usize,
    pub end: usize,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Function {
    pub asynchronous: bool,
    pub portable: bool,
    pub inline: bool,
    pub boundary: Option<Boundary>,
    pub link_name: Option<String>,
    pub unsafe_call: bool,
    pub name: Token,
    pub visibility: Visibility,
    pub parameters: Vec<(Token, TypeExpr)>,
    pub result: TypeExpr,
    #[serde(default)]
    pub contracts: Vec<ContractClause>,
    pub body: Vec<Statement>,
    pub lifetimes: Vec<Token>,
    pub outlives: Vec<(Token, Token)>,
    pub generics: Vec<GenericParameter>,
    pub signature_only: bool,
    #[serde(default)]
    pub associated_constant: bool,
    pub methods: Vec<Method>,
    pub generator: Option<Expression>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ContractClause {
    pub keyword: Token,
    pub predicate: Expression,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct LawDeclaration {
    pub name: Token,
    pub parameters: Vec<(Token, TypeExpr)>,
    pub requires: Option<ContractClause>,
    pub ensures: ContractClause,
    pub start: usize,
    pub end: usize,
}

#[cfg(feature = "host")]
impl LawDeclaration {
    pub(crate) fn predicate_function(&self, clause: &ContractClause) -> Function {
        Function {
            asynchronous: false,
            portable: false,
            inline: false,
            boundary: None,
            link_name: None,
            unsafe_call: false,
            name: Token {
                text: self.predicate_name(clause),
                ..clause.keyword.clone()
            },
            visibility: Visibility::Private,
            parameters: self.parameters.clone(),
            result: TypeExpr {
                token: Token {
                    text: "bool".into(),
                    ..clause.keyword.clone()
                },
                kind: TypeKind::Name,
            },
            contracts: Vec::new(),
            body: vec![Statement::Return(
                clause.keyword.clone(),
                Some(clause.predicate.clone()),
            )],
            lifetimes: Vec::new(),
            outlives: Vec::new(),
            generics: Vec::new(),
            signature_only: false,
            associated_constant: false,
            methods: Vec::new(),
            generator: None,
        }
    }

    pub(crate) fn predicate_name(&self, clause: &ContractClause) -> String {
        format!("$law_{}_{}", clause.keyword.text, self.name.text)
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct NamedTest {
    pub name: String,
    pub offset: usize,
    pub function: Function,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Method {
    pub interface: Option<usize>,
    pub receiver: crate::check::Type,
    pub name: String,
    pub target: (usize, String),
    pub qualification: String,
    pub binding: Option<String>,
    pub operator: Option<String>,
    pub has_receiver: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum GenericParameter {
    Type(Token, Vec<Token>),
    Value(Token, TypeExpr),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum GenericArgument {
    Type(TypeExpr),
    Value(Expression),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Interface {
    pub name: Token,
    pub visibility: Visibility,
    pub methods: Vec<Function>,
    pub types: Vec<AssociatedType>,
    pub constants: Vec<AssociatedConstant>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AssociatedType {
    pub name: Token,
    pub value: Option<TypeExpr>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AssociatedConstant {
    pub name: Token,
    pub ty: TypeExpr,
    pub value: Option<Expression>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Implementation {
    pub lifetimes: Vec<Token>,
    pub generics: Vec<GenericParameter>,
    pub interface: Option<Token>,
    pub ty: TypeExpr,
    pub methods: Vec<Function>,
    pub types: Vec<AssociatedType>,
    pub constants: Vec<AssociatedConstant>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct TypeExpr {
    pub token: Token,
    pub kind: TypeKind,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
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

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub local: bool,
    pub representation: Option<Representation>,
    pub derives: Vec<Token>,
    pub name: Token,
    pub lifetimes: Vec<Token>,
    pub generics: Vec<GenericParameter>,
    pub visibility: Visibility,
    pub fields: Vec<(Token, TypeExpr, Visibility)>,
    pub tuple: bool,
    pub resource: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Boundary {
    Import,
    Export,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Representation {
    pub transparent: bool,
    pub packed: bool,
    pub alignment: Option<usize>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Enumeration {
    pub derives: Vec<Token>,
    pub name: Token,
    pub lifetimes: Vec<Token>,
    pub generics: Vec<GenericParameter>,
    pub visibility: Visibility,
    pub variants: Vec<(Token, Payload)>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum Payload {
    Unit,
    Tuple(Vec<TypeExpr>),
    Record(Vec<(Token, TypeExpr, Visibility)>),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Arm {
    pub name: Token,
    pub integer: Option<bool>,
    pub bindings: PatternBindings,
    pub guard: Option<Expression>,
    pub body: Vec<Statement>,
    pub tail: Option<Box<Expression>>,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Block {
    pub statements: Vec<Statement>,
    pub tail: Option<Box<Expression>>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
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

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Import {
    pub path: Token,
    pub alias: Token,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CppImport {
    pub alias: Token,
    pub header: Token,
    pub selections: Vec<CppSelection>,
    #[serde(default)]
    pub exception_mappings: Vec<CppExceptionMapping>,
    #[serde(default)]
    pub capture_what: Option<Token>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CppExceptionMapping {
    pub cpp_type: Token,
    pub variant: Token,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CImport {
    pub alias: Token,
    pub header: Token,
    pub selections: Vec<CppSelection>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CppSelection {
    pub name: Token,
    pub alias: Option<Token>,
    pub macro_constant: bool,
    #[serde(default)]
    pub value_struct: bool,
    #[serde(default)]
    pub signature: Option<CppSignature>,
    #[serde(default)]
    pub members: Option<Vec<CppMemberSelection>>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CppMemberSelection {
    pub name: Token,
    pub alias: Option<Token>,
    #[serde(default)]
    pub signature: Option<CppSignature>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CppSignature {
    pub params: Vec<String>,
    pub const_method: bool,
}

impl std::fmt::Display for CppSignature {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "({})", self.params.join(", "))?;
        if self.const_method {
            out.write_str(" const")?;
        }
        Ok(())
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Static {
    pub name: Token,
    pub mutable: bool,
    pub visibility: Visibility,
    pub initializer: String,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Constant {
    pub name: Token,
    pub visibility: Visibility,
    pub ty: TypeExpr,
    pub value: Expression,
    pub(crate) pointer_sentinel: Option<u64>,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Unit {
    // Inspection uses freshly parsed source. Keep this out of the semantic AST cache.
    #[cfg(feature = "host")]
    #[serde(skip)]
    pub(crate) grouped_callee_starts: std::collections::BTreeMap<usize, usize>,
    /// Source extents keyed by declaration name or implementation receiver offset.
    #[cfg(feature = "host")]
    #[serde(skip)]
    pub(crate) declaration_ranges: std::collections::BTreeMap<usize, std::ops::Range<usize>>,
    pub tests: Vec<NamedTest>,
    pub laws: Vec<LawDeclaration>,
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

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct RuntimeImplementation {
    pub interface_file: usize,
    pub interface_name: String,
    pub concrete: crate::check::Type,
    pub associated: Vec<crate::check::Type>,
    pub methods: std::collections::BTreeMap<String, (usize, String)>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Generator {
    pub name: Token,
    pub visibility: Visibility,
    pub expression: Expression,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum Statement {
    Local {
        name: Token,
        mutable: bool,
        ty: Option<TypeExpr>,
        value: Option<Expression>,
    },
    Return(Token, Option<Expression>),
    TailReturn(Token, Expression),
    If {
        comptime: bool,
        condition: Expression,
        yes: Vec<Statement>,
        no: Vec<Statement>,
    },
    While(Option<Token>, Expression, Vec<Statement>),
    For {
        label: Option<Token>,
        var: Token,
        start: Expression,
        end: Expression,
        inclusive: bool,
        body: Vec<Statement>,
    },
    Break(Token, Option<Token>),
    Continue(Token, Option<Token>),
    Block(Vec<Statement>),
    Unsafe(Vec<Statement>),
    Expression(Expression),
    Match {
        dispatch: bool,
        value: Expression,
        arms: Vec<Arm>,
    },
    Defer {
        token: Token,
        error_only: bool,
        body: Vec<Statement>,
    },
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Expression {
    pub token: Token,
    pub kind: ExpressionKind,
}

impl Expression {
    pub fn span(&self) -> std::ops::Range<usize> {
        match &self.kind {
            ExpressionKind::Binary(left, right)
            | ExpressionKind::BoundCompare { left, right, .. }
            | ExpressionKind::Assign(left, right)
            | ExpressionKind::CompoundAssign(left, right) => left.span().start..right.span().end,
            ExpressionKind::Call(callee, _)
            | ExpressionKind::Field(callee, _)
            | ExpressionKind::Index(callee, _) => callee.span().start..self.token.end,
            ExpressionKind::Not(inner)
            | ExpressionKind::Unary(inner)
            | ExpressionKind::Deref(inner)
            | ExpressionKind::Borrow { inner, .. }
            | ExpressionKind::Try(inner)
            | ExpressionKind::Await(inner)
            | ExpressionKind::Move(inner) => self.token.offset..inner.span().end,
            _ => self.token.offset..self.token.end,
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum ExpressionKind {
    Literal,
    Name,
    Type(TypeExpr),
    Void,
    Not(Box<Expression>),
    Unary(Box<Expression>),
    Binary(Box<Expression>, Box<Expression>),
    BoundCompare {
        op: String,
        target: Token,
        left: Box<Expression>,
        right: Box<Expression>,
    },
    Call(Box<Expression>, Vec<Expression>),
    Specialize(Box<Expression>, Vec<GenericArgument>),
    Assign(Box<Expression>, Box<Expression>),
    CompoundAssign(Box<Expression>, Box<Expression>),
    Record(TypeExpr, Vec<(Token, Expression)>),
    TupleRecord(TypeExpr, Vec<Expression>),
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
    If {
        comptime: bool,
        condition: Box<Expression>,
        yes: Block,
        no: Block,
    },
    Match {
        value: Box<Expression>,
        arms: Vec<Arm>,
    },
}

use crate::arithmetic::convert::Number;
use crate::arithmetic::integer::Integer;
use crate::syntax::{self, Diagnostic, Result, Token};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    Bool,
    Integer(Integer),
    Float(crate::arithmetic::float::Format),
    Void,
    Aggregate(crate::aggregate::Key),
}

impl Type {
    pub const I32: Self = Self::Integer(Integer {
        signed: true,
        bits: 32,
        index: false,
    });
    pub(crate) fn parse(token: &Token, pointer_bits: u8) -> Result<Self> {
        match token.text.as_str() {
            "bool" => Ok(Self::Bool),
            "f32" => Ok(Self::Float(crate::arithmetic::float::Format::F32)),
            "f64" => Ok(Self::Float(crate::arithmetic::float::Format::F64)),
            text if Integer::parse(text, pointer_bits).is_some() => {
                Ok(Self::Integer(Integer::parse(text, pointer_bits).unwrap()))
            }
            "void" => Ok(Self::Void),
            _ => Err(
                Diagnostic::new(token.offset, format!("unsupported type '{}'", token.text))
                    .end(token.end),
            ),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Bool => "bool".into(),
            Self::Integer(integer) => integer.name(),
            Self::Float(format) => format.name().into(),
            Self::Void => "void".into(),
            Self::Aggregate(_) => "structured value".into(),
        }
    }
    pub fn is_index(self) -> bool {
        matches!(self, Self::Integer(Integer { index: true, .. }))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Program {
    pub statics: Vec<crate::statics::Static>,
    pub types: crate::aggregate::Types,
    pub functions: Vec<Function>,
    pub main: Option<usize>,
    #[serde(default)]
    pub test_cases: Vec<usize>,
    #[serde(skip)]
    pub dispatch_bindings: HashMap<(usize, usize), DispatchBinding>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DispatchBinding {
    pub method: String,
    pub receiver: bool,
    #[serde(default)]
    pub operator: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Function {
    pub portable: bool,
    #[serde(default)]
    pub inline: bool,
    pub transfer: bool,
    pub task: Option<Type>,
    pub boundary: Option<syntax::Boundary>,
    pub offset: usize,
    pub symbol: String,
    pub file: usize,
    pub private: bool,
    #[serde(default)]
    pub public: bool,
    pub specialization: bool,
    #[serde(default)]
    pub generated: bool,
    pub parameters: Vec<(usize, Type)>,
    pub result: Type,
    #[serde(default)]
    pub contracts: Vec<super::Contract>,
    pub body: Vec<Statement>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReturnMode {
    Ordinary,
    Tail,
    // The source requested a tail call, but the arguments may borrow from the caller's frame.
    TailKeepFrame,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum VerificationBarrier {
    Defer,
    Dispatch,
    TailReturn,
    LoopControl,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Statement {
    Local(usize, Expression),
    Uninitialized(usize, Type),
    Return {
        value: Option<Expression>,
        cleanup: ExitCleanup,
        mode: ReturnMode,
    },
    If(Expression, Vec<Statement>, Vec<Statement>),
    While {
        id: usize,
        targeted: bool,
        condition: Expression,
        body: Vec<Statement>,
    },
    For {
        id: usize,
        targeted: bool,
        var: usize,
        start: Expression,
        end: Expression,
        inclusive: bool,
        body: Vec<Statement>,
    },
    Break(Option<usize>),
    Continue(Option<usize>),
    Block(Vec<Statement>),
    Expression(Expression),
    // Native lowering treats this as a lexical block.
    Unsafe(Vec<Statement>),
    // Source constructs whose native lowering may erase their identity.
    VerificationBarrier(VerificationBarrier, usize),
    Match {
        dispatch: bool,
        #[serde(default)]
        diverges: bool,
        value: Expression,
        arms: Vec<Arm>,
    },
}

impl Statement {
    /// Verification provenance has no effect in the runtime statement stream.
    pub(crate) fn runtime_is_empty(statements: &[Self]) -> bool {
        statements
            .iter()
            .all(|statement| matches!(statement, Self::VerificationBarrier(..)))
    }

    /// Include the first statement that cannot fall through, if one exists.
    pub(crate) fn reachable_prefix(statements: &[Self]) -> &[Self] {
        statements
            .iter()
            .position(Self::exits_sequence)
            .map_or(statements, |index| &statements[..=index])
    }

    /// Return whether a statement in the sequence prevents fallthrough.
    pub(crate) fn sequence_exits(statements: &[Self]) -> bool {
        statements.iter().any(Self::exits_sequence)
    }

    fn exits_sequence(&self) -> bool {
        match self {
            Self::Return { .. } | Self::Break(_) | Self::Continue(_) => true,
            Self::Block(body) | Self::Unsafe(body) => Self::sequence_exits(body),
            Self::If(_, yes, no) => Self::sequence_exits(yes) && Self::sequence_exits(no),
            Self::Expression(value) => value.diverges(),
            Self::Match { diverges, .. } => *diverges,
            _ => false,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ExitCleanup {
    pub normal: Vec<Statement>,
    pub error: Vec<Statement>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ExprBlock {
    pub statements: Vec<Statement>,
    pub tail: Option<Box<Expression>>,
    pub cleanup: Vec<Statement>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Arm {
    pub tag: Option<usize>,
    #[serde(default)]
    pub literal: Option<String>,
    pub bindings: Vec<(usize, usize, Type)>,
    pub guard: Option<Expression>,
    pub body: Vec<Statement>,
    #[serde(default)]
    pub tail: Option<Box<Expression>>,
    #[serde(default)]
    pub cleanup: Vec<Statement>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Expression {
    pub ty: Type,
    pub kind: ExpressionKind,
    /// Zeo byte offset for direct calls and expressions with located runtime checks.
    #[serde(default)]
    pub source_offset: Option<usize>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ArrayIndex {
    pub length: usize,
    pub offset: usize,
}

impl Expression {
    /// Identify expressions that cannot complete normally.
    pub(crate) fn diverges(&self) -> bool {
        match &self.kind {
            ExpressionKind::Discard(value) => value.diverges(),
            ExpressionKind::If { diverges: true, .. }
            | ExpressionKind::Match { diverges: true, .. } => true,
            _ => self.diverging_call_prefix().is_some(),
        }
    }

    /// Operands evaluated before a call is abandoned, through the diverging operand.
    pub(crate) fn diverging_call_prefix(&self) -> Option<impl Iterator<Item = &Self>> {
        let (callee, arguments) = match &self.kind {
            ExpressionKind::Call(_, arguments) => (None, arguments),
            ExpressionKind::CallbackCall { callee, arguments }
            | ExpressionKind::ClosureCall {
                environment: callee,
                arguments,
                ..
            }
            | ExpressionKind::DynamicCall {
                view: callee,
                arguments,
                ..
            } => (Some(callee.as_ref()), arguments),
            _ => return None,
        };
        let operands = callee.into_iter().chain(arguments);
        let last = operands.clone().position(Self::diverges)?;
        Some(operands.take(last + 1))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum ExpressionKind {
    Static(usize),
    Cpu(crate::cpu::Operation, Vec<Expression>, usize),
    Interior(crate::interior::Operation, Vec<Expression>),
    Sync(crate::sync::Operation, Vec<Expression>),
    Net(crate::net::Operation, Vec<Expression>),
    Permission {
        shared: bool,
        ty: Type,
        offset: usize,
        value: Box<Expression>,
    },
    TaskCreate(usize, Vec<Expression>),
    Task(crate::tasks::Operation, Vec<Expression>),
    Cancellation(crate::cancellation::Operation, Vec<Expression>),
    Await(Box<Expression>),
    ScopedTasks(Vec<Expression>),
    Yield,
    Closure(Vec<Expression>),
    ClosureCall {
        function: usize,
        environment: Box<Expression>,
        arguments: Vec<Expression>,
    },
    View {
        data: Box<Expression>,
        methods: Vec<usize>,
    },
    OwnView {
        data: Box<Expression>,
        view: Type,
        methods: Vec<usize>,
        release: usize,
    },
    BorrowView(Box<Expression>),
    ReleaseView(Box<Expression>),
    DynamicCall {
        view: Box<Expression>,
        slot: usize,
        arguments: Vec<Expression>,
    },
    FunctionPointer(usize),
    PointerSentinel(u64),
    CallbackCall {
        callee: Box<Expression>,
        arguments: Vec<Expression>,
    },
    Bool(bool),
    Integer(String),
    Float(u64),
    String(Vec<u8>),
    Comptime(Box<Expression>, usize),
    Void,
    Local(usize),
    Not(Box<Expression>),
    Unary(String, Box<Expression>),
    Binary(String, Box<Expression>, Box<Expression>),
    Call(usize, Vec<Expression>),
    Numeric(String, Vec<Expression>),
    TestExpect(Box<Expression>, String),
    Convert(crate::arithmetic::convert::Mode, Number, Box<Expression>),
    ConvertedLiteral(
        crate::arithmetic::convert::Mode,
        Box<Expression>,
        bool,
        bool,
    ),
    Assign(Box<Expression>, Box<Expression>),
    CompoundAssign(String, Box<Expression>, Box<Expression>),
    Aggregate(Vec<(usize, Expression)>),
    Repeat(Box<Expression>, usize),
    Field(Box<Expression>, usize),
    Index(Box<Expression>, Box<Expression>, ArrayIndex),
    Borrow(Box<Expression>),
    BorrowTemp(Box<Expression>),
    OrderTest(String, Box<Expression>),
    Deref(Box<Expression>),
    Variant(usize, Option<Box<Expression>>),
    Try(Box<Expression>, Type, Vec<Statement>, Option<String>),
    Discard(Box<Expression>),
    Reference(Box<Expression>, #[serde(skip)] usize),
    Memory(crate::memory::Operation, Vec<Expression>),
    HostOs(crate::host_os::Operation, Vec<Expression>),
    SliceIndex(Box<Expression>, Box<Expression>),
    RawPtrIndex(Box<Expression>, Box<Expression>),
    If {
        #[serde(default)]
        comptime: bool,
        // The checker selected the first block at compile time. The second block is synthetic.
        #[serde(default)]
        selected: bool,
        condition: Box<Expression>,
        yes: ExprBlock,
        no: ExprBlock,
        diverges: bool,
    },
    Match {
        value: Box<Expression>,
        arms: Vec<Arm>,
        diverges: bool,
    },
}

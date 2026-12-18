use crate::{
    project::Source,
    syntax::{Arm, Block, Expression, ExpressionKind as E, GenericArgument, Statement as S, Token},
};

pub(super) fn collect(source: &Source, mut call: impl FnMut(&Token, &Expression, &Expression)) {
    let unit = &source.unit;
    let functions = unit
        .functions
        .iter()
        .chain(unit.tests.iter().map(|test| &test.function))
        .chain(
            unit.implementations
                .iter()
                .flat_map(|implementation| &implementation.methods),
        )
        .chain(
            unit.interfaces
                .iter()
                .flat_map(|interface| &interface.methods),
        );
    for function in functions {
        walk(
            function
                .body
                .iter()
                .map(Node::Statement)
                .chain(function.generator.iter().map(Node::Expression)),
            |expression, callee| call(&function.name, expression, callee),
        );
    }
    let values = unit
        .constants
        .iter()
        .map(|constant| (&constant.name, &constant.value))
        .chain(
            unit.schemas
                .iter()
                .chain(&unit.generated_records)
                .map(|generator| (&generator.name, &generator.expression)),
        )
        .chain(
            unit.interfaces
                .iter()
                .flat_map(|interface| &interface.constants)
                .chain(
                    unit.implementations
                        .iter()
                        .flat_map(|implementation| &implementation.constants),
                )
                .filter_map(|constant| Some((&constant.name, constant.value.as_ref()?))),
        );
    for (name, value) in values {
        walk([Node::Expression(value)], |expression, callee| {
            call(name, expression, callee);
        });
    }
}

pub(super) fn callee_name(callee: &Expression, written: &str, grouped: bool) -> String {
    if grouped {
        return written.trim_end().to_owned();
    }
    match &callee.kind {
        E::Name => callee.token.text.clone(),
        E::Specialize(base, _) => callee_name(base, written, false),
        _ => written.trim_end().to_owned(),
    }
}

enum Node<'a> {
    Expression(&'a Expression),
    Statement(&'a S),
    Block(&'a Block),
    Arm(&'a Arm),
}

fn walk<'a>(
    roots: impl IntoIterator<Item = Node<'a>>,
    mut call: impl FnMut(&Expression, &Expression),
) {
    use Node::{Arm, Block, Expression as Expr, Statement as Stmt};

    let mut pending: Vec<_> = roots.into_iter().collect();
    while let Some(node) = pending.pop() {
        match node {
            Expr(expression) => match &expression.kind {
                E::Call(callee, arguments) => {
                    // The parser also represents closure creation and dyn conversion as calls.
                    if expression.token.text == "(" {
                        call(expression, callee);
                    }
                    pending.push(Expr(callee));
                    pending.extend(arguments.iter().map(Expr));
                }
                E::Specialize(callee, arguments) => {
                    pending.push(Expr(callee));
                    pending.extend(arguments.iter().filter_map(|arg| match arg {
                        GenericArgument::Value(value) => Some(Expr(value)),
                        GenericArgument::Type(_) => None,
                    }));
                }
                E::Assign(left, right)
                | E::CompoundAssign(left, right)
                | E::Binary(left, right)
                | E::Index(left, right)
                | E::BoundCompare { left, right, .. } => {
                    pending.extend([Expr(left), Expr(right)]);
                }
                E::Not(value)
                | E::Unary(value)
                | E::Deref(value)
                | E::Try(value)
                | E::Await(value)
                | E::Move(value)
                | E::Field(value, _)
                | E::Repeat(value, _)
                | E::Borrow { inner: value, .. } => pending.push(Expr(value)),
                E::Array(values) | E::Tuple(values) | E::TupleRecord(_, values) => {
                    pending.extend(values.iter().map(Expr));
                }
                E::Record(_, fields) => pending.extend(fields.iter().map(|(_, value)| Expr(value))),
                E::If {
                    condition, yes, no, ..
                } => {
                    pending.extend([Expr(condition), Block(yes), Block(no)]);
                }
                E::Match { value, arms } => {
                    pending.push(Expr(value));
                    pending.extend(arms.iter().map(Arm));
                }
                E::Literal | E::Name | E::Type(_) | E::Void => {}
            },
            Stmt(statement) => match statement {
                S::Local { value, .. } | S::Return(_, value) => {
                    pending.extend(value.iter().map(Expr));
                }
                S::Expression(value) | S::TailReturn(_, value) => pending.push(Expr(value)),
                S::If {
                    condition, yes, no, ..
                } => {
                    pending.push(Expr(condition));
                    pending.extend(yes.iter().chain(no).map(Stmt));
                }
                S::While(_, condition, body) => {
                    pending.push(Expr(condition));
                    pending.extend(body.iter().map(Stmt));
                }
                S::For {
                    start, end, body, ..
                } => {
                    pending.extend([Expr(start), Expr(end)]);
                    pending.extend(body.iter().map(Stmt));
                }
                S::Block(body) | S::Unsafe(body) | S::Defer { body, .. } => {
                    pending.extend(body.iter().map(Stmt));
                }
                S::Match { value, arms, .. } => {
                    pending.push(Expr(value));
                    pending.extend(arms.iter().map(Arm));
                }
                S::Break(..) | S::Continue(..) => {}
            },
            Block(block) => {
                pending.extend(block.statements.iter().map(Stmt));
                pending.extend(block.tail.as_deref().map(Expr));
            }
            Arm(arm) => {
                pending.extend(arm.body.iter().map(Stmt));
                pending.extend(arm.guard.iter().map(Expr));
                pending.extend(arm.tail.as_deref().map(Expr));
            }
        }
    }
}

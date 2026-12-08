use crate::syntax::{
    Arm, Expression, ExpressionKind as E, GenericArgument, PatternBindings, Statement as S, Token,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn local_value_offsets<'a>(
    source: &'a super::Source,
    module_statics: &'a BTreeSet<String>,
) -> BTreeSet<usize> {
    let unit = &source.unit;
    let mut paths = LocalValuePaths {
        imports: &source.imports,
        static_roots: module_statics
            .iter()
            .chain(unit.statics.iter().map(|s| &s.name.text))
            .map(String::as_str)
            .filter(|name| source.imports.contains_key(*name))
            .collect(),
        bindings: Vec::new(),
        offsets: BTreeSet::new(),
    };
    for function in unit
        .functions
        .iter()
        .chain(unit.tests.iter().map(|test| &test.function))
        .chain(unit.implementations.iter().flat_map(|item| &item.methods))
        .chain(unit.interfaces.iter().flat_map(|item| &item.methods))
    {
        for (parameter, _) in &function.parameters {
            paths.bind(parameter);
        }
        paths.block(&function.body, None);
        if let Some(generator) = &function.generator {
            paths.expression(generator);
        }
        paths.bindings.clear();
    }
    for value in unit
        .constants
        .iter()
        .map(|c| &c.value)
        .chain(
            unit.schemas
                .iter()
                .chain(&unit.generated_records)
                .map(|g| &g.expression),
        )
        .chain(
            unit.implementations
                .iter()
                .flat_map(|i| &i.constants)
                .chain(unit.interfaces.iter().flat_map(|i| &i.constants))
                .filter_map(|c| c.value.as_ref()),
        )
    {
        paths.expression(value);
    }
    paths.offsets
}

struct LocalValuePaths<'a> {
    imports: &'a BTreeMap<String, String>,
    static_roots: BTreeSet<&'a str>,
    bindings: Vec<&'a str>,
    offsets: BTreeSet<usize>,
}

impl<'a> LocalValuePaths<'a> {
    fn has_value_root(&self, root: &str) -> bool {
        self.bindings.contains(&root) || self.static_roots.contains(root)
    }

    fn bind(&mut self, name: &'a Token) {
        if self.imports.contains_key(&name.text) {
            self.bindings.push(&name.text);
        }
    }

    fn block(&mut self, statements: &'a [S], tail: Option<&'a Expression>) {
        let outer = self.bindings.len();
        for statement in statements {
            self.statement(statement);
        }
        if let Some(tail) = tail {
            self.expression(tail);
        }
        self.bindings.truncate(outer);
    }

    fn statement(&mut self, statement: &'a S) {
        match statement {
            S::Local { name, value, .. } => {
                if let Some(value) = value {
                    self.expression(value);
                }
                self.bind(name);
            }
            S::Expression(value) | S::TailReturn(_, value) | S::Return(_, Some(value)) => {
                self.expression(value);
            }
            S::If {
                condition, yes, no, ..
            } => {
                self.expression(condition);
                self.block(yes, None);
                self.block(no, None);
            }
            S::While(_, condition, body) => {
                self.expression(condition);
                self.block(body, None);
            }
            S::For {
                var,
                start,
                end,
                body,
                ..
            } => {
                self.expression(start);
                self.expression(end);
                let outer = self.bindings.len();
                self.bind(var);
                self.block(body, None);
                self.bindings.truncate(outer);
            }
            S::Block(body) | S::Unsafe(body) | S::Defer { body, .. } => self.block(body, None),
            S::Match { value, arms, .. } => {
                self.expression(value);
                self.arms(arms);
            }
            S::Return(_, None) | S::Break(..) | S::Continue(..) => {}
        }
    }

    fn arms(&mut self, arms: &'a [Arm]) {
        for arm in arms {
            let outer = self.bindings.len();
            match &arm.bindings {
                PatternBindings::Unit => {}
                PatternBindings::Tuple(names) => {
                    for name in names {
                        self.bind(name);
                    }
                }
                PatternBindings::Record(fields) => {
                    for (_, name) in fields {
                        self.bind(name);
                    }
                }
            }
            if let Some(guard) = &arm.guard {
                self.expression(guard);
            }
            self.block(&arm.body, arm.tail.as_deref());
            self.bindings.truncate(outer);
        }
    }

    fn value_path(&mut self, token: &Token) {
        if let Some((root, _)) = token.text.split_once('.')
            && self.has_value_root(root)
        {
            self.offsets.insert(token.offset);
        }
    }

    fn expression(&mut self, expression: &'a Expression) {
        match &expression.kind {
            E::Name => self.value_path(&expression.token),
            E::Call(callee, arguments) => {
                self.expression(callee);
                let type_operand = crate::intrinsics::first_argument_is_type(
                    callee,
                    arguments.len(),
                    self.imports,
                    |root| self.has_value_root(root),
                );
                for (index, operand) in arguments.iter().enumerate() {
                    if index == 0
                        && type_operand
                        && matches!(operand.kind, E::Name | E::Specialize(..))
                    {
                        continue;
                    }
                    self.expression(operand);
                }
            }
            E::Specialize(_, arguments) => {
                for arg in arguments {
                    if let GenericArgument::Value(value) = arg {
                        self.expression(value);
                    }
                }
            }
            E::Record(_, fields) => {
                for (_, value) in fields {
                    self.expression(value);
                }
            }
            E::TupleRecord(_, values) | E::Tuple(values) | E::Array(values) => {
                for value in values {
                    self.expression(value);
                }
            }
            E::Repeat(inner, count) => {
                self.expression(inner);
                self.value_path(count);
            }
            E::Not(inner)
            | E::Unary(inner)
            | E::Field(inner, _)
            | E::Borrow { inner, .. }
            | E::Deref(inner)
            | E::Try(inner)
            | E::Await(inner)
            | E::Move(inner) => self.expression(inner),
            E::Binary(left, right)
            | E::BoundCompare { left, right, .. }
            | E::Assign(left, right)
            | E::CompoundAssign(left, right)
            | E::Index(left, right) => {
                self.expression(left);
                self.expression(right);
            }
            E::If {
                condition, yes, no, ..
            } => {
                self.expression(condition);
                self.block(&yes.statements, yes.tail.as_deref());
                self.block(&no.statements, no.tail.as_deref());
            }
            E::Match { value, arms } => {
                self.expression(value);
                self.arms(arms);
            }
            E::Type(_) | E::Literal | E::Void => {}
        }
    }
}

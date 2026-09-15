use crate::arithmetic::convert::{Mode, Number, Rounding};
use crate::arithmetic::integer::Integer;
use crate::project::{Project, symbol};
use crate::syntax::Visibility;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::syntax::{self, Diagnostic, ExpressionKind as E, Result, Statement as S, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    Bool,
    Integer(Integer),
    Checked(Number),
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
    pub(crate) fn parse(token: &Token) -> Result<Self> {
        match token.text.as_str() {
            "bool" => Ok(Self::Bool),
            "f32" => Ok(Self::Float(crate::arithmetic::float::Format::F32)),
            "f64" => Ok(Self::Float(crate::arithmetic::float::Format::F64)),
            text if Integer::parse(text).is_some() => {
                Ok(Self::Integer(Integer::parse(text).unwrap()))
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
            Self::Checked(integer) => format!("checked {}", integer.name()),
            Self::Float(format) => format.name().into(),
            Self::Void => "void".into(),
            Self::Aggregate(_) => "structured value".into(),
        }
    }
    pub fn is_index(self) -> bool {
        matches!(
            self,
            Self::Integer(Integer { index: true, .. })
                | Self::Checked(Number::Integer(Integer { index: true, .. }))
        )
    }
}

#[derive(Serialize, Deserialize)]
pub struct Program {
    pub types: crate::aggregate::Types,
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
    Uninitialized(usize, Type),
    Return(Option<Expression>),
    If(Expression, Vec<Statement>, Vec<Statement>),
    While(Expression, Vec<Statement>),
    Break,
    Continue,
    Block(Vec<Statement>),
    Expression(Expression),
    Match(Expression, Vec<Arm>),
}

#[derive(Serialize, Deserialize)]
pub struct Arm {
    pub tag: Option<usize>,
    pub bindings: Vec<(usize, usize, Type)>,
    pub guard: Option<Expression>,
    pub body: Vec<Statement>,
}

#[derive(Serialize, Deserialize)]
pub struct Expression {
    pub ty: Type,
    pub kind: ExpressionKind,
}

#[derive(Serialize, Deserialize)]
pub enum ExpressionKind {
    Bool(bool),
    Integer(String),
    Float(u64),
    Void,
    Local(usize),
    Not(Box<Expression>),
    Unary(String, Box<Expression>),
    Binary(String, Box<Expression>, Box<Expression>),
    Call(usize, Vec<Expression>),
    Numeric(String, Vec<Expression>),
    Convert(crate::arithmetic::convert::Mode, Number, Box<Expression>),
    ConvertedLiteral(crate::arithmetic::convert::Mode, Box<Expression>, bool),
    Assign(Box<Expression>, Box<Expression>),
    Aggregate(Vec<(usize, Expression)>),
    Repeat(Box<Expression>, usize),
    Field(Box<Expression>, usize),
    Index(Box<Expression>, Box<Expression>, usize),
    Borrow(Box<Expression>),
    Deref(Box<Expression>),
    Variant(usize, Option<Box<Expression>>),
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

struct Place {
    expression: Expression,
    binding: Binding,
    /// Static projections before the first dynamic index. A dynamic read needs
    /// this entire ancestor initialized; a dynamic write proves no new field.
    path: Vec<usize>,
    dynamic: bool,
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
    numeric_builtins: bool,
    types: &'a mut crate::aggregate::Types,
    file: usize,
    initialized: crate::initialization::State,
    borrowed: HashMap<usize, usize>,
    loop_locals: Vec<usize>,
}

pub fn check(project: &Project) -> std::result::Result<Program, crate::diagnostics::Failure> {
    let mut types = crate::aggregate::Types::default();
    for (file, source) in project.sources.iter().enumerate() {
        for name in source
            .unit
            .records
            .iter()
            .map(|r| &r.name)
            .chain(source.unit.enumerations.iter().map(|e| &e.name))
        {
            if Type::parse(name).is_ok() {
                return Err(source.diagnostic(
                    Diagnostic::new(name.offset, "cannot redeclare a built-in type").end(name.end),
                ));
            }
        }
        for record in &source.unit.records {
            types
                .named(project, file, &record.name)
                .map_err(|e| source.diagnostic(e))?;
        }
        for enumeration in &source.unit.enumerations {
            types
                .named(project, file, &enumeration.name)
                .map_err(|e| source.diagnostic(e))?;
        }
    }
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
                let ty = types.resolve(project, file, token)?;
                if types.is_reference(ty) { return Err(Diagnostic::new(token.token.offset, "reference signatures require the lifetime-checking slice")); }
                if ty == Type::Void {
                    return Err(Diagnostic::new(
                        token.token.offset,
                        "void parameters are not supported",
                    ));
                }
                parameters.push(ty);
            }
            Ok(Signature {
                id,
                parameters,
                result: {
                    let ty = types.resolve(project, file, &function.result)?;
                    if types.is_reference(ty) { return Err(Diagnostic::new(function.result.token.offset, "reference signatures require the lifetime-checking slice")); }
                    ty
                },
                file,
                offset: function.name.offset,
                parameter_offsets: function.parameters.iter().map(|(_, ty)| ty.token.offset).collect(),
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
                types: &mut types,
                file,
                initialized: Default::default(),
                borrowed: HashMap::new(),
                loop_locals: Vec::new(),
                project,
                signatures: &visible,
                forbidden: &forbidden,
                scopes: vec![HashMap::new()],
                next_local: 0,
                result: signature.result,
                result_offset: function.result.token.offset,
                loops: 0,
                numeric_builtins: !source
                    .unit
                    .imports
                    .iter()
                    .any(|import| import.alias.text == "num"),
            };
            let mut parameters = Vec::new();
            for ((name, token), &ty) in function.parameters.iter().zip(&signature.parameters) {
                let id = checker.bind(name, ty, false, token.token.offset)?;
                checker.initialized.initialize(id, &[], ty, checker.types);
                parameters.push((id, ty));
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
        types,
        functions: checked,
        main,
    })
}

impl Checker<'_> {
    fn require(&self, actual: Type, expected: Type, span: std::ops::Range<usize>) -> Result<()> {
        if actual == expected {
            Ok(())
        } else {
            Err(Diagnostic::new(
                span.start,
                format!(
                    "expected {}, found {}",
                    self.types.name(expected),
                    self.types.name(actual)
                ),
            )
            .end(span.end)
            .code("E0301"))
        }
    }

    fn pattern_bindings(
        &mut self,
        arm: &syntax::Arm,
        payload: Option<Type>,
    ) -> Result<Vec<(usize, usize, Type)>> {
        use crate::aggregate::Shape;
        use syntax::PatternBindings;
        let invalid = || {
            Diagnostic::new(
                arm.name.offset,
                "pattern bindings do not match the variant payload",
            )
        };
        let fields = match (&arm.bindings, payload) {
            (PatternBindings::Unit, None) => return Ok(Vec::new()),
            (PatternBindings::Tuple(names), Some(Type::Aggregate(key))) => {
                let Shape::Tuple(types) = self.types.get(key) else {
                    return Err(invalid());
                };
                if names.len() != types.len() {
                    return Err(invalid());
                }
                names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| (name, i, types[i]))
                    .collect::<Vec<_>>()
            }
            (PatternBindings::Record(names), Some(ty @ Type::Aggregate(key))) => {
                if !matches!(self.types.get(key), Shape::Record { .. }) {
                    return Err(invalid());
                }
                let mut fields = Vec::new();
                for (field, name) in names {
                    let (index, ty) = self.types.field(self.project, self.file, ty, field)?;
                    if fields.iter().any(|(_, i, _)| *i == index) {
                        return Err(Diagnostic::new(field.offset, "duplicate pattern field"));
                    }
                    fields.push((name, index, ty));
                }
                fields
            }
            _ => return Err(invalid()),
        };
        let mut bindings = Vec::new();
        for (name, field, ty) in fields {
            if name.text == "_" {
                continue;
            }
            let id = self.bind(name, ty, false, name.offset)?;
            self.initialized.initialize(id, &[], ty, self.types);
            bindings.push((id, field, ty));
        }
        Ok(bindings)
    }

    fn record_value(
        &mut self,
        ty: Type,
        fields: &[(Token, syntax::Expression)],
        token: &Token,
    ) -> Result<Expression> {
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                token.offset,
                "record construction requires a record type",
            ));
        };
        let crate::aggregate::Shape::Record {
            fields: declared, ..
        } = self.types.get(key)
        else {
            return Err(Diagnostic::new(
                token.offset,
                "record construction requires a record type",
            ));
        };
        let count = declared.len();
        let mut values = Vec::new();
        for (name, value) in fields {
            let (index, expected) = self.types.field(self.project, self.file, ty, name)?;
            if values.iter().any(|(i, _)| *i == index) {
                return Err(Diagnostic::new(name.offset, "duplicate field initializer"));
            }
            let checked = self.expression_with(value, Some(expected))?;
            self.require(checked.ty, expected, value.span())?;
            values.push((index, checked));
        }
        if values.len() != count {
            return Err(Diagnostic::new(
                token.offset,
                "record construction must initialize every field",
            ));
        }
        Ok(Expression {
            ty,
            kind: ExpressionKind::Aggregate(values),
        })
    }

    fn variant_call(
        &mut self,
        name: &Token,
        args: &[syntax::Expression],
        expected: Option<Type>,
    ) -> Result<Option<Expression>> {
        let inferred = if name.text == "Option.Some"
            && expected.is_none()
            && args.len() == 1
            && crate::aggregate::Types::builtin_option(self.project, self.file)
        {
            let value = self.expression(&args[0])?;
            let ty = self.types.optional(value.ty, name)?;
            Some((ty, value))
        } else {
            None
        };
        let Some((ty, tag, variant)) = self.types.variant(
            self.project,
            self.file,
            name,
            expected.or(inferred.as_ref().map(|(ty, _)| *ty)),
        )?
        else {
            return Ok(None);
        };
        let payload = if let Some(payload) = variant.payload {
            let Type::Aggregate(key) = payload else {
                unreachable!()
            };
            let crate::aggregate::Shape::Tuple(types) = self.types.get(key) else {
                return Err(Diagnostic::new(
                    name.offset,
                    "named variant payload requires new Type.Variant { fields }",
                ));
            };
            let types = types.clone();
            if args.len() != types.len() {
                return Err(Diagnostic::new(
                    name.offset,
                    "wrong number of variant payload arguments",
                ));
            }
            let mut values = Vec::new();
            if let Some((_, value)) = inferred {
                values.push((0, value));
            } else {
                for (index, (value, ty)) in args.iter().zip(types).enumerate() {
                    let checked = self.expression_with(value, Some(ty))?;
                    self.require(checked.ty, ty, value.span())?;
                    values.push((index, checked));
                }
            }
            Some(Box::new(Expression {
                ty: payload,
                kind: ExpressionKind::Aggregate(values),
            }))
        } else {
            if !args.is_empty() {
                return Err(Diagnostic::new(
                    name.offset,
                    "unit variant does not take payload arguments",
                ));
            }
            None
        };
        Ok(Some(Expression {
            ty,
            kind: ExpressionKind::Variant(tag, payload),
        }))
    }

    fn reference_origin(&self, value: &Expression) -> Option<usize> {
        match &value.kind {
            ExpressionKind::Local(id) => self.borrowed.get(id).copied(),
            ExpressionKind::Borrow(place) => Self::root(place),
            _ => None,
        }
    }

    fn root(value: &Expression) -> Option<usize> {
        match &value.kind {
            ExpressionKind::Local(id) => Some(*id),
            ExpressionKind::Field(base, _) | ExpressionKind::Index(base, _, _) => Self::root(base),
            _ => None,
        }
    }

    fn is_place(value: &syntax::Expression) -> bool {
        match &value.kind {
            E::Name => true,
            E::Field(base, _) | E::Index(base, _) => Self::is_place(base),
            _ => false,
        }
    }

    fn place(&mut self, value: &syntax::Expression) -> Result<Place> {
        match &value.kind {
            E::Name => {
                let mut names = value.token.text.split('.');
                let name = Token {
                    text: names.next().unwrap().into(),
                    ..value.token.clone()
                };
                let binding = self.lookup(&name).ok_or_else(|| {
                    self.unknown(
                        &name,
                        "binding",
                        self.scopes
                            .iter()
                            .flat_map(|scope| scope.keys().map(String::as_str)),
                    )
                })?;
                let mut place = Expression {
                    ty: binding.ty,
                    kind: ExpressionKind::Local(binding.id),
                };
                let mut path = Vec::new();
                for name in names {
                    let token = Token {
                        text: name.into(),
                        ..value.token.clone()
                    };
                    let (index, ty) =
                        self.types
                            .field(self.project, self.file, place.ty, &token)?;
                    path.push(index);
                    place = Expression {
                        ty,
                        kind: ExpressionKind::Field(Box::new(place), index),
                    };
                }
                Ok(Place {
                    expression: place,
                    binding,
                    path,
                    dynamic: false,
                })
            }
            E::Field(base, token) => {
                let Place {
                    expression: base,
                    binding,
                    mut path,
                    dynamic,
                } = self.place(base)?;
                let (index, ty) = self.types.field(self.project, self.file, base.ty, token)?;
                if !dynamic {
                    path.push(index);
                }
                Ok(Place {
                    expression: Expression {
                        ty,
                        kind: ExpressionKind::Field(Box::new(base), index),
                    },
                    binding,
                    path,
                    dynamic,
                })
            }
            E::Index(base, index) => {
                let Place {
                    expression: base,
                    binding,
                    mut path,
                    dynamic,
                } = self.place(base)?;
                let (ty, length) = self.array_element(base.ty, &value.token)?;
                let index = self.index(index, length)?;
                let constant = if let ExpressionKind::Integer(text) = &index.kind {
                    text.parse::<usize>().ok()
                } else {
                    None
                };
                if !dynamic && let Some(index) = constant {
                    path.push(index);
                }
                Ok(Place {
                    expression: Expression {
                        ty,
                        kind: ExpressionKind::Index(Box::new(base), Box::new(index), length),
                    },
                    binding,
                    path,
                    dynamic: dynamic || constant.is_none(),
                })
            }
            _ => Err(Diagnostic::new(
                value.token.offset,
                "assignment or borrow requires a local place",
            )),
        }
    }

    fn read_place(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let Place {
            expression: place,
            binding,
            path,
            ..
        } = self.place(value)?;
        if !self.initialized.contains(binding.id, &path) {
            return Err(Diagnostic::new(
                value.token.offset,
                "read or borrow of an uninitialized value or field",
            )
            .end(value.token.end)
            .local(binding.offset, "storage declared here"));
        }
        Ok(place)
    }

    fn array_element(&self, ty: Type, token: &Token) -> Result<(Type, usize)> {
        if let Type::Aggregate(key) = ty
            && let crate::aggregate::Shape::Array { element, length } = self.types.get(key)
        {
            return Ok((*element, *length));
        }
        Err(Diagnostic::new(token.offset, "indexing requires an array"))
    }

    fn index(&mut self, value: &syntax::Expression, length: usize) -> Result<Expression> {
        let checked = self.expression_with(
            value,
            Some(Type::Integer(Integer {
                signed: false,
                bits: usize::BITS as u8,
                index: true,
            })),
        )?;
        if !matches!(checked.ty, Type::Integer(_)) {
            return Err(Diagnostic::new(
                value.token.offset,
                "array index must be an integer",
            ));
        }
        if let ExpressionKind::Integer(text) = &checked.kind
            && text.parse::<usize>().ok().is_none_or(|i| i >= length)
        {
            return Err(
                Diagnostic::new(value.token.offset, "array index is out of bounds")
                    .end(value.token.end),
            );
        }
        Ok(checked)
    }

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
        for binding in self.scopes.pop().unwrap().values() {
            self.borrowed.remove(&binding.id);
        }
        result
    }

    fn statements(&mut self, statements: &[syntax::Statement]) -> Result<(Vec<Statement>, bool)> {
        let mut checked = Vec::new();
        let mut returns = false;
        let mut exit_state = None;
        for statement in statements {
            let mut exits = false;
            checked.push(match statement {
                S::Local {
                    name,
                    mutable,
                    ty,
                    value,
                } => {
                    let expected = ty.as_ref().map(|t| self.types.resolve(self.project, self.file, t)).transpose()?;
                    let Some(value) = value else {
                        let expected = expected.ok_or_else(|| Diagnostic::new(name.offset, "uninitialized local requires an explicit type"))?;
                        self.types.value_type(expected, name)?;
                        let id = self.bind(name, expected, *mutable, ty.as_ref().unwrap().token.offset)?;
                        checked.push(Statement::Uninitialized(id, expected));
                        continue;
                    };
                    let value_span = value.span();
                    let value = self.expression_with(value, expected)?;
                    if value.ty == Type::Void {
                        return Err(Diagnostic::new(
                            name.offset,
                            "void bindings are not supported",
                        ));
                    }
                    if let Some(token) = ty {
                        self.require(value.ty, expected.unwrap(), value_span)
                            .map_err(|e| e.local(token.token.offset, "binding type declared here"))?;
                    }
                    let id = self.bind(
                            name,
                            value.ty,
                            *mutable,
                            ty.as_ref().map_or(name.offset, |token| token.token.offset),
                        )?;
                    if self.types.is_reference(value.ty) {
                        if *mutable { return Err(Diagnostic::new(name.offset, "local shared references must use const until general lifetime checking is available")); }
                        let root = self.reference_origin(&value).expect("local borrow origin");
                        self.borrowed.insert(id, root);
                    }
                    self.initialized.initialize(id, &[], value.ty, self.types);
                    Statement::Local(id, value)
                }
                S::Return(token, value) => {
                    let value_span = value
                        .as_ref()
                        .map_or(token.offset..token.end, |value| value.span());
                    let value = value
                        .as_ref()
                        .map(|value| self.expression_with(value, Some(self.result)))
                        .transpose()?;
                    self.require(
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
                    let before = self.initialized.clone();
                    let (yes, yes_returns) = self.block(yes)?;
                    let after_yes = self.initialized.clone();
                    self.initialized = before;
                    let (no, no_returns) = self.block(no)?;
                    self.initialized = match (yes_returns, no_returns) {
                        (true, false) => self.initialized.clone(),
                        (false, true) => after_yes,
                        _ => after_yes.merge(&self.initialized),
                    };
                    exits = yes_returns && no_returns;
                    Statement::If(condition, yes, no)
                }
                S::While(condition, body) => {
                    let condition = self.condition(condition)?;
                    let before = self.initialized.clone();
                    self.loops += 1;
                    self.loop_locals.push(self.next_local);
                    let (body, _) = self.block(body)?;
                    self.loop_locals.pop();
                    self.initialized = before.merge(&self.initialized);
                    self.loops -= 1;
                    Statement::While(condition, body)
                }
                S::Break(token) | S::Continue(token) => {
                    if self.loops == 0 {
                        return Err(Diagnostic::new(token.offset, "loop control outside a loop"));
                    }
                    exits = true;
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
                S::Match(value, arms) => {
                    let checked = self.expression(value)?;
                    let variants = self.types.variants(checked.ty, &value.token)?.len();
                    let before = self.initialized.clone();
                    let mut after: Option<crate::initialization::State> = None;
                    let mut covered = vec![false; variants];
                    let mut result = Vec::new();
                    for arm in arms {
                        self.initialized = before.clone();
                        self.scopes.push(HashMap::new());
                        let (tag, payload) = if arm.name.text == "_" { (None, None) }
                        else {
                            let (ty, tag, variant) = self.types.variant(self.project, self.file, &arm.name, Some(checked.ty))?
                                .ok_or_else(|| Diagnostic::new(arm.name.offset, "expected a variant of the matched type"))?;
                            self.require(ty, checked.ty, arm.name.offset..arm.name.end)?;
                            (Some(tag), variant.payload)
                        };
                        if tag.is_some_and(|tag| covered[tag]) || covered.iter().all(|c| *c) { return Err(Diagnostic::new(arm.name.offset, "unreachable match arm")); }
                        let bindings = self.pattern_bindings(arm, payload)?;
                        let guard = arm.guard.as_ref().map(|g| self.condition(g)).transpose()?;
                        let (body, exits) = self.statements(&arm.body)?;
                        for binding in self.scopes.pop().unwrap().values() { self.borrowed.remove(&binding.id); }
                        if !exits { after = Some(after.map_or_else(|| self.initialized.clone(), |state| state.merge(&self.initialized))); }
                        if guard.is_none() {
                            if let Some(tag) = tag { covered[tag] = true; } else { covered.fill(true); }
                        }
                        result.push(Arm { tag, bindings, guard, body });
                    }
                    if covered.iter().any(|c| !c) { return Err(Diagnostic::new(value.token.offset, "non-exhaustive match: cover every variant or add an unguarded fallback").end(value.token.end)); }
                    exits = after.is_none();
                    self.initialized = after.unwrap_or(before);
                    Statement::Match(checked, result)
                }
                S::Expression(value) => Statement::Expression(self.expression(value)?),
            });
            if exits && !returns {
                exit_state = Some(self.initialized.clone());
            }
            returns |= exits;
        }
        // Unreachable syntax is still checked, but cannot establish facts on a
        // reachable exit (in particular, after break or continue).
        if let Some(state) = exit_state {
            self.initialized = state;
        }
        Ok((checked, returns))
    }

    fn condition(&mut self, value: &syntax::Expression) -> Result<Expression> {
        let checked = self.expression(value)?;
        self.require(checked.ty, Type::Bool, value.span())?;
        Ok(checked)
    }

    fn expression(&mut self, value: &syntax::Expression) -> Result<Expression> {
        self.expression_with(value, None)
    }

    fn hint(&self, value: &syntax::Expression) -> Option<Type> {
        match &value.kind {
            E::Name => {
                let mut names = value.token.text.split('.');
                let root = Token {
                    text: names.next()?.into(),
                    ..value.token.clone()
                };
                let mut ty = self.lookup(&root)?.ty;
                for name in names {
                    ty = self
                        .types
                        .field(
                            self.project,
                            self.file,
                            ty,
                            &Token {
                                text: name.into(),
                                ..value.token.clone()
                            },
                        )
                        .ok()?
                        .1;
                }
                Some(ty)
            }
            E::Field(base, token) => self
                .types
                .field(self.project, self.file, self.hint(base)?, token)
                .ok()
                .map(|(_, ty)| ty),
            E::Index(base, _) => self
                .array_element(self.hint(base)?, &value.token)
                .ok()
                .map(|(ty, _)| ty),
            E::Deref(inner) => {
                let Type::Aggregate(key) = self.hint(inner)? else {
                    return None;
                };
                if let crate::aggregate::Shape::Reference(ty) = self.types.get(key) {
                    Some(*ty)
                } else {
                    None
                }
            }
            E::Call(callee, args) => self
                .signatures
                .get(&callee.token.text)
                .map(|signature| signature.result)
                .or_else(|| {
                    if self.numeric_builtins && callee.token.text.starts_with("num.") {
                        let name = &callee.token.text[4..];
                        if let Some(mode) = Mode::parse(name) {
                            let target =
                                Number::from_type(Type::parse(&args.first()?.token).ok()?)?;
                            return Some(if mode.checked() {
                                Type::Checked(target)
                            } else {
                                target.ty()
                            });
                        }
                        if matches!(name, "is_ok" | "is_nan" | "is_inf" | "signbit") {
                            return Some(Type::Bool);
                        }
                        let ty = if name.ends_with("_shl") || name.ends_with("_shr") {
                            args.first().and_then(|arg| self.hint(arg))
                        } else {
                            args.iter().find_map(|arg| self.hint(arg))
                        }?;
                        match (name, ty) {
                            ("value_or", Type::Checked(number)) => Some(number.ty()),
                            (name, Type::Integer(integer)) if name.starts_with("checked_") => {
                                Some(Type::Checked(Number::Integer(integer)))
                            }
                            (_, ty) => Some(ty),
                        }
                    } else {
                        None
                    }
                }),
            E::Binary(left, right) => self.hint(left).or_else(|| {
                if matches!(value.token.text.as_str(), "<<" | ">>") {
                    None
                } else {
                    self.hint(right)
                }
            }),
            E::Unary(inner) => self.hint(inner),
            _ => None,
        }
    }

    fn expression_with(
        &mut self,
        value: &syntax::Expression,
        expected: Option<Type>,
    ) -> Result<Expression> {
        let offset = value.token.offset;
        if matches!(value.kind, E::Name)
            && self
                .lookup(&Token {
                    text: value.token.text.split('.').next().unwrap().into(),
                    ..value.token.clone()
                })
                .is_none()
            && let Some((ty, tag, variant)) =
                self.types
                    .variant(self.project, self.file, &value.token, expected)?
        {
            if variant.payload.is_some() {
                return Err(Diagnostic::new(
                    offset,
                    "variant requires payload construction",
                ));
            }
            return Ok(Expression {
                ty,
                kind: ExpressionKind::Variant(tag, None),
            });
        }
        if Self::is_place(value) {
            return self.read_place(value);
        }
        let (ty, kind) = match &value.kind {
            E::Record(name, fields) => {
                if let Some((ty, tag, variant)) =
                    self.types
                        .variant(self.project, self.file, name, expected)?
                {
                    let payload = variant.payload.ok_or_else(|| {
                        Diagnostic::new(offset, "unit variant has no named payload")
                    })?;
                    let payload = self.record_value(payload, fields, &value.token)?;
                    return Ok(Expression {
                        ty,
                        kind: ExpressionKind::Variant(tag, Some(Box::new(payload))),
                    });
                }
                let ty = self.types.named(self.project, self.file, name)?;
                return self.record_value(ty, fields, &value.token);
            }
            E::Tuple(values) | E::Array(values) => {
                let tuple = matches!(value.kind, E::Tuple(_));
                let mut checked = Vec::new();
                for (index, value) in values.iter().enumerate() {
                    let context = expected
                        .and_then(|ty| {
                            let Type::Aggregate(key) = ty else {
                                return None;
                            };
                            match self.types.get(key) {
                                crate::aggregate::Shape::Tuple(elements) if tuple => {
                                    elements.get(index).copied()
                                }
                                crate::aggregate::Shape::Array { element, .. } if !tuple => {
                                    Some(*element)
                                }
                                _ => None,
                            }
                        })
                        .or_else(|| {
                            if tuple {
                                None
                            } else {
                                checked.first().map(|(_, v): &(usize, Expression)| v.ty)
                            }
                        });
                    let item = self.expression_with(value, context)?;
                    if let Some(context) = context {
                        self.require(item.ty, context, value.span())?;
                    }
                    checked.push((index, item));
                }
                let ty = if tuple {
                    self.types
                        .tuple(checked.iter().map(|(_, v)| v.ty).collect(), &value.token)?
                } else {
                    let element = checked
                        .first()
                        .map(|(_, v)| v.ty)
                        .or_else(|| {
                            expected.and_then(|ty| {
                                self.array_element(ty, &value.token).ok().map(|(ty, _)| ty)
                            })
                        })
                        .ok_or_else(|| {
                            Diagnostic::new(
                                offset,
                                "empty array requires a contextual element type",
                            )
                        })?;
                    self.types.array(element, checked.len(), &value.token)?
                };
                (ty, ExpressionKind::Aggregate(checked))
            }
            E::Repeat(inner, count) => {
                let length = crate::aggregate::length(count)?;
                let context = expected
                    .and_then(|ty| self.array_element(ty, &value.token).ok().map(|(ty, _)| ty));
                let inner = self.expression_with(inner, context)?;
                let ty = self.types.array(inner.ty, length, &value.token)?;
                (ty, ExpressionKind::Repeat(Box::new(inner), length))
            }
            E::Field(base, token) => {
                let base = self.expression(base)?;
                let (index, ty) = self.types.field(self.project, self.file, base.ty, token)?;
                (ty, ExpressionKind::Field(Box::new(base), index))
            }
            E::Index(base, index) => {
                let base = self.expression(base)?;
                let (ty, length) = self.array_element(base.ty, &value.token)?;
                let index = self.index(index, length)?;
                (
                    ty,
                    ExpressionKind::Index(Box::new(base), Box::new(index), length),
                )
            }
            E::Borrow(inner) => {
                let place = self.read_place(inner)?;
                let ty = self.types.reference(place.ty, &value.token)?;
                (ty, ExpressionKind::Borrow(Box::new(place)))
            }
            E::Deref(inner) => {
                let inner = self.expression(inner)?;
                let Type::Aggregate(key) = inner.ty else {
                    return Err(Diagnostic::new(
                        offset,
                        "dereference requires a checked reference",
                    ));
                };
                let crate::aggregate::Shape::Reference(ty) = self.types.get(key) else {
                    return Err(Diagnostic::new(
                        offset,
                        "dereference requires a checked reference",
                    ));
                };
                (*ty, ExpressionKind::Deref(Box::new(inner)))
            }
            E::Literal => match value.token.text.as_str() {
                "true" | "false" => (Type::Bool, ExpressionKind::Bool(value.token.text == "true")),
                text => {
                    if matches!(expected, Some(Type::Float(_)))
                        || crate::arithmetic::float::is_literal(text)
                    {
                        let bits = match expected {
                            Some(Type::Float(bits)) => bits,
                            _ => crate::arithmetic::float::Format::F64,
                        };
                        let encoded =
                            crate::arithmetic::float::literal(text, bits).map_err(|message| {
                                Diagnostic::new(offset, message).end(value.token.end)
                            })?;
                        return Ok(Expression {
                            ty: Type::Float(bits),
                            kind: ExpressionKind::Float(encoded),
                        });
                    }
                    let ty = expected
                        .filter(|ty| matches!(ty, Type::Integer(_)))
                        .unwrap_or(Type::I32);
                    let Type::Integer(int) = ty else {
                        unreachable!()
                    };
                    (
                        ty,
                        ExpressionKind::Integer(
                            integer(text, offset, int)
                                .map_err(|error| error.end(value.token.end))?,
                        ),
                    )
                }
            },
            E::Void => (Type::Void, ExpressionKind::Void),
            E::Name => unreachable!("places checked before values"),
            E::Not(inner) => (
                Type::Bool,
                ExpressionKind::Not(Box::new(self.condition(inner)?)),
            ),
            E::Unary(inner) => {
                let inner = self.expression_with(inner, expected)?;
                if !(matches!(inner.ty, Type::Integer(_))
                    || matches!(inner.ty, Type::Float(_)) && value.token.text == "-")
                {
                    return Err(Diagnostic::new(offset, "integer operand required"));
                }
                (
                    inner.ty,
                    ExpressionKind::Unary(value.token.text.clone(), Box::new(inner)),
                )
            }
            E::Binary(left, right) => {
                let left_span = left.span();
                let right_span = right.span();
                let op = &value.token.text;
                let comparison = matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=");
                let shift = matches!(op.as_str(), "<<" | ">>");
                let context = self
                    .hint(left)
                    .or_else(|| if shift { None } else { self.hint(right) })
                    .or(if comparison { None } else { expected });
                let left = self.expression_with(left, context)?;
                let before_right = self.initialized.clone();
                let right =
                    self.expression_with(right, if shift { None } else { Some(left.ty) })?;
                if matches!(op.as_str(), "&&" | "||") {
                    self.initialized = before_right.merge(&self.initialized);
                }
                match op.as_str() {
                    "&&" | "||" => {
                        self.require(left.ty, Type::Bool, left_span)?;
                        self.require(right.ty, Type::Bool, right_span)?;
                    }
                    "==" | "!="
                        if matches!(left.ty, Type::Bool | Type::Integer(_) | Type::Float(_)) =>
                    {
                        self.require(right.ty, left.ty, right_span).map_err(|e| {
                            e.local(
                                left_span.start,
                                "left operand establishes the comparison type",
                            )
                        })?
                    }
                    "<" | "<=" | ">" | ">=" => {
                        if !matches!(left.ty, Type::Integer(_) | Type::Float(_)) {
                            return Err(Diagnostic::new(offset, "integer operands required"));
                        }
                        self.require(right.ty, left.ty, right_span)?;
                    }
                    "==" | "!=" => {
                        return Err(Diagnostic::new(
                            offset,
                            "cannot compare void or checked-result values",
                        ));
                    }
                    _ => {
                        if matches!(left.ty, Type::Float(_))
                            && matches!(op.as_str(), "+" | "-" | "*" | "/")
                        {
                            self.require(right.ty, left.ty, right_span)?;
                        } else {
                            if !matches!(left.ty, Type::Integer(_))
                                || !matches!(right.ty, Type::Integer(_))
                            {
                                return Err(Diagnostic::new(offset, "integer operands required"));
                            }
                            if !shift {
                                self.require(right.ty, left.ty, right_span)?;
                            }
                        }
                    }
                }
                (
                    if comparison || matches!(op.as_str(), "&&" | "||") {
                        Type::Bool
                    } else {
                        left.ty
                    },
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
                if self.numeric_builtins
                    && let Some(name) = callee.token.text.strip_prefix("num.")
                {
                    return self.numeric(name, arguments, expected, &callee.token);
                }
                if !self.signatures.contains_key(&callee.token.text)
                    && let Some(value) = self.variant_call(&callee.token, arguments, expected)?
                {
                    return Ok(value);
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
                    let value = self.expression_with(argument, Some(ty))?;
                    self.require(value.ty, ty, argument.span()).map_err(|e| {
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
                let Place {
                    expression: place,
                    binding,
                    path,
                    dynamic,
                } = self.place(target)?;
                if self.borrowed.values().any(|root| *root == binding.id) {
                    return Err(Diagnostic::new(
                        offset,
                        "cannot mutate a value while a shared reference is in scope",
                    ));
                }
                if self.types.is_reference(place.ty) {
                    return Err(Diagnostic::new(
                        offset,
                        "local shared reference reassignment is not supported",
                    ));
                }
                if !binding.mutable
                    && (dynamic
                        || self.initialized.overlaps(binding.id, &path)
                        || self
                            .loop_locals
                            .last()
                            .is_some_and(|start| binding.id < *start))
                {
                    return Err(Diagnostic::new(
                        target.token.offset,
                        "cannot assign to a const binding or parameter",
                    ).code("E0302").local(binding.offset, "immutable binding declared here").note("If this value is intended to change, declare a mutable local with var; parameters cannot be reassigned."));
                }
                let checked = self.expression_with(value, Some(place.ty))?;
                self.require(checked.ty, place.ty, value.span())
                    .map_err(|e| e.local(binding.type_offset, "binding type established here"))?;
                if !dynamic {
                    self.initialized
                        .initialize(binding.id, &path, binding.ty, self.types);
                }
                (
                    Type::Void,
                    ExpressionKind::Assign(Box::new(place), Box::new(checked)),
                )
            }
        };
        Ok(Expression { ty, kind })
    }

    fn numeric(
        &mut self,
        name: &str,
        args: &[syntax::Expression],
        expected: Option<Type>,
        token: &Token,
    ) -> Result<Expression> {
        let invalid = |message: &str| {
            Diagnostic::new(token.offset, message)
                .end(token.end)
                .code("E0302")
        };
        if let Some(mut mode) = Mode::parse(name) {
            let arity = if name == "round" { 3 } else { 2 };
            if args.len() != arity {
                return Err(invalid(
                    "conversion expects a destination type, a value, and an explicit mode for round",
                ));
            }
            if !matches!(args[0].kind, E::Name) {
                return Err(invalid("conversion destination must be a numeric type"));
            }
            let target = Number::from_type(Type::parse(&args[0].token)?)
                .ok_or_else(|| invalid("numeric conversion destination required"))?;
            if name == "round" {
                if !matches!(args[2].kind, E::Name) {
                    return Err(invalid("explicit rounding mode required"));
                }
                mode = Mode::Round(
                    Rounding::parse(&args[2].token.text)
                        .ok_or_else(|| invalid("unknown rounding mode"))?,
                );
            }
            if let Some(spelling) = literal_spelling(&args[1]) {
                let (value, error) = crate::arithmetic::number_literal::convert(
                    &spelling, target, mode,
                )
                .map_err(|message| {
                    Diagnostic::new(args[1].token.offset, message).end(args[1].token.end)
                })?;
                return Ok(Expression {
                    ty: if mode.checked() {
                        Type::Checked(target)
                    } else {
                        target.ty()
                    },
                    kind: ExpressionKind::ConvertedLiteral(mode, Box::new(value), error),
                });
            }
            let value = self.expression(&args[1])?;
            let source = Number::from_type(value.ty)
                .ok_or_else(|| invalid("numeric conversion source required"))?;
            if mode == Mode::Truncate
                && (!matches!(source, Number::Integer(_)) || !matches!(target, Number::Integer(_)))
            {
                return Err(invalid("truncate requires integer source and destination"));
            }
            return Ok(Expression {
                ty: if mode.checked() {
                    Type::Checked(target)
                } else {
                    target.ty()
                },
                kind: ExpressionKind::Convert(mode, target, Box::new(value)),
            });
        }
        if matches!(name, "fma" | "is_nan" | "is_inf" | "signbit") {
            let arity = if name == "fma" { 3 } else { 1 };
            if args.len() != arity {
                return Err(invalid(&format!(
                    "expected {arity} arguments, found {}",
                    args.len()
                )));
            }
            let context = args
                .iter()
                .find_map(|arg| self.hint(arg))
                .or(expected.filter(|ty| matches!(ty, Type::Float(_))))
                .unwrap_or(Type::Float(crate::arithmetic::float::Format::F64));
            let Type::Float(_) = context else {
                return Err(invalid("floating operands required"));
            };
            let mut checked = Vec::new();
            for arg in args {
                let value = self.expression_with(arg, Some(context))?;
                self.require(value.ty, context, arg.span())?;
                checked.push(value);
            }
            return Ok(Expression {
                ty: if name == "fma" { context } else { Type::Bool },
                kind: ExpressionKind::Numeric(name.into(), checked),
            });
        }
        let arity = if name == "is_ok" || name.ends_with("_neg") {
            1
        } else {
            2
        };
        let operation = name.split_once('_');
        if !matches!(name, "is_ok" | "value_or")
            && !operation.is_some_and(|(mode, op)| {
                matches!(mode, "checked" | "wrapping" | "saturating")
                    && matches!(
                        op,
                        "add" | "sub" | "mul" | "div" | "rem" | "neg" | "shl" | "shr"
                    )
            })
        {
            return Err(invalid("unknown numeric primitive"));
        }
        if args.len() != arity {
            return Err(invalid(&format!(
                "expected {arity} arguments, found {}",
                args.len()
            )));
        }
        if matches!(name, "is_ok" | "value_or") {
            let context = if name == "value_or" {
                self.hint(&args[1])
                    .or(expected)
                    .and_then(Number::from_type)
                    .map(Type::Checked)
            } else {
                None
            };
            let value = self.expression_with(&args[0], context)?;
            let Type::Checked(number) = value.ty else {
                return Err(invalid("expected a checked numeric result"));
            };
            let mut checked = vec![value];
            let ty = if name == "is_ok" {
                Type::Bool
            } else {
                let fallback = self.expression_with(&args[1], Some(number.ty()))?;
                self.require(fallback.ty, number.ty(), args[1].span())?;
                checked.push(fallback);
                number.ty()
            };
            return Ok(Expression {
                ty,
                kind: ExpressionKind::Numeric(name.into(), checked),
            });
        }
        let shift = name.ends_with("_shl") || name.ends_with("_shr");
        let context = self
            .hint(&args[0])
            .or_else(|| {
                if shift {
                    None
                } else {
                    args.get(1).and_then(|arg| self.hint(arg))
                }
            })
            .or(expected.map(|ty| match ty {
                Type::Checked(number) => number.ty(),
                ty => ty,
            }));
        let first = self.expression_with(&args[0], context)?;
        let Type::Integer(integer) = first.ty else {
            return Err(invalid("integer operands required"));
        };
        let mut checked = vec![first];
        if let Some(arg) = args.get(1) {
            let second = self.expression_with(
                arg,
                if shift {
                    None
                } else {
                    Some(Type::Integer(integer))
                },
            )?;
            if !matches!(second.ty, Type::Integer(_)) {
                return Err(invalid("integer operands required"));
            }
            if !shift {
                self.require(second.ty, Type::Integer(integer), arg.span())?;
            }
            checked.push(second);
        }
        Ok(Expression {
            ty: if name.starts_with("checked_") {
                Type::Checked(Number::Integer(integer))
            } else {
                Type::Integer(integer)
            },
            kind: ExpressionKind::Numeric(name.into(), checked),
        })
    }
}

fn literal_spelling(value: &syntax::Expression) -> Option<String> {
    match &value.kind {
        E::Literal if value.token.text.bytes().any(|b| b.is_ascii_digit()) => {
            Some(value.token.text.clone())
        }
        E::Unary(inner) if value.token.text == "-" => {
            let spelling = literal_spelling(inner)?;
            Some(
                spelling
                    .strip_prefix('-')
                    .map_or_else(|| format!("-{spelling}"), str::to_owned),
            )
        }
        _ => None,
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

pub(crate) fn integer(text: &str, offset: usize, ty: Integer) -> Result<String> {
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
    let outside = || {
        Diagnostic::new(
            offset,
            format!("integer literal is outside {} range", ty.name()),
        )
    };
    let magnitude = u128::from_str_radix(&digits.replace('_', ""), radix).map_err(|_| outside())?;
    let limit = if negative && ty.signed {
        1_u128 << (ty.bits - 1)
    } else {
        ty.max()
    };
    if magnitude > limit || (negative && !ty.signed && magnitude != 0) {
        return Err(outside());
    }
    Ok(if negative && magnitude != 0 {
        format!("-{magnitude}")
    } else {
        magnitude.to_string()
    })
}

//! Nominal records and interned structural types shared by checking and C lowering.
use crate::check::Type;
use crate::project::Project;
use crate::syntax::{Diagnostic, Result, Token, TypeExpr, TypeKind, Visibility};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Key([u8; 32]);

impl Key {
    pub fn c_name(self) -> String {
        format!(
            "zeo_type_{}",
            self.0
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    pub visibility: Visibility,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Variant {
    pub name: String,
    pub payload: Option<Type>,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum EnumerationKind {
    Declared,
    Option,
    Result,
    Allocation,
    Text,
    Cancellation,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Shape {
    Interior(crate::interior::Kind),
    Cancellation(crate::cancellation::Kind),
    Task {
        kind: crate::tasks::Kind,
        task: crate::tasks::Task,
    },
    Closure(crate::closures::Closure),
    View(crate::dynamic::View),
    OwnedView(Type),
    Callback {
        parameters: Vec<Type>,
        result: Type,
    },
    Object {
        kind: crate::memory::objects::Kind,
        element: Type,
    },
    Memory(crate::memory::Kind),
    Record {
        local: bool,
        file: usize,
        fields: Vec<Field>,
        resource: bool,
    },
    Tuple(Vec<Type>),
    Array {
        element: Type,
        length: usize,
    },
    Reference {
        inner: Type,
        mutable: bool,
    },
    Enumeration {
        kind: EnumerationKind,
        variants: Vec<Variant>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Definition {
    pub representation: Option<crate::syntax::Representation>,
    pub key: Key,
    pub name: String,
    pub shape: Shape,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Types {
    pub definitions: Vec<Definition>,
    #[serde(skip)]
    resolving: Vec<Key>,
    #[serde(skip)]
    pub(crate) resolving_closures: Vec<String>,
    #[serde(skip)]
    pub(crate) resolving_tasks: Vec<String>,
    #[serde(skip)]
    pub(crate) abstract_tasks: std::collections::BTreeMap<Key, crate::tasks::Task>,
}

#[derive(Clone, Copy)]
enum Declaration<'a> {
    Record(&'a crate::syntax::Record),
    Enumeration(&'a crate::syntax::Enumeration),
}

impl Declaration<'_> {
    fn name(&self) -> &Token {
        match self {
            Self::Record(r) => &r.name,
            Self::Enumeration(e) => &e.name,
        }
    }
    fn visibility(self) -> Visibility {
        match self {
            Self::Record(r) => r.visibility,
            Self::Enumeration(e) => e.visibility,
        }
    }
}

fn specialize_type(expression: &TypeExpr, bindings: &[(&str, Type)]) -> TypeExpr {
    let mut expression = expression.clone();
    if let Some((_, ty)) = bindings.iter().find(|(name, _)| {
        matches!(expression.kind, TypeKind::Name) && *name == expression.token.text
    }) {
        expression.kind = TypeKind::Resolved(*ty);
        return expression;
    }
    expression.kind = match expression.kind {
        TypeKind::Applied(arguments) => TypeKind::Applied(
            arguments
                .iter()
                .map(|argument| specialize_type(argument, bindings))
                .collect(),
        ),
        TypeKind::Tuple(elements) => TypeKind::Tuple(
            elements
                .iter()
                .map(|element| specialize_type(element, bindings))
                .collect(),
        ),
        TypeKind::Array(element, count) => {
            TypeKind::Array(Box::new(specialize_type(&element, bindings)), count)
        }
        TypeKind::Reference {
            inner,
            mutable,
            lifetime,
        } => TypeKind::Reference {
            inner: Box::new(specialize_type(&inner, bindings)),
            mutable,
            lifetime,
        },
        other => other,
    };
    expression
}

fn specialize_fields(
    fields: &[(Token, TypeExpr, Visibility)],
    bindings: &[(&str, Type)],
) -> Vec<(Token, TypeExpr, Visibility)> {
    fields
        .iter()
        .map(|(name, ty, visibility)| (name.clone(), specialize_type(ty, bindings), *visibility))
        .collect()
}

fn specialize_payload(
    payload: &crate::syntax::Payload,
    bindings: &[(&str, Type)],
) -> crate::syntax::Payload {
    match payload {
        crate::syntax::Payload::Unit => crate::syntax::Payload::Unit,
        crate::syntax::Payload::Tuple(elements) => crate::syntax::Payload::Tuple(
            elements
                .iter()
                .map(|element| specialize_type(element, bindings))
                .collect(),
        ),
        crate::syntax::Payload::Record(fields) => {
            crate::syntax::Payload::Record(specialize_fields(fields, bindings))
        }
    }
}

impl Types {
    pub(crate) fn intern_callback(&mut self, shape: Shape) -> Type {
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }
    pub fn get(&self, key: Key) -> &Shape {
        &self
            .definitions
            .iter()
            .find(|d| d.key == key)
            .expect("resolved type")
            .shape
    }

    pub(crate) fn insert(&mut self, identity: &[u8], shape: Shape) -> Type {
        let key = Key(Sha256::digest(identity).into());
        if !self.definitions.iter().any(|d| d.key == key) {
            let name = match &shape {
                Shape::Interior(kind) => kind.name().into(),
                Shape::Cancellation(kind) => kind.name().into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Cancellation,
                    ..
                } => "Cancelled".into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Text,
                    ..
                } => "TextError".into(),
                Shape::Task { kind, task } => format!(
                    "{}<{}>",
                    match kind {
                        crate::tasks::Kind::Value => "Task",
                        crate::tasks::Kind::Storage => "TaskStorage",
                        crate::tasks::Kind::Running => "RunningTask",
                        crate::tasks::Kind::WorkerStorage => "CpuStorage",
                        crate::tasks::Kind::Worker => "CpuTask",
                    },
                    task.function
                ),
                Shape::Closure(c) => format!("Closure<{}, {}>", c.function, c.captures.len()),
                Shape::Object { kind, element } => {
                    format!("{}<{}>", kind.name(), self.name(*element))
                }
                Shape::Memory(kind) => kind.name().into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Allocation,
                    ..
                } => "AllocError".into(),
                Shape::Tuple(elements) => format!(
                    "({},)",
                    elements
                        .iter()
                        .map(|ty| self.name(*ty))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Shape::Array { element, length } => format!("[{}; {length}]", self.name(*element)),
                Shape::Reference { inner, mutable } => format!(
                    "&{}{}",
                    if *mutable { "mut " } else { "" },
                    self.name(*inner)
                ),
                Shape::Enumeration {
                    kind: EnumerationKind::Option,
                    variants,
                } => format!(
                    "Option<{}>",
                    self.name(self.child(variants[1].payload.unwrap(), 0))
                ),
                Shape::Enumeration {
                    kind: EnumerationKind::Result,
                    variants,
                } => format!(
                    "Result<{}, {}>",
                    self.name(self.variant_value(&variants[0])),
                    self.name(self.variant_value(&variants[1]))
                ),
                Shape::Enumeration { .. } => "enum".into(),
                Shape::Record { .. } => "record payload".into(),
                Shape::Callback { .. } => "C callback".into(),
                Shape::OwnedView(view) => format!("Owned{}", self.name(*view)),
                Shape::View(view) => format!(
                    "{}<{}{}>",
                    if view.mutable { "ViewMut" } else { "View" },
                    view.interface,
                    view.associated
                        .iter()
                        .map(|ty| format!(", {}", self.name(*ty)))
                        .collect::<String>()
                ),
            };
            self.definitions.push(Definition {
                key,
                name,
                shape,
                representation: None,
            });
        }
        Type::Aggregate(key)
    }

    pub fn name(&self, ty: Type) -> String {
        if let Type::Aggregate(key) = ty {
            self.definitions
                .iter()
                .find(|d| d.key == key)
                .unwrap()
                .name
                .clone()
        } else {
            ty.name()
        }
    }

    pub fn builtin_generic(project: &Project, file: usize, name: &str) -> bool {
        let source = &project.sources[file];
        source
            .imports
            .get(name)
            .is_none_or(|module| module.starts_with("builtin:"))
            && !project
                .sources
                .iter()
                .enumerate()
                .any(|(other_file, other)| {
                    other.module == source.module
                        && other
                            .unit
                            .records
                            .iter()
                            .map(Declaration::Record)
                            .chain(other.unit.enumerations.iter().map(Declaration::Enumeration))
                            .any(|d| {
                                d.name().text == name
                                    && (d.visibility() != Visibility::Private
                                        || other_file == file
                                        || crate::project::paired_unit_test(
                                            project, file, other_file,
                                        ))
                            })
                })
    }

    pub fn tuple(&mut self, elements: Vec<Type>, token: &Token) -> Result<Type> {
        for &ty in &elements {
            self.value_type(ty, token)?;
        }
        let shape = Shape::Tuple(elements);
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn array(&mut self, element: Type, length: usize, token: &Token) -> Result<Type> {
        self.value_type(element, token)?;
        let shape = Shape::Array { element, length };
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn reference(&mut self, inner: Type, mutable: bool, token: &Token) -> Result<Type> {
        if self.memory_kind(inner) != Some(crate::memory::Kind::SliceMut) {
            self.value_type(inner, token)?;
        }
        let shape = Shape::Reference { inner, mutable };
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn memory(&mut self, kind: crate::memory::Kind) -> Type {
        let shape = Shape::Memory(kind);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn object(&mut self, kind: crate::memory::objects::Kind, element: Type) -> Type {
        if kind != crate::memory::objects::Kind::Storage {
            self.object(crate::memory::objects::Kind::Storage, element);
        }
        let shape = Shape::Object { kind, element };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn object_parts(&self, ty: Type) -> Option<(crate::memory::objects::Kind, Type)> {
        if let Type::Aggregate(key) = ty
            && let Shape::Object { kind, element } = self.get(key)
        {
            Some((*kind, *element))
        } else {
            None
        }
    }

    pub fn object_storage(&self, element: Type) -> Type {
        let definition = self.definitions.iter().find(|definition| {
            matches!(definition.shape, Shape::Object { kind: crate::memory::objects::Kind::Storage, element: stored } if stored == element)
        }).expect("owner capability registers its typed storage");
        Type::Aggregate(definition.key)
    }

    pub fn memory_kind(&self, ty: Type) -> Option<crate::memory::Kind> {
        if let Type::Aggregate(key) = ty
            && let Shape::Memory(kind) = self.get(key)
        {
            Some(*kind)
        } else {
            None
        }
    }

    pub fn text_error(&mut self) -> Type {
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Text,
            variants: ["InvalidUtf8", "EmbeddedZero", "OutOfMemory"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    payload: None,
                })
                .collect(),
        };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn allocation_error(&mut self) -> Type {
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Allocation,
            variants: vec![Variant {
                name: "OutOfMemory".into(),
                payload: None,
            }],
        };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn optional(&mut self, element: Type, token: &Token) -> Result<Type> {
        let payload = self.tuple(vec![element], token)?;
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Option,
            variants: vec![
                Variant {
                    name: "None".into(),
                    payload: None,
                },
                Variant {
                    name: "Some".into(),
                    payload: Some(payload),
                },
            ],
        };
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    fn variant_value(&self, variant: &Variant) -> Type {
        variant
            .payload
            .map_or(Type::Void, |payload| self.child(payload, 0))
    }

    pub fn result(&mut self, success: Type, error: Type, token: &Token) -> Result<Type> {
        let mut variants = Vec::new();
        for (name, ty) in [("Ok", success), ("Err", error)] {
            let payload = if ty == Type::Void {
                None
            } else if self.exclusive_reference(ty) && !self.is_reference(ty) {
                let shape = Shape::Tuple(vec![ty]);
                Some(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
            } else {
                Some(self.tuple(vec![ty], token)?)
            };
            variants.push(Variant {
                name: name.into(),
                payload,
            });
        }
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Result,
            variants,
        };
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn result_parts(&self, ty: Type) -> Option<(Type, Type)> {
        if let Type::Aggregate(key) = ty
            && let Shape::Enumeration {
                kind: EnumerationKind::Result,
                variants,
            } = self.get(key)
        {
            Some((
                self.variant_value(&variants[0]),
                self.variant_value(&variants[1]),
            ))
        } else {
            None
        }
    }

    pub fn variants(&self, ty: Type, token: &Token) -> Result<&[Variant]> {
        if let Type::Aggregate(key) = ty
            && let Shape::Enumeration { variants, .. } = self.get(key)
        {
            return Ok(variants);
        }
        Err(Diagnostic::new(
            token.offset,
            "expected an enum, Option, or Result value",
        ))
    }

    pub fn variant(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        expected: Option<Type>,
    ) -> Result<Option<(Type, usize, Variant)>> {
        let Some((name, variant)) = token.text.rsplit_once('.') else {
            return Ok(None);
        };
        let ty =
            if matches!(name, "Option" | "Result") && Self::builtin_generic(project, file, name) {
                let Some(ty) = expected else {
                    return Ok(None);
                };
                if !matches!(ty, Type::Aggregate(key) if match self.get(key) {
                    Shape::Enumeration { kind: EnumerationKind::Option, .. } => name == "Option",
                    Shape::Enumeration { kind: EnumerationKind::Result, .. } => name == "Result",
                    _ => false,
                }) {
                    return Ok(None);
                }
                ty
            } else {
                let candidate = self.named(
                    project,
                    file,
                    &Token {
                        text: name.into(),
                        ..token.clone()
                    },
                );
                let ty = if let Ok(ty) = candidate {
                    ty
                } else if let Some(expected @ Type::Aggregate(key)) = expected {
                    if !self.definitions.iter().any(|definition| {
                        definition.key == key && definition.name.ends_with(&format!("::{name}"))
                    }) {
                        return Ok(None);
                    }
                    expected
                } else {
                    return Ok(None);
                };
                if self.variants(ty, token).is_err() {
                    return Ok(None);
                }
                ty
            };
        let (index, variant) = self
            .variants(ty, token)?
            .iter()
            .enumerate()
            .find(|(_, v)| v.name == variant)
            .ok_or_else(|| Diagnostic::new(token.offset, "unknown enum variant").end(token.end))?;
        Ok(Some((ty, index, variant.clone())))
    }

    pub fn is_reference(&self, ty: Type) -> bool {
        matches!(ty, Type::Aggregate(key) if matches!(self.get(key), Shape::Reference { .. }))
    }

    pub fn carries_borrow(&self, ty: Type) -> bool {
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Closure(c) => c.captures.iter().any(|ty| self.carries_borrow(*ty)),
            Shape::Task { kind, task } => {
                matches!(
                    *kind,
                    crate::tasks::Kind::Running | crate::tasks::Kind::Worker
                ) || (*kind == crate::tasks::Kind::Value
                    && task.parameters.iter().any(|t| self.carries_borrow(*t)))
            }
            Shape::Reference { .. } => true,
            Shape::View(_) | Shape::OwnedView(_) => true,
            Shape::Interior(_) => false,
            Shape::Cancellation(kind) => *kind == crate::cancellation::Kind::Token,
            Shape::Callback { .. } => false,
            Shape::Memory(kind) => kind.borrows(),
            Shape::Object { kind, .. } => kind.owns(),
            Shape::Record { fields, .. } => {
                fields.iter().any(|field| self.carries_borrow(field.ty))
            }
            Shape::Tuple(fields) => fields.iter().any(|ty| self.carries_borrow(*ty)),
            Shape::Array { element, length } => *length > 0 && self.carries_borrow(*element),
            Shape::Enumeration { variants, .. } => variants
                .iter()
                .any(|variant| variant.payload.is_some_and(|ty| self.carries_borrow(ty))),
        }
    }

    pub fn exclusive_reference(&self, ty: Type) -> bool {
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Closure(c) => c.captures.iter().any(|ty| self.exclusive_reference(*ty)),
            Shape::Reference { mutable, .. } => *mutable,
            Shape::View(view) => view.mutable,
            Shape::Memory(kind) => *kind == crate::memory::Kind::SliceMut,
            Shape::Tuple(fields) => fields.iter().any(|ty| self.exclusive_reference(*ty)),
            Shape::Enumeration { variants, .. } => variants.iter().any(|variant| {
                variant
                    .payload
                    .is_some_and(|ty| self.exclusive_reference(ty))
            }),
            _ => false,
        }
    }

    pub fn reference_parts(&self, ty: Type) -> Option<(Type, bool)> {
        if let Type::Aggregate(key) = ty
            && let Shape::Reference { inner, mutable } = self.get(key)
        {
            Some((*inner, *mutable))
        } else {
            None
        }
    }

    pub fn value_type(&self, ty: Type, token: &Token) -> Result<()> {
        if self.view(ty).is_some() {
            return Err(Diagnostic::new(
                token.offset,
                "storing borrowed runtime views in aggregates is not supported yet",
            ));
        }
        if self.exclusive_reference(ty) && !self.is_reference(ty) {
            return Err(Diagnostic::new(
                token.offset,
                "storing exclusive slices in aggregates is not supported in this slice",
            ));
        }
        if ty == Type::Void || self.is_reference(ty) {
            return Err(Diagnostic::new(
                token.offset,
                "aggregate elements require sized values; storing references is not supported yet",
            )
            .end(token.end));
        }
        Ok(())
    }

    pub fn resolve(
        &mut self,
        project: &Project,
        file: usize,
        expression: &TypeExpr,
    ) -> Result<Type> {
        let token = &expression.token;
        match &expression.kind {
            TypeKind::Resolved(ty) => Ok(*ty),
            TypeKind::Name => self.named(project, file, token),
            TypeKind::Applied(arguments) => {
                if token.text == "CancelToken" && Self::builtin_generic(project, file, &token.text)
                {
                    if arguments.len() != 1 || !arguments[0].token.text.starts_with("'") {
                        return Err(Diagnostic::new(
                            token.offset,
                            "CancelToken expects one lifetime",
                        ));
                    }
                    return Ok(self.cancellation(crate::cancellation::Kind::Token));
                }
                if let Some(kind) = crate::tasks::Kind::parse(&token.text)
                    && Self::builtin_generic(project, file, &token.text)
                {
                    return self.resolve_task(project, file, token, arguments, kind);
                }
                if token.text == "Closure" && Self::builtin_generic(project, file, &token.text) {
                    return self.resolve_closure(project, file, token, arguments);
                }
                if matches!(token.text.as_str(), "View" | "ViewMut" | "OwnedView")
                    && Self::builtin_generic(project, file, &token.text)
                {
                    return self.resolve_view(project, file, token, arguments);
                }
                if token.text == "Callback" && Self::builtin_generic(project, file, &token.text) {
                    let Some((result, parameters)) = arguments.split_last() else {
                        return Err(Diagnostic::new(
                            token.offset,
                            "Callback requires parameter types followed by a result type",
                        ));
                    };
                    let parameters = parameters
                        .iter()
                        .map(|p| self.resolve(project, file, p))
                        .collect::<Result<Vec<_>>>()?;
                    let result = self.resolve(project, file, result)?;
                    return self.callback(parameters, result, token);
                }
                if let Some(kind) = crate::memory::objects::Kind::parse(&token.text)
                    && Self::builtin_generic(project, file, &token.text)
                {
                    let type_arguments = if arguments
                        .first()
                        .is_some_and(|a| a.token.text.starts_with('\''))
                    {
                        if !kind.owns() {
                            return Err(Diagnostic::new(
                                token.offset,
                                "owner storage has no lifetime parameter",
                            ));
                        }
                        &arguments[1..]
                    } else {
                        arguments.as_slice()
                    };
                    if type_arguments.len() != 1 {
                        return Err(Diagnostic::new(
                            token.offset,
                            "typed owner capability expects an optional lifetime and one resource type",
                        ));
                    }
                    let element = self.resolve(project, file, &type_arguments[0])?;
                    self.owner_element(element, token)?;
                    return Ok(self.object(kind, element));
                }
                if let Some(kind) = crate::memory::Kind::parse(&token.text)
                    && kind.borrows()
                    && Self::builtin_generic(project, file, &token.text)
                {
                    if arguments.len() != 1 || !arguments[0].token.text.starts_with('\'') {
                        if matches!(
                            kind,
                            crate::memory::Kind::Slice | crate::memory::Kind::SliceMut
                        ) && arguments.len() == 1
                            && !arguments[0].token.text.starts_with('\'')
                        {
                            let argument = &arguments[0].token;
                            let mut error = Diagnostic::new(
                                argument.offset,
                                format!(
                                    "{} is already a borrowed byte view; use {} or {}<'a> instead of a value type argument",
                                    token.text, token.text, token.text
                                ),
                            )
                            .end(argument.end);
                            let source = &project.sources[file].text;
                            if source.get(token.end..argument.offset) == Some("<")
                                && source.get(argument.end..argument.end + 1) == Some(">")
                            {
                                error = error.suggestion(
                                    token.offset,
                                    argument.end + 1,
                                    &token.text,
                                    "use the byte slice type without a value type argument",
                                );
                            }
                            return Err(error);
                        }
                        return Err(Diagnostic::new(
                            token.offset,
                            "memory capability expects one lifetime argument",
                        ));
                    }
                    return Ok(self.memory(kind));
                }
                if !matches!(
                    (token.text.as_str(), arguments.len()),
                    ("Option", 1) | ("Result", 2)
                ) || !Self::builtin_generic(project, file, &token.text)
                {
                    let arguments = arguments
                        .iter()
                        .map(|argument| self.resolve(project, file, argument))
                        .collect::<Result<Vec<_>>>()?;
                    return self.named_instantiated(project, file, token, Some(&arguments));
                }
                let element = self.resolve(project, file, &arguments[0])?;
                if token.text == "Result" {
                    let error = self.resolve(project, file, &arguments[1])?;
                    self.result(element, error, token)
                } else {
                    self.optional(element, token)
                }
            }
            TypeKind::Tuple(elements) => {
                let types = elements
                    .iter()
                    .map(|e| self.resolve(project, file, e))
                    .collect::<Result<_>>()?;
                self.tuple(types, token)
            }
            TypeKind::Array(element, count) => {
                let element = self.resolve(project, file, element)?;
                self.array(
                    element,
                    crate::constants::length(project, file, count)?,
                    token,
                )
            }
            TypeKind::Reference { inner, mutable, .. } => {
                let inner = self.resolve(project, file, inner)?;
                self.reference(inner, *mutable, token)
            }
        }
    }

    pub fn named(&mut self, project: &Project, file: usize, token: &Token) -> Result<Type> {
        if let Ok(ty) = Type::parse(token, project.settings.pointer_bits) {
            return Ok(ty);
        }
        if Self::builtin_generic(project, file, &token.text) {
            if let Some(kind) = crate::memory::Kind::parse(&token.text) {
                return Ok(self.memory(kind));
            }
            if let Some(kind) = crate::interior::Kind::parse(&token.text) {
                if kind == crate::interior::Kind::Atomic && !project.settings.atomic32 {
                    return Err(Diagnostic::new(
                        token.offset,
                        "target does not provide declared lock-free 32-bit atomics",
                    ));
                }
                return Ok(self.interior(kind));
            }
            if let Some(kind) = crate::cancellation::Kind::parse(&token.text) {
                return Ok(self.cancellation(kind));
            }
            if token.text == "Cancelled" {
                return Ok(self.cancelled());
            }
            if token.text == "TextError" {
                return Ok(self.text_error());
            }
            if token.text == "AllocError" {
                return Ok(self.allocation_error());
            }
        }
        self.named_instantiated(project, file, token, None)
    }

    fn named_instantiated(
        &mut self,
        project: &Project,
        file: usize,
        token: &Token,
        arguments: Option<&[Type]>,
    ) -> Result<Type> {
        let source = &project.sources[file];
        let (module, name, imported) = if let Some((alias, name)) = token.text.rsplit_once('.') {
            (source.imports.get(alias).map(String::as_str), name, true)
        } else {
            (Some(source.module.as_str()), token.text.as_str(), false)
        };
        let mut candidates = Vec::new();
        let mut inaccessible = None;
        for (other_file, other) in project.sources.iter().enumerate() {
            if Some(other.module.as_str()) != module {
                continue;
            }
            for declaration in other
                .unit
                .records
                .iter()
                .map(Declaration::Record)
                .chain(other.unit.enumerations.iter().map(Declaration::Enumeration))
            {
                if declaration.name().text != name {
                    continue;
                }
                let visible = if imported {
                    declaration.visibility() == Visibility::Public
                } else {
                    declaration.visibility() != Visibility::Private
                        || other_file == file
                        || crate::project::paired_unit_test(project, file, other_file)
                };
                if visible {
                    candidates.push((other_file, declaration));
                } else if inaccessible.is_none() {
                    inaccessible = Some((other_file, declaration));
                }
            }
        }
        // File-private declarations shadow module declarations, as functions do.
        if candidates
            .iter()
            .any(|(_, r)| r.visibility() == Visibility::Private)
        {
            candidates.retain(|(_, r)| r.visibility() == Visibility::Private);
        }
        let [(record_file, record)] = candidates.as_slice() else {
            if candidates.is_empty()
                && let Some((other_file, declaration)) = inaccessible
            {
                return Err(Diagnostic::new(
                    token.offset,
                    format!(
                        "type '{}' is not visible: put its unit test in the defining file or its paired _test.zeo file, or expose a public API for integration tests",
                        token.text
                    ),
                )
                .end(token.end)
                .related(project.sources[other_file].label(
                    declaration.name().offset,
                    "private type declared here",
                )));
            }
            return Err(Diagnostic::new(
                token.offset,
                format!(
                    "unsupported type '{}': unknown, duplicate, or inaccessible declaration",
                    token.text
                ),
            )
            .end(token.end));
        };
        let owner = &project.sources[*record_file];
        let parameters = match record {
            Declaration::Record(record) => &record.generics,
            Declaration::Enumeration(enumeration) => &enumeration.generics,
        };
        if parameters.len() != arguments.map_or(0, <[Type]>::len) {
            return Err(Diagnostic::new(
                token.offset,
                format!(
                    "type '{}' expects {} type arguments",
                    name,
                    parameters.len()
                ),
            ));
        }
        let bindings: Vec<_> = parameters
            .iter()
            .zip(arguments.unwrap_or(&[]))
            .map(|(parameter, ty)| (parameter.text.as_str(), *ty))
            .collect();
        if project.symbols.is_some() {
            let kind = match record {
                Declaration::Record(_) => crate::analysis::SymbolKind::Record,
                Declaration::Enumeration(_) => crate::analysis::SymbolKind::Enumeration,
            };
            project.record_symbol(
                file,
                token,
                (*record_file, record.name()),
                kind,
                record.name().text.clone(),
            );
        }
        let identity = if record.visibility() == Visibility::Private {
            &owner.logical
        } else {
            &owner.module
        };
        let key = if let Some(arguments) = arguments {
            Key(Sha256::digest(serde_json::to_vec(&(identity, name, arguments)).unwrap()).into())
        } else {
            Key(Sha256::digest(format!("record\0{identity}\0{name}").as_bytes()).into())
        };
        if self.resolving.contains(&key) {
            return Err(
                Diagnostic::new(token.offset, "recursive value type has no finite layout")
                    .end(token.end),
            );
        }
        if !self.definitions.iter().any(|d| d.key == key) {
            self.resolving.push(key);
            let result = (|| match record {
                Declaration::Record(record) => {
                    let fields = specialize_fields(&record.fields, &bindings);
                    let mut shape = self.record_shape(project, *record_file, &fields)?;
                    if let Shape::Record {
                        resource, local, ..
                    } = &mut shape
                    {
                        *resource = record.resource;
                        *local = record.local;
                    }
                    Ok(shape)
                }
                Declaration::Enumeration(enumeration) => {
                    let mut variants: Vec<Variant> = Vec::new();
                    for (name, payload) in &enumeration.variants {
                        let payload = specialize_payload(payload, &bindings);
                        if variants.iter().any(|v| v.name == name.text) {
                            return Err(Diagnostic::new(name.offset, "duplicate enum variant"));
                        }
                        let payload = match &payload {
                            crate::syntax::Payload::Unit => None,
                            crate::syntax::Payload::Tuple(elements) => {
                                if elements.is_empty() {
                                    return Err(Diagnostic::new(
                                        name.offset,
                                        "tuple variant needs at least one payload type",
                                    ));
                                }
                                let elements = elements
                                    .iter()
                                    .map(|e| self.resolve(project, *record_file, e))
                                    .collect::<Result<_>>()?;
                                Some(self.tuple(elements, name)?)
                            }
                            crate::syntax::Payload::Record(fields) => {
                                let shape = self.record_shape(project, *record_file, fields)?;
                                Some(
                                    self.insert(
                                        format!(
                                            "variant\0{identity}\0{}\0{}",
                                            enumeration.name.text, name.text
                                        )
                                        .as_bytes(),
                                        shape,
                                    ),
                                )
                            }
                        };
                        variants.push(Variant {
                            name: name.text.clone(),
                            payload,
                        });
                    }
                    if variants.is_empty() {
                        return Err(Diagnostic::new(
                            enumeration.name.offset,
                            "empty enums are not supported in this slice",
                        ));
                    }
                    Ok(Shape::Enumeration {
                        kind: EnumerationKind::Declared,
                        variants,
                    })
                }
            })();
            self.resolving.pop();
            self.definitions.push(Definition {
                representation: match record {
                    Declaration::Record(record) => record.representation,
                    _ => None,
                },
                key,
                name: format!("{identity}::{name}"),
                shape: result?,
            });
        }
        Ok(Type::Aggregate(key))
    }

    fn record_shape(
        &mut self,
        project: &Project,
        file: usize,
        fields: &[(Token, TypeExpr, Visibility)],
    ) -> Result<Shape> {
        let mut checked: Vec<Field> = Vec::new();
        for (name, expression, visibility) in fields {
            if checked.iter().any(|f| f.name == name.text) {
                return Err(Diagnostic::new(name.offset, "duplicate record field").end(name.end));
            }
            let ty = self.resolve(project, file, expression)?;
            self.value_type(ty, &expression.token)?;
            if let Some(index) = &project.symbols
                && project.sources[file].text.get(name.offset..name.end) == Some(name.text.as_str())
            {
                index.lock().unwrap().define(
                    project,
                    file,
                    name,
                    crate::analysis::SymbolKind::Field,
                    project.display_type(&self.name(ty)),
                );
            }
            checked.push(Field {
                name: name.text.clone(),
                ty,
                visibility: *visibility,
            });
        }
        Ok(Shape::Record {
            local: false,
            file,
            fields: checked,
            resource: false,
        })
    }

    pub fn field(
        &self,
        project: &Project,
        file: usize,
        ty: Type,
        token: &Token,
    ) -> Result<(usize, Type)> {
        let Type::Aggregate(key) = ty else {
            return Err(Diagnostic::new(
                token.offset,
                "field access requires a record or tuple",
            ));
        };
        match self.get(key) {
            Shape::Record {
                file: owner,
                fields,
                ..
            } => {
                let (index, field) = fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.name == token.text)
                    .ok_or_else(|| {
                        Diagnostic::new(token.offset, format!("unknown field '{}'", token.text))
                    })?;
                if (*owner != file
                    && field.visibility == Visibility::Private
                    && !crate::project::paired_unit_test(project, file, *owner))
                    || (project.sources[*owner].module != project.sources[file].module
                        && field.visibility != Visibility::Public)
                {
                    let mut diagnostic = Diagnostic::new(
                        token.offset,
                        "field is not visible: put its unit test in the defining file or its paired _test.zeo file, or expose a public API for integration tests",
                    );
                    if let Some(declaration) = self
                        .definitions
                        .iter()
                        .find(|definition| definition.key == key)
                        .and_then(|definition| definition.name.rsplit("::").next())
                        .and_then(|name| {
                            project.sources[*owner]
                                .unit
                                .records
                                .iter()
                                .find(|record| record.name.text == name)
                        })
                        .and_then(|record| {
                            record
                                .fields
                                .iter()
                                .find(|(name, _, _)| name.text == field.name)
                        })
                    {
                        diagnostic = diagnostic.related(
                            project.sources[*owner]
                                .label(declaration.0.offset, "private field declared here"),
                        );
                    }
                    return Err(diagnostic);
                }
                if project.symbols.is_some()
                    && let Some(definition) = self
                        .definitions
                        .iter()
                        .find(|definition| definition.key == key)
                    && let Some(name) = definition.name.rsplit("::").next()
                    && let Some(record) = project.sources[*owner]
                        .unit
                        .records
                        .iter()
                        .find(|record| record.name.text == name)
                    && let Some((target, _, _)) = record
                        .fields
                        .iter()
                        .find(|(target, _, _)| target.text == field.name)
                {
                    if let Some(builder) = project.sources[*owner]
                        .unit
                        .generated_records
                        .iter()
                        .find(|item| item.name.text == record.name.text)
                    {
                        project
                            .symbols
                            .as_ref()
                            .unwrap()
                            .lock()
                            .unwrap()
                            .generated_reference(project, file, token, *owner, &builder.name);
                    } else {
                        project.record_symbol(
                            file,
                            token,
                            (*owner, target),
                            crate::analysis::SymbolKind::Field,
                            project.display_type(&self.name(field.ty)),
                        );
                    }
                }
                Ok((index, field.ty))
            }
            Shape::Tuple(elements) => {
                let index = token
                    .text
                    .parse::<usize>()
                    .ok()
                    .filter(|&i| i < elements.len())
                    .ok_or_else(|| {
                        Diagnostic::new(token.offset, "tuple field index is out of bounds")
                    })?;
                Ok((index, elements[index]))
            }
            _ => Err(Diagnostic::new(
                token.offset,
                "field access requires a record or tuple",
            )),
        }
    }

    pub fn children(&self, ty: Type) -> (usize, Option<Type>) {
        match ty {
            Type::Aggregate(key) => match self.get(key) {
                Shape::Record { fields, .. } => (fields.len(), None),
                Shape::Tuple(elements) => (elements.len(), None),
                Shape::Array { element, length } => (*length, Some(*element)),
                Shape::Reference { .. }
                | Shape::Enumeration { .. }
                | Shape::Memory(_)
                | Shape::Callback { .. }
                | Shape::View(_)
                | Shape::OwnedView(_)
                | Shape::Closure(_)
                | Shape::Interior(_)
                | Shape::Cancellation(_)
                | Shape::Task { .. }
                | Shape::Object { .. } => (0, None),
            },
            _ => (0, None),
        }
    }

    pub fn contains_result(&self, ty: Type) -> bool {
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Enumeration { kind, variants } => {
                matches!(kind, EnumerationKind::Result)
                    || variants
                        .iter()
                        .any(|v| v.payload.is_some_and(|ty| self.contains_result(ty)))
            }
            Shape::Record { fields, .. } => fields.iter().any(|f| self.contains_result(f.ty)),
            Shape::Tuple(fields) => fields.iter().any(|ty| self.contains_result(*ty)),
            Shape::Array { element, length } => *length > 0 && self.contains_result(*element),
            Shape::Reference { .. }
            | Shape::Memory(_)
            | Shape::Object { .. }
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::Closure(_)
            | Shape::Interior(_)
            | Shape::Cancellation(_)
            | Shape::Task { .. } => false,
        }
    }

    pub fn resource_record_file(&self, ty: Type) -> Option<usize> {
        let Type::Aggregate(key) = ty else {
            return None;
        };
        match self.get(key) {
            Shape::Record {
                file,
                resource: true,
                ..
            } => Some(*file),
            _ => None,
        }
    }

    pub fn has_resource_fields(&self, ty: Type) -> bool {
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Record {
                resource: true,
                fields,
                ..
            } => fields.iter().any(|field| self.owns_resources(field.ty)),
            _ => false,
        }
    }

    pub fn is_resource(&self, ty: Type) -> bool {
        matches!(ty, Type::Aggregate(key) if matches!(self.get(key), Shape::Record { resource: true, .. }))
            || self.owned_view(ty).is_some()
            || self.task(ty).is_some_and(|(kind, _)| {
                !matches!(
                    kind,
                    crate::tasks::Kind::Storage | crate::tasks::Kind::WorkerStorage
                )
            })
            || self
                .closure(ty)
                .is_some_and(|c| c.captures.iter().any(|ty| self.owns_resources(*ty)))
            || self.memory_kind(ty).is_some_and(|kind| kind.owns())
            || self.object_parts(ty).is_some_and(|(kind, _)| kind.owns())
    }

    pub fn owns_resources(&self, ty: Type) -> bool {
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Record {
                resource, fields, ..
            } => *resource || fields.iter().any(|f| self.owns_resources(f.ty)),
            Shape::Tuple(fields) => fields.iter().any(|ty| self.owns_resources(*ty)),
            Shape::Array { element, length } => *length > 0 && self.owns_resources(*element),
            Shape::Enumeration { variants, .. } => variants
                .iter()
                .any(|v| v.payload.is_some_and(|ty| self.owns_resources(ty))),
            Shape::Reference { .. } => false,
            Shape::Interior(_) | Shape::Cancellation(_) => false,
            Shape::Callback { .. } => false,
            Shape::View(_) => false,
            Shape::OwnedView(_) => true,
            Shape::Task { kind, .. } => !matches!(
                *kind,
                crate::tasks::Kind::Storage | crate::tasks::Kind::WorkerStorage
            ),
            Shape::Closure(c) => c.captures.iter().any(|ty| self.owns_resources(*ty)),
            Shape::Memory(kind) => kind.owns(),
            Shape::Object { kind, .. } => kind.owns(),
        }
    }

    pub fn child(&self, ty: Type, index: usize) -> Type {
        let Type::Aggregate(key) = ty else {
            unreachable!()
        };
        match self.get(key) {
            Shape::Record { fields, .. } => fields[index].ty,
            Shape::Tuple(elements) => elements[index],
            Shape::Array { element, .. } => *element,
            Shape::Reference { .. }
            | Shape::Enumeration { .. }
            | Shape::Memory(_)
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::Closure(_)
            | Shape::Interior(_)
            | Shape::Cancellation(_)
            | Shape::Task { .. }
            | Shape::Object { .. } => {
                unreachable!()
            }
        }
    }

    pub fn owner_element(&self, ty: Type, token: &Token) -> Result<()> {
        if self.carries_borrow(ty) || self.contains_result(ty) {
            return Err(Diagnostic::new(
                token.offset,
                "owner slots require a type without borrowed fields or pending Results",
            ));
        }
        Ok(())
    }
}

pub fn literal_length(token: &Token, pointer_bits: u8) -> Result<usize> {
    let integer = crate::arithmetic::integer::Integer {
        signed: false,
        bits: pointer_bits,
        index: true,
    };
    crate::check::integer(&token.text, token.offset, integer)?
        .parse()
        .map_err(|_| {
            Diagnostic::new(
                token.offset,
                "array length must be a nonnegative integer literal",
            )
        })
}

use crate::check::Type;
use crate::syntax::{Diagnostic, Result, Token, Visibility};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Key([u8; 32]);

impl Key {
    pub(crate) fn declared(identity: &str, name: &str) -> Self {
        Self(Sha256::digest(format!("record\0{identity}\0{name}").as_bytes()).into())
    }

    pub fn c_name(self) -> String {
        let mut name = String::with_capacity(9 + self.0.len() * 2);
        name.push_str("zeo_type_");
        for byte in self.0 {
            let _ = write!(name, "{byte:02x}");
        }
        name
    }

    pub(super) fn from_hash(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub(super) fn raw(self) -> [u8; 32] {
        self.0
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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnumerationKind {
    Declared,
    Option,
    Result,
    Allocation,
    Text,
    Cancellation,
    Order,
    Ordering,
    IoError,
    Net,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Shape {
    Interior(crate::interior::Kind),
    Sync(crate::sync::Kind),
    HostOs(crate::host_os::Kind),
    Net(crate::net::Kind),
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
    Map {
        key: Type,
        value: Type,
    },
    Memory(crate::memory::Kind),
    Slice {
        element: Type,
        mutable: bool,
    },
    SmallCString(usize),
    RawPtr(Type),
    Record {
        local: bool,
        file: usize,
        fields: Vec<Field>,
        tuple: bool,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum InstanceArg {
    Type(Type),
    Value(String),
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Types {
    pub definitions: Vec<Definition>,
    #[serde(skip)]
    pub(super) resolving: Vec<Key>,
    #[serde(skip)]
    pub(crate) resolving_closures: Vec<String>,
    #[serde(skip)]
    pub(crate) resolving_tasks: Vec<String>,
    #[serde(skip)]
    pub(crate) abstract_tasks: std::collections::BTreeMap<Key, crate::tasks::Task>,
    #[serde(default)]
    pub(crate) instantiated_from:
        std::collections::BTreeMap<String, (usize, String, Vec<String>, Vec<InstanceArg>)>,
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
                Shape::Sync(kind) => kind.display_name(self),
                Shape::HostOs(kind) => kind.name().into(),
                Shape::Net(kind) => kind.name().into(),
                Shape::Cancellation(kind) => kind.name().into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Cancellation,
                    ..
                } => "Cancelled".into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Order,
                    ..
                } => "Order".into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Ordering,
                    ..
                } => "Ordering".into(),
                Shape::Enumeration {
                    kind: EnumerationKind::IoError,
                    ..
                } => "IoError".into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Text,
                    ..
                } => "TextError".into(),
                Shape::Enumeration {
                    kind: EnumerationKind::Net,
                    ..
                } => "NetError".into(),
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
                Shape::Map { key, value } => {
                    format!("HashMap<{}, {}>", self.name(*key), self.name(*value))
                }
                Shape::Memory(kind) => kind.name().into(),
                Shape::Slice { element, mutable } => format!(
                    "{}<{}>",
                    if *mutable { "SliceMut" } else { "Slice" },
                    self.name(*element)
                ),
                Shape::SmallCString(capacity) => format!("SmallCString<{capacity}>"),
                Shape::RawPtr(element) => format!("RawPtr<{}>", self.name(*element)),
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
                Shape::View(view) => {
                    let mut out = format!(
                        "{}<{}",
                        if view.mutable { "ViewMut" } else { "View" },
                        view.interface
                    );
                    for ty in &view.associated {
                        let _ = write!(out, ", {}", self.name(*ty));
                    }
                    out.push('>');
                    out
                }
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

    pub fn tuple(&mut self, elements: Vec<Type>, token: &Token) -> Result<Type> {
        for &ty in &elements {
            self.value_type(ty, token)?;
        }
        Ok(self.tuple_shape(elements))
    }

    fn tuple_shape(&mut self, elements: Vec<Type>) -> Type {
        let shape = Shape::Tuple(elements);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn array(&mut self, element: Type, length: usize, token: &Token) -> Result<Type> {
        self.value_type(element, token)?;
        let shape = Shape::Array { element, length };
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn reference(&mut self, inner: Type, mutable: bool, token: &Token) -> Result<Type> {
        if !self.slice_parts(inner).is_some_and(|(_, is_mut)| is_mut) {
            self.value_type(inner, token)?;
        }
        let shape = Shape::Reference { inner, mutable };
        Ok(self.insert(&serde_json::to_vec(&shape).unwrap(), shape))
    }

    pub fn u8_type() -> Type {
        Type::Integer(crate::arithmetic::integer::Integer {
            signed: false,
            bits: 8,
            index: false,
        })
    }

    pub fn memory(&mut self, kind: crate::memory::Kind) -> Type {
        let shape = Shape::Memory(kind);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn slice(&mut self, element: Type, mutable: bool) -> Type {
        if element == Self::u8_type() {
            return self.memory(if mutable {
                crate::memory::Kind::SliceMut
            } else {
                crate::memory::Kind::Slice
            });
        }
        let shape = Shape::Slice { element, mutable };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn slice_parts(&self, ty: Type) -> Option<(Type, bool)> {
        let Type::Aggregate(key) = ty else {
            return None;
        };
        match self.get(key) {
            Shape::Memory(crate::memory::Kind::Slice) => Some((Self::u8_type(), false)),
            Shape::Memory(crate::memory::Kind::SliceMut) => Some((Self::u8_type(), true)),
            Shape::Slice { element, mutable } => Some((*element, *mutable)),
            _ => None,
        }
    }

    pub fn raw_ptr(&mut self, element: Type) -> Type {
        let shape = Shape::RawPtr(element);
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn raw_ptr_element(&self, ty: Type) -> Option<Type> {
        if let Type::Aggregate(key) = ty
            && let Shape::RawPtr(element) = self.get(key)
        {
            Some(*element)
        } else {
            None
        }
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

    pub fn map(&mut self, key: Type, value: Type) -> Type {
        let shape = Shape::Map { key, value };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn map_parts(&self, ty: Type) -> Option<(Type, Type)> {
        if let Type::Aggregate(key) = ty
            && let Shape::Map { key, value } = self.get(key)
        {
            Some((*key, *value))
        } else {
            None
        }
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

    pub fn order(&mut self) -> Type {
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Order,
            variants: ["Less", "Equal", "Greater"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    payload: None,
                })
                .collect(),
        };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn ordering(&mut self) -> Type {
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Ordering,
            variants: ["Relaxed", "Acquire", "Release", "AcqRel", "SeqCst"]
                .into_iter()
                .map(|name| Variant {
                    name: name.into(),
                    payload: None,
                })
                .collect(),
        };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub fn io_error(&mut self) -> Type {
        let shape = Shape::Enumeration {
            kind: EnumerationKind::IoError,
            variants: [
                "NotFound",
                "PermissionDenied",
                "AlreadyExists",
                "InvalidInput",
                "UnexpectedEof",
                "BrokenPipe",
                "Other",
            ]
            .into_iter()
            .map(|name| Variant {
                name: name.into(),
                payload: None,
            })
            .collect(),
        };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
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

    pub fn net_error(&mut self) -> Type {
        let shape = Shape::Enumeration {
            kind: EnumerationKind::Net,
            variants: [
                "WouldBlock",
                "ConnectionRefused",
                "TimedOut",
                "InvalidAddress",
                "IoError",
            ]
            .into_iter()
            .map(|name| Variant {
                name: name.into(),
                payload: None,
            })
            .collect(),
        };
        self.insert(&serde_json::to_vec(&shape).unwrap(), shape)
    }

    pub(super) fn variant_tuple(&mut self, elements: Vec<Type>, token: &Token) -> Result<Type> {
        for &ty in &elements {
            if !self.is_reference(ty) {
                self.value_type(ty, token)?;
            }
        }
        Ok(self.tuple_shape(elements))
    }

    pub fn optional(&mut self, element: Type, token: &Token) -> Result<Type> {
        let payload = self.variant_tuple(vec![element], token)?;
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

    pub fn find_optional(&self, element: Type) -> Option<Type> {
        self.definitions.iter().find_map(|definition| {
            if let Shape::Enumeration {
                kind: EnumerationKind::Option,
                variants,
            } = &definition.shape
                && self.variant_value(&variants[1]) == element
            {
                Some(Type::Aggregate(definition.key))
            } else {
                None
            }
        })
    }

    pub fn find_reference(&self, inner: Type, mutable: bool) -> Option<Type> {
        self.definitions.iter().find_map(|definition| {
            matches!(
                definition.shape,
                Shape::Reference {
                    inner: found,
                    mutable: found_mut,
                } if found == inner && found_mut == mutable
            )
            .then_some(Type::Aggregate(definition.key))
        })
    }

    pub fn option_parts(&self, ty: Type) -> Option<Type> {
        if let Type::Aggregate(key) = ty
            && let Shape::Enumeration {
                kind: EnumerationKind::Option,
                variants,
            } = self.get(key)
        {
            Some(self.variant_value(&variants[1]))
        } else {
            None
        }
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
            } else {
                Some(self.variant_tuple(vec![ty], token)?)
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

    pub fn find_result(&self, success: Type, error: Type) -> Option<Type> {
        self.definitions.iter().find_map(|definition| {
            let ty = Type::Aggregate(definition.key);
            (self.result_parts(ty) == Some((success, error))).then_some(ty)
        })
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
            Shape::Reference { .. }
            | Shape::Slice { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::SmallCString(_) => true,
            Shape::Sync(kind) => matches!(
                kind,
                crate::sync::Kind::MutexGuard(_)
                    | crate::sync::Kind::RwReadGuard(_)
                    | crate::sync::Kind::RwWriteGuard(_)
                    | crate::sync::Kind::SpinGuard(_)
                    | crate::sync::Kind::ScopedThread(_)
            ),
            Shape::Interior(_)
            | Shape::HostOs(_)
            | Shape::Net(_)
            | Shape::Callback { .. }
            | Shape::RawPtr(_)
            | Shape::Map { .. } => false,
            Shape::Cancellation(kind) => *kind == crate::cancellation::Kind::Token,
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
            Shape::Reference { mutable, .. } | Shape::Slice { mutable, .. } => *mutable,
            Shape::View(view) => view.mutable,
            Shape::Memory(kind) => matches!(
                kind,
                crate::memory::Kind::SliceMut | crate::memory::Kind::LeaseMut
            ),
            Shape::Record { fields, .. } => fields
                .iter()
                .any(|field| self.exclusive_reference(field.ty)),
            Shape::Tuple(fields) => fields.iter().any(|ty| self.exclusive_reference(*ty)),
            Shape::Array { element, length } => *length > 0 && self.exclusive_reference(*element),
            Shape::Enumeration { variants, .. } => variants.iter().any(|variant| {
                variant
                    .payload
                    .is_some_and(|ty| self.exclusive_reference(ty))
            }),
            _ => false,
        }
    }

    pub(crate) fn small_c_string(&mut self, capacity: usize, token: &Token) -> Result<Type> {
        if capacity == 0 {
            return Err(Diagnostic::new(
                token.offset,
                "SmallCString capacity must be at least 1",
            ));
        }
        Ok(self.insert(
            format!("small_c_string:{capacity}").as_bytes(),
            Shape::SmallCString(capacity),
        ))
    }

    pub(crate) fn small_c_string_capacity(&self, ty: Type) -> Option<usize> {
        if let Type::Aggregate(key) = ty
            && let Shape::SmallCString(capacity) = self.get(key)
        {
            Some(*capacity)
        } else {
            None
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
        if ty == Type::Void || self.is_reference(ty) {
            return Err(Diagnostic::new(
                token.offset,
                "aggregate elements require sized values; storing references is not supported yet",
            )
            .end(token.end));
        }
        Ok(())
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
                | Shape::Slice { .. }
                | Shape::RawPtr(_)
                | Shape::Callback { .. }
                | Shape::View(_)
                | Shape::OwnedView(_)
                | Shape::Closure(_)
                | Shape::Interior(_)
                | Shape::Sync(_)
                | Shape::HostOs(_)
                | Shape::Net(_)
                | Shape::Cancellation(_)
                | Shape::Task { .. }
                | Shape::Object { .. }
                | Shape::SmallCString(_)
                | Shape::Map { .. } => (0, None),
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
            | Shape::Slice { .. }
            | Shape::RawPtr(_)
            | Shape::Object { .. }
            | Shape::SmallCString(_)
            | Shape::Map { .. }
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::Closure(_)
            | Shape::Interior(_)
            | Shape::Sync(_)
            | Shape::HostOs(_)
            | Shape::Net(_)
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
            || self
                .memory_kind(ty)
                .is_some_and(super::super::memory::Kind::owns)
            || self.small_c_string_capacity(ty).is_some()
            || self.object_parts(ty).is_some_and(|(kind, _)| kind.owns())
            || self.map_parts(ty).is_some()
            || self.sync_kind(ty).is_some_and(|kind| match kind {
                crate::sync::Kind::SpinLock(inner) => self.owns_resources(inner),
                _ => true,
            })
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
            Shape::Reference { .. }
            | Shape::Interior(_)
            | Shape::Cancellation(_)
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::Slice { .. }
            | Shape::RawPtr(_) => false,
            Shape::Sync(crate::sync::Kind::SpinLock(inner)) => self.owns_resources(*inner),
            Shape::Sync(_)
            | Shape::HostOs(_)
            | Shape::Net(_)
            | Shape::OwnedView(_)
            | Shape::Map { .. }
            | Shape::SmallCString(_) => true,
            Shape::Task { kind, .. } => !matches!(
                *kind,
                crate::tasks::Kind::Storage | crate::tasks::Kind::WorkerStorage
            ),
            Shape::Closure(c) => c.captures.iter().any(|ty| self.owns_resources(*ty)),
            Shape::Memory(kind) => kind.owns(),
            Shape::Object { kind, .. } => kind.owns(),
        }
    }

    pub fn owns_borrowed_resource(&self, ty: Type) -> bool {
        let Type::Aggregate(key) = ty else {
            return false;
        };
        match self.get(key) {
            Shape::Record {
                resource, fields, ..
            } => {
                (*resource && self.carries_borrow(ty))
                    || fields
                        .iter()
                        .any(|field| self.owns_borrowed_resource(field.ty))
            }
            Shape::Tuple(fields) => fields.iter().any(|ty| self.owns_borrowed_resource(*ty)),
            Shape::Array { element, length } => {
                *length > 0 && self.owns_borrowed_resource(*element)
            }
            Shape::Enumeration { variants, .. } => variants.iter().any(|variant| {
                variant
                    .payload
                    .is_some_and(|ty| self.owns_borrowed_resource(ty))
            }),
            Shape::Closure(closure) => closure
                .captures
                .iter()
                .any(|ty| self.owns_borrowed_resource(*ty)),
            Shape::Memory(kind) => kind.owns() && kind.borrows(),
            Shape::Object { kind, .. } => kind.owns(),
            Shape::Sync(kind) => matches!(
                kind,
                crate::sync::Kind::MutexGuard(_)
                    | crate::sync::Kind::RwReadGuard(_)
                    | crate::sync::Kind::RwWriteGuard(_)
                    | crate::sync::Kind::SpinGuard(_)
                    | crate::sync::Kind::ScopedThread(_)
            ),
            Shape::OwnedView(_) | Shape::SmallCString(_) => true,
            Shape::Task { .. } => self.owns_resources(ty) && self.carries_borrow(ty),
            Shape::Reference { .. }
            | Shape::Interior(_)
            | Shape::HostOs(_)
            | Shape::Net(_)
            | Shape::Map { .. }
            | Shape::Cancellation(_)
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::Slice { .. }
            | Shape::RawPtr(_) => false,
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
            | Shape::Slice { .. }
            | Shape::RawPtr(_)
            | Shape::Callback { .. }
            | Shape::View(_)
            | Shape::OwnedView(_)
            | Shape::Closure(_)
            | Shape::Interior(_)
            | Shape::Sync(_)
            | Shape::HostOs(_)
            | Shape::Net(_)
            | Shape::Cancellation(_)
            | Shape::Task { .. }
            | Shape::Object { .. }
            | Shape::SmallCString(_)
            | Shape::Map { .. } => {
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

    pub fn is_transparent(&self, ty: Type) -> bool {
        self.representation(ty).is_some_and(|r| r.transparent)
    }

    pub fn is_builtin_unit_enum(&self, ty: Type) -> Option<EnumerationKind> {
        let Type::Aggregate(key) = ty else {
            return None;
        };
        let Shape::Enumeration { kind, .. } = self.get(key) else {
            return None;
        };
        matches!(
            kind,
            EnumerationKind::Order
                | EnumerationKind::Ordering
                | EnumerationKind::Allocation
                | EnumerationKind::Text
                | EnumerationKind::Cancellation
                | EnumerationKind::IoError
                | EnumerationKind::Net
        )
        .then(|| kind.clone())
    }

    pub fn map_key_base(&self, mut key: Type) -> Option<Type> {
        let mut depth = 0usize;
        loop {
            if matches!(key, Type::Bool | Type::Integer(_))
                || self.memory_kind(key) == Some(crate::memory::Kind::Text)
                || (depth == 0 && self.memory_kind(key) == Some(crate::memory::Kind::String))
            {
                return Some(key);
            }
            let Type::Aggregate(agg) = key else {
                return None;
            };
            let Shape::Record {
                fields,
                resource: false,
                ..
            } = self.get(agg)
            else {
                return None;
            };
            if fields.len() != 1 {
                return None;
            }
            key = fields[0].ty;
            depth += 1;
        }
    }

    pub fn validate_map_key(&self, key: Type, token: &Token) -> Result<()> {
        if self.map_key_base(key).is_none() {
            return Err(Diagnostic::new(
                token.offset,
                "HashMap keys must be an integer, bool, Text, OwnedString, or a single-field non-resource wrapper around one",
            ));
        }
        Ok(())
    }
}

use super::{
    Failure, FieldEntry, FunctionEntry, LocalBorrow, NAMESPACE, Parameter, Program, Project,
    Selector, TypeEntry, TypeRef, TypeShape, VariantEntry, declaration_name, emit, integer, locate,
    logical_source, span,
};
use crate::aggregate::{Definition, EnumerationKind, Key, Shape};
use crate::check::{
    Arm, ExprBlock, Expression, ExpressionKind as E, ReturnMode, Statement as S, Type,
    VerificationBarrier,
};
use crate::syntax::{self, Visibility};
use std::collections::{BTreeMap, BTreeSet};

mod borrows;
mod sequences;
use sequences::ArrayAccesses;

#[derive(Clone, Copy)]
pub(super) struct Origin<'a> {
    pub file: usize,
    pub token: &'a syntax::Token,
}

impl Origin<'_> {
    fn selector(self, project: &Project) -> Selector {
        Selector::new(
            logical_source(&project.sources[self.file]),
            &self.token.text,
        )
    }
}

pub(super) struct Closure<'a> {
    pub project: &'a Project,
    pub program: &'a Program,
    pub functions: Vec<usize>,
    pub types: Vec<Key>,
    pub recursive_calls: BTreeMap<usize, BTreeSet<usize>>,
    local_borrows: BTreeMap<usize, BTreeMap<usize, LocalBorrow>>,
    borrowed_owners: BTreeMap<usize, BTreeSet<usize>>,
    definitions: BTreeMap<Key, &'a Definition>,
    declarations: BTreeMap<(usize, usize), &'a syntax::Function>,
    type_origins: BTreeMap<Key, Origin<'a>>,
    payloads: BTreeMap<Key, Origin<'a>>,
    active_calls: Vec<usize>,
    active_types: Vec<Key>,
    visited_calls: BTreeSet<usize>,
    visited_types: BTreeSet<Key>,
    array_accesses: ArrayAccesses,
    at: usize,
}

impl<'a> Closure<'a> {
    pub fn resolve(
        project: &'a Project,
        program: &'a Program,
        roots: &[Selector],
    ) -> Result<Self, Failure> {
        let mut definitions = BTreeMap::new();
        for definition in &program.types.definitions {
            if definitions.insert(definition.key, definition).is_some() {
                return Err(format!(
                    "duplicate checked type identity {}",
                    definition.key.c_name()
                )
                .into());
            }
        }
        let mut this = Self {
            project,
            program,
            functions: Vec::new(),
            types: Vec::new(),
            recursive_calls: BTreeMap::new(),
            local_borrows: BTreeMap::new(),
            borrowed_owners: BTreeMap::new(),
            definitions,
            declarations: BTreeMap::new(),
            type_origins: BTreeMap::new(),
            payloads: BTreeMap::new(),
            active_calls: Vec::new(),
            active_types: Vec::new(),
            visited_calls: BTreeSet::new(),
            visited_types: BTreeSet::new(),
            array_accesses: ArrayAccesses::default(),
            at: 0,
        };
        let mut sources = BTreeSet::new();
        for (file, source) in project.sources.iter().enumerate() {
            if !sources.insert(logical_source(source)) {
                return Err(format!("ambiguous logical source '{}'", source.logical).into());
            }
            for decl in &source.unit.functions {
                this.declarations.insert((file, decl.name.offset), decl);
            }
            let types = source
                .unit
                .records
                .iter()
                .filter(|decl| decl.generics.is_empty() && decl.lifetimes.is_empty())
                .map(|decl| (&decl.name, decl.visibility))
                .chain(
                    source
                        .unit
                        .enumerations
                        .iter()
                        .filter(|decl| decl.generics.is_empty() && decl.lifetimes.is_empty())
                        .map(|decl| (&decl.name, decl.visibility)),
                );
            for (token, visibility) in types {
                let identity = if visibility == Visibility::Private {
                    &source.logical
                } else {
                    &source.module
                };
                let key = Key::declared(identity, &token.text);
                if this
                    .type_origins
                    .insert(key, Origin { file, token })
                    .is_some()
                {
                    return Err(locate(
                        project,
                        file,
                        token.offset,
                        format!("ambiguous checked type identity for '{}'", token.text),
                    ));
                }
            }
        }
        for root in roots {
            let index = this.root(root)?;
            this.visit_function(index)?;
        }
        Ok(this)
    }

    fn root(&self, selector: &Selector) -> Result<usize, Failure> {
        let missing = || {
            format!(
                "no Zeo declaration matches {}#{}",
                selector.source, selector.declaration
            )
        };
        let (file, source) = self
            .project
            .sources
            .iter()
            .enumerate()
            .find(|(_, source)| logical_source(source) == selector.source)
            .ok_or_else(missing)?;
        let mut declarations = source
            .unit
            .functions
            .iter()
            .filter(|decl| decl.name.text == selector.declaration);
        let decl = declarations.next().ok_or_else(missing)?;
        let fail = |reason: &str| {
            locate(
                self.project,
                file,
                decl.name.offset,
                format!(
                    "cannot export {}#{}: {reason}",
                    selector.source, selector.declaration
                ),
            )
        };
        if declarations.next().is_some() {
            return Err(fail("ambiguous declaration selector"));
        }
        if decl.boundary.is_some() {
            return Err(fail("foreign function boundaries are unsupported"));
        }
        if !decl.generics.is_empty() || decl.generator.is_some() || decl.signature_only {
            return Err(fail("expected a plain source-defined function with a body"));
        }
        let mut functions = self
            .program
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.file == file && f.offset == decl.name.offset);
        let (index, _) = functions
            .next()
            .ok_or_else(|| fail("no resolved checked body"))?;
        if functions.next().is_some() {
            return Err(fail("ambiguous checked body"));
        }
        Ok(index)
    }

    pub fn function_origin(&self, index: usize) -> Option<Origin<'a>> {
        let f = self.program.functions.get(index)?;
        let decl = self.declarations.get(&(f.file, f.offset))?;
        Some(Origin {
            file: f.file,
            token: &decl.name,
        })
    }

    fn checked_name(&self, index: usize) -> String {
        if let Some(origin) = self.function_origin(index) {
            let selector = origin.selector(self.project);
            return format!("{}#{}", selector.source, selector.declaration);
        }
        self.program.functions.get(index).map_or_else(
            || format!("checked function #{index}"),
            |f| {
                format!(
                    "{}#{}",
                    self.project
                        .sources
                        .get(f.file)
                        .map_or("<unknown>", logical_source),
                    f.symbol
                )
            },
        )
    }

    fn error(&self, message: impl std::fmt::Display) -> Failure {
        let Some(&index) = self.active_calls.last() else {
            return format!("Lean export: {message}").into();
        };
        let f = &self.program.functions[index];
        let mut error = locate(
            self.project,
            f.file,
            self.at,
            format!("Lean export: {message}"),
        );
        if self.active_calls.len() > 1 {
            let chain = self
                .active_calls
                .iter()
                .map(|&i| self.checked_name(i))
                .collect::<Vec<_>>();
            error.diagnostics[0]
                .notes
                .push(format!("reachable from {}", chain.join(" -> ")));
        }
        if !self.active_types.is_empty() {
            let chain = self
                .active_types
                .iter()
                .map(|key| self.definitions[key].name.as_str())
                .collect::<Vec<_>>();
            error.diagnostics[0]
                .notes
                .push(format!("through checked types {}", chain.join(" -> ")));
        }
        error
    }

    fn visit_function(&mut self, index: usize) -> Result<(), Failure> {
        if self.visited_calls.contains(&index) {
            return Ok(());
        }
        let Some(f) = self.program.functions.get(index) else {
            return Err(self.error(format!("unresolved checked call target #{index}")));
        };
        if self.active_calls.contains(&index) {
            let chain = self
                .active_calls
                .iter()
                .copied()
                .chain([index])
                .map(|i| self.checked_name(i))
                .collect::<Vec<_>>();
            return Err(self.error(format!(
                "unsupported mutual recursion in recursive call cycle {}",
                chain.join(" -> ")
            )));
        }
        self.active_calls.push(index);
        let previous = std::mem::replace(&mut self.at, f.offset);
        let origin = self.function_origin(index);
        if f.boundary.is_some() {
            return Err(self.error("foreign function boundaries are unsupported"));
        }
        if f.task.is_some()
            || f.specialization
            || f.generated
            || origin.is_none()
            || self
                .project
                .sources
                .get(f.file)
                .is_none_or(|source| source.wit_generated || source.cpp_generated)
        {
            return Err(self.error("expected a plain source-defined synchronous function; task, generated, specialized and unresolved bodies are unsupported"));
        }
        let decl = self.declarations[&(f.file, f.offset)];
        if decl.unsafe_call {
            return Err(self.error("unsafe functions and calls are unsupported"));
        }
        if decl.signature_only
            || decl.asynchronous
            || decl.generator.is_some()
            || !decl.generics.is_empty()
        {
            return Err(
                self.error("expected a plain source-defined synchronous function with a body")
            );
        }
        if f.result != Type::Void && f.body.is_empty() {
            return Err(self.error("missing checked function body"));
        }
        for &(_, ty) in &f.parameters {
            self.visit_value_type(ty)?;
        }
        self.visit_type(f.result)?;
        let caller_accesses = std::mem::take(&mut self.array_accesses);
        let body = S::reachable_prefix(&f.body);
        if let Some((before, condition, loop_body, after)) = emit::split_loop(body) {
            self.statements(before)?;
            self.expression(condition)?;
            self.statements(loop_body)?;
            self.statements(after)?;
        } else {
            self.statements(body)?;
        }
        self.check_array_accesses()?;
        if self.local_borrows.contains_key(&index)
            && (emit::split_loop(body).is_some() || self.recursive_calls.contains_key(&index))
        {
            return Err(self.error("local borrows in loop or recursive functions are unsupported"));
        }
        self.array_accesses = caller_accesses;
        self.at = previous;
        self.active_calls.pop();
        self.functions.push(index);
        self.visited_calls.insert(index);
        Ok(())
    }

    pub fn function_name(&self, index: usize) -> String {
        declaration_name(
            "fn",
            &self
                .function_origin(index)
                .expect("resolved function")
                .selector(self.project),
        )
    }

    pub fn shape(&self, ty: Type) -> Option<&'a Shape> {
        if let Type::Aggregate(key) = ty {
            self.definitions.get(&key).map(|def| &def.shape)
        } else {
            None
        }
    }

    pub fn fields(&self, ty: Type) -> Option<Vec<Type>> {
        match self.shape(ty)? {
            Shape::Record { fields, .. } => Some(fields.iter().map(|field| field.ty).collect()),
            Shape::Tuple(fields) => Some(fields.clone()),
            _ => None,
        }
    }

    pub fn option_element(&self, ty: Type) -> Option<Type> {
        if let Some(Shape::Enumeration {
            kind: EnumerationKind::Option,
            variants,
        }) = self.shape(ty)
            && let [none, some] = variants.as_slice()
            && none.payload.is_none()
            && let Some(payload) = some.payload
            && let Some(Shape::Tuple(fields)) = self.shape(payload)
            && let [ty] = fields.as_slice()
        {
            Some(*ty)
        } else {
            None
        }
    }

    fn visit_type(&mut self, ty: Type) -> Result<(), Failure> {
        let key = match ty {
            Type::Bool
            | Type::Void
            | Type::Integer(crate::arithmetic::integer::Integer {
                index: false,
                bits: 1..=128,
                ..
            }) => return Ok(()),
            Type::Integer(_) if self.is_size(ty) => return Ok(()),
            Type::Integer(_) | Type::Float(_) => {
                return Err(self.error(format!(
                    "unsupported type '{}'; use bool or a fixed-width integer",
                    ty.name()
                )));
            }
            Type::Aggregate(key) => key,
        };
        if self.slice_element(ty).is_some() {
            return Err(self.error(
                "read-only slices are supported as direct parameters and local values only",
            ));
        }
        self.visit_aggregate(key, None)
    }

    fn visit_aggregate(&mut self, key: Key, payload: Option<Origin<'a>>) -> Result<(), Failure> {
        let definition = self
            .definitions
            .get(&key)
            .ok_or_else(|| self.error(format!("unresolved checked type {}", key.c_name())))?;
        let origin = self.type_origins.get(&key).copied();
        let option = self.option_element(Type::Aggregate(key));
        let array = self.array_parts(Type::Aggregate(key));
        if definition.representation.is_some() {
            return Err(self.error(format!(
                "representation attributes on '{}' are unsupported",
                definition.name
            )));
        }
        if origin.is_none() && payload.is_none() && option.is_none() && array.is_none() {
            return Err(self.error(format!(
                "unsupported type '{}'; expected a plain declared struct, enum or built-in Option",
                definition.name
            )));
        }
        if self.active_types.contains(&key) {
            return Err(self.error(format!("recursive value type '{}'", definition.name)));
        }
        if self.visited_types.contains(&key) {
            return Ok(());
        }
        self.active_types.push(key);
        if let Some(element) = option {
            self.visit_type(element)?;
        } else if let Some((element, _)) = array {
            self.visit_type(element)?;
        } else {
            match (&definition.shape, origin, payload) {
                (
                    Shape::Record {
                        resource: false, ..
                    },
                    Some(_),
                    None,
                )
                | (
                    Shape::Record {
                        resource: false, ..
                    }
                    | Shape::Tuple(_),
                    None,
                    Some(_),
                ) => {
                    for field in self
                        .fields(Type::Aggregate(key))
                        .expect("record or payload fields")
                    {
                        self.visit_type(field)?;
                    }
                }
                (
                    Shape::Enumeration {
                        kind: EnumerationKind::Declared,
                        variants,
                    },
                    Some(origin),
                    None,
                ) => {
                    for variant in variants {
                        match variant.payload {
                            Some(Type::Aggregate(payload)) => {
                                self.visit_aggregate(payload, Some(origin))?;
                            }
                            Some(_) => return Err(self.error("unresolved enum payload shape")),
                            None => {}
                        }
                    }
                }
                _ => return Err(self.error(format!("unsupported shape for '{}'", definition.name))),
            }
        }
        if let Some(payload) = payload {
            self.payloads.insert(key, payload);
        }
        self.types.push(key);
        self.visited_types.insert(key);
        self.active_types.pop();
        Ok(())
    }

    pub fn type_ref(&self, ty: Type) -> TypeRef {
        let (zeo, lean) = match ty {
            Type::Bool => ("bool".into(), "Bool".into()),
            Type::Void => ("void".into(), "Unit".into()),
            Type::Integer(integer) => (
                integer.name(),
                format!("(Zeo.Word {})", integer::int_type(integer)),
            ),
            Type::Aggregate(key) => {
                if let Some(element) = self.option_element(ty) {
                    let element = self.type_ref(element);
                    (
                        format!("Option<{}>", element.zeo),
                        format!("(Option {})", element.lean),
                    )
                } else if let Some((element, length)) = self.array_parts(ty) {
                    let element = self.type_ref(element);
                    (
                        format!("[{}; {length}]", element.zeo),
                        format!("(Zeo.FixedArray {} {length})", element.lean),
                    )
                } else if let Some(element) = self.slice_element(ty) {
                    let element = self.type_ref(element);
                    (
                        format!("Slice<{}>", element.zeo),
                        format!(
                            "(Zeo.ReadOnlySlice {} {})",
                            element.lean, self.project.settings.pointer_bits
                        ),
                    )
                } else if let Some(origin) = self.type_origins.get(&key) {
                    let selector = origin.selector(self.project);
                    (
                        format!("{}#{}", selector.source, selector.declaration),
                        declaration_name("type", &selector),
                    )
                } else {
                    let identity = key.c_name();
                    (identity.clone(), format!("{NAMESPACE}.payload_{identity}"))
                }
            }
            Type::Float(_) => unreachable!("export closure eliminates floating types"),
        };
        TypeRef { zeo, lean }
    }

    pub fn function_entries(&self) -> Vec<FunctionEntry> {
        self.functions
            .iter()
            .map(|&index| {
                let f = &self.program.functions[index];
                let origin = self.function_origin(index).expect("resolved function");
                let d = self.declarations[&(origin.file, origin.token.offset)];
                FunctionEntry {
                    selector: origin.selector(self.project),
                    span: span(self.project, origin.file, origin.token),
                    checked_index: index,
                    checked_symbol: f.symbol.clone(),
                    lean_name: self.function_name(index),
                    parameters: f
                        .parameters
                        .iter()
                        .zip(&d.parameters)
                        .map(|(&(binding, ty), (name, _))| Parameter {
                            name: name.text.clone(),
                            binding,
                            ty: self.type_ref(ty),
                        })
                        .collect(),
                    result: self.type_ref(f.result),
                    while_loop: None,
                    recursion: self.recursive_calls.get(&index).map(|calls| super::RecursionEntry {
                        call_offsets: calls.iter().copied().collect(),
                        stack_assumption: "native execution requires enough stack for all active calls",
                    }),
                    local_borrows: self.local_borrows.get(&index)
                        .map(|loans| loans.values().copied().collect()).unwrap_or_default(),
                }
            })
            .collect()
    }

    pub fn type_entries(&self) -> Vec<TypeEntry> {
        self.types
            .iter()
            .map(|&key| {
                let ty = Type::Aggregate(key);
                let origin = self
                    .type_origins
                    .get(&key)
                    .or_else(|| self.payloads.get(&key));
                let fields = |names: Vec<String>, types: Vec<Type>| {
                    names
                        .into_iter()
                        .zip(types)
                        .enumerate()
                        .map(|(i, (name, ty))| FieldEntry {
                            name,
                            lean_name: format!("field_{i}"),
                            ty: self.type_ref(ty),
                        })
                        .collect()
                };
                let shape = match &self.definitions[&key].shape {
                    Shape::Record { fields: record, .. } => {
                        let fields = fields(
                            record.iter().map(|f| f.name.clone()).collect(),
                            record.iter().map(|f| f.ty).collect(),
                        );
                        if self.payloads.contains_key(&key) {
                            TypeShape::VariantPayload { fields }
                        } else {
                            TypeShape::Record { fields }
                        }
                    }
                    Shape::Tuple(tuple) => TypeShape::VariantPayload {
                        fields: fields(
                            (0..tuple.len()).map(|i| i.to_string()).collect(),
                            tuple.clone(),
                        ),
                    },
                    Shape::Enumeration {
                        kind: EnumerationKind::Declared,
                        variants,
                    } => TypeShape::Enum {
                        variants: variants
                            .iter()
                            .enumerate()
                            .map(|(i, variant)| VariantEntry {
                                name: variant.name.clone(),
                                lean_name: format!("variant_{i}"),
                                payload: variant.payload.map(|ty| self.type_ref(ty)),
                            })
                            .collect(),
                    },
                    Shape::Enumeration {
                        kind: EnumerationKind::Option,
                        ..
                    } => TypeShape::Option {
                        element: self.type_ref(self.option_element(ty).expect("resolved Option")),
                    },
                    Shape::Array { element, length } => TypeShape::Array {
                        element: self.type_ref(*element),
                        length: *length,
                    },
                    _ if self.slice_element(ty).is_some() => TypeShape::ReadOnlySlice {
                        element: self.type_ref(self.slice_element(ty).expect("resolved slice")),
                        input_assumption: "The caller supplies a valid view of initialized storage that remains live and unchanged throughout the call.",
                    },
                    _ => unreachable!("validated shape"),
                };
                TypeEntry {
                    checked_key: key.c_name(),
                    ty: self.type_ref(ty),
                    span: origin.map(|o| span(self.project, o.file, o.token)),
                    shape,
                }
            })
            .collect()
    }
}

impl Closure<'_> {
    fn statements(&mut self, body: &[S]) -> Result<(), Failure> {
        for stmt in S::reachable_prefix(body) {
            match stmt {
                S::Local(id, value) if self.reference_parts(value.ty).is_some() => {
                    self.borrow_binding(*id, value)?;
                }
                S::Local(_, value) | S::Expression(value) => self.expression(value)?,
                S::Uninitialized(_, ty) => self.visit_value_type(*ty)?,
                S::Return {
                    value,
                    cleanup,
                    mode,
                } => {
                    if *mode != ReturnMode::Ordinary {
                        return Err(self.error("tail-return directives are unsupported"));
                    }
                    self.cleanup(&cleanup.normal)?;
                    self.cleanup(&cleanup.error)?;
                    if let Some(value) = value {
                        self.expression(value)?;
                    }
                }
                S::If(condition, yes, no) => {
                    self.expression(condition)?;
                    self.statements(yes)?;
                    self.statements(no)?;
                }
                S::Block(block) => self.statements(block)?,
                S::Match {
                    dispatch,
                    value,
                    arms,
                    ..
                } => {
                    if *dispatch {
                        return Err(self.error("dispatch match is unsupported"));
                    }
                    self.match_arms(value, arms)?;
                }
                S::While { condition, .. } => {
                    self.at = condition.source_offset.unwrap_or(self.at);
                    return Err(
                        self.error("only one top-level while loop is supported per law root")
                    );
                }
                S::For { start, .. } => {
                    self.at = start.source_offset.unwrap_or(self.at);
                    return Err(self.error("for loops are unsupported"));
                }
                S::Break(_) | S::Continue(_) => {
                    return Err(self.error("break and continue are unsupported in verified loops"));
                }
                S::Unsafe(_) => return Err(self.error("unsafe blocks are unsupported")),
                S::VerificationBarrier(reason, offset) => {
                    self.at = *offset;
                    return Err(self.error(match reason {
                        VerificationBarrier::Defer => "defer and errdefer are unsupported",
                        VerificationBarrier::Dispatch => "dispatch match is unsupported",
                        VerificationBarrier::TailReturn => "tail-return directives are unsupported",
                        VerificationBarrier::LoopControl => {
                            "break and continue are unsupported in verified loops"
                        }
                    }));
                }
            }
        }
        Ok(())
    }

    fn cleanup(&self, cleanup: &[S]) -> Result<(), Failure> {
        if cleanup.is_empty() {
            Ok(())
        } else {
            Err(self.error("scope or exit cleanup is unsupported"))
        }
    }

    fn block(&mut self, block: &ExprBlock) -> Result<(), Failure> {
        self.statements(&block.statements)?;
        if let Some(tail) = &block.tail {
            self.expression(tail)?;
        }
        self.cleanup(&block.cleanup)
    }

    fn match_arms(&mut self, value: &Expression, arms: &[Arm]) -> Result<(), Failure> {
        self.expression(value)?;
        let variants = match self.shape(value.ty) {
            Some(Shape::Enumeration { variants, .. }) => Some(variants),
            None if matches!(value.ty, Type::Integer(_)) => None,
            _ => {
                return Err(
                    self.error("match requires a supported enum, Option or fixed-width integer")
                );
            }
        };
        for arm in arms {
            let payload = if let Some(tag) = arm.tag {
                variants
                    .and_then(|variants| variants.get(tag))
                    .ok_or_else(|| self.error("unresolved match variant"))?
                    .payload
            } else {
                None
            };
            if let Some(literal) = &arm.literal {
                if variants.is_some() {
                    return Err(self.error("integer pattern requires an integer scrutinee"));
                }
                self.literal(literal)?;
            }
            let fields = payload.and_then(|ty| self.fields(ty)).unwrap_or_default();
            for &(_, index, ty) in &arm.bindings {
                self.visit_type(ty)?;
                if fields.get(index) != Some(&ty) {
                    return Err(self.error("unresolved match payload binding"));
                }
            }
            if let Some(guard) = &arm.guard {
                self.expression(guard)?;
            }
            self.statements(&arm.body)?;
            if let Some(tail) = &arm.tail {
                self.expression(tail)?;
            }
            self.cleanup(&arm.cleanup)?;
        }
        Ok(())
    }

    fn expression(&mut self, value: &Expression) -> Result<(), Failure> {
        let previous = self.at;
        self.at = value.source_offset.unwrap_or(previous);
        self.visit_value_type(value.ty)?;
        self.expression_kind(value)?;
        self.at = previous;
        Ok(())
    }

    fn expression_kind(&mut self, value: &Expression) -> Result<(), Failure> {
        match &value.kind {
            E::Integer(literal) => self.literal(literal)?,
            E::Bool(_) | E::Void | E::Local(_) => {}
            E::Not(inner) | E::Discard(inner) => self.expression(inner)?,
            E::Unary(op, inner) => {
                self.expression(inner)?;
                if !matches!(op.as_str(), "-" | "~") || !matches!(inner.ty, Type::Integer(_)) {
                    return Err(self.error(format!("unsupported unary operator '{op}'")));
                }
            }
            E::Binary(op, left, right) => {
                self.expression(left)?;
                self.expression(right)?;
                if !integer::binary_allowed(op, left.ty, right.ty) {
                    return Err(self.error(format!("unsupported binary operator '{op}'")));
                }
            }
            E::Call(index, args) => {
                let self_call = self.active_calls.last() == Some(index);
                if !self_call {
                    self.visit_function(*index)?;
                }
                let f = &self.program.functions[*index];
                if emit::split_loop(S::reachable_prefix(&f.body)).is_some() {
                    return Err(self.error(format!(
                        "calls to functions with loops are unsupported: {}",
                        self.checked_name(*index)
                    )));
                }
                if self_call {
                    let offset = value
                        .source_offset
                        .ok_or_else(|| self.error("recursive call has no checked source offset"))?;
                    self.recursive_calls
                        .entry(*index)
                        .or_default()
                        .insert(offset);
                } else if self.recursive_calls.contains_key(index) {
                    return Err(self.error(format!(
                        "calls into recursive functions are unsupported: {}",
                        self.checked_name(*index)
                    )));
                }
                for argument in args {
                    self.expression(argument)?;
                }
                if args.len() > f.parameters.len()
                    || (args.len() != f.parameters.len() && !args.iter().any(Expression::diverges))
                {
                    return Err(self.error("unresolved checked call signature"));
                }
            }
            E::Numeric(name, args) => {
                for argument in args {
                    self.expression(argument)?;
                }
                let supported = match (name.as_str(), args.as_slice()) {
                    ("is_ok" | "value_or", [option, ..]) => {
                        self.option_element(option.ty).is_some()
                    }
                    _ => {
                        integer::Primitive::parse(name).is_some()
                            && args.iter().all(|arg| matches!(arg.ty, Type::Integer(_)))
                    }
                };
                if !supported {
                    return Err(self.error(format!("unsupported numeric primitive '{name}'")));
                }
            }
            E::Convert(mode, target, inner) => {
                self.expression(inner)?;
                self.visit_type(target.ty())?;
                if !matches!(inner.ty, Type::Integer(_))
                    || !matches!(target.ty(), Type::Integer(_))
                    || matches!(mode, crate::arithmetic::convert::Mode::Round(_))
                {
                    return Err(self.error("only exact, assert_exact and truncate between fixed-width integers are supported"));
                }
            }
            E::ConvertedLiteral(mode, inner, _, integer_source) => {
                self.expression(inner)?;
                if matches!(mode, crate::arithmetic::convert::Mode::Round(_)) {
                    return Err(self.error("rounding conversions are unsupported"));
                }
                if !integer_source || !matches!(inner.ty, Type::Integer(_)) {
                    return Err(self.error("folded conversions require an integer literal spelling and a supported fixed-width integer destination"));
                }
            }
            E::Assign(place, rhs) | E::CompoundAssign(_, place, rhs) => {
                self.expression(rhs)?;
                self.expression(place)?;
                self.sequence_assignment(place)?;
                if let E::CompoundAssign(op, ..) = &value.kind
                    && !(matches!(place.ty, Type::Integer(_))
                        && integer::binary_allowed(op, place.ty, rhs.ty))
                {
                    return Err(self.error(format!("unsupported compound operator '{op}'")));
                }
            }
            E::Aggregate(fields) => {
                if let Some((element, length)) = self.array_parts(value.ty) {
                    self.array_literal(fields, element, length)?;
                } else {
                    self.aggregate(value.ty, fields)?;
                }
            }
            E::Field(inner, index) => {
                self.expression(inner)?;
                if self
                    .fields(inner.ty)
                    .and_then(|fields| fields.get(*index).copied())
                    != Some(value.ty)
                {
                    return Err(self.error("unresolved plain struct field"));
                }
            }
            E::Variant(tag, payload) => {
                let variant = match self.shape(value.ty) {
                    Some(Shape::Enumeration { variants, .. }) => variants.get(*tag),
                    _ => None,
                }
                .ok_or_else(|| self.error("unresolved enum constructor"))?;
                match (variant.payload, payload.as_deref()) {
                    (None, None) => {}
                    (
                        Some(ty),
                        Some(Expression {
                            ty: actual,
                            kind: E::Aggregate(fields),
                            ..
                        }),
                    ) if ty == *actual => {
                        self.aggregate(ty, fields)?;
                    }
                    _ => return Err(self.error("unresolved enum constructor payload")),
                }
            }
            E::If {
                comptime,
                condition,
                yes,
                no,
                ..
            } => {
                if *comptime {
                    return Err(self.error("unresolved comptime branch"));
                }
                self.expression(condition)?;
                self.block(yes)?;
                self.block(no)?;
            }
            E::Match { value, arms, .. } => self.match_arms(value, arms)?,
            E::Comptime(..) => return Err(self.error("residual comptime evaluation")),
            E::Static(_) => return Err(self.error("static storage is unsupported")),
            E::Float(_) => return Err(self.error("floating literals are unsupported")),
            E::String(_) => return Err(self.error("text values are unsupported")),
            E::Try(..) => return Err(self.error("typed Result and try are unsupported")),
            E::Repeat(element, length) => {
                if self.array_parts(value.ty) != Some((element.ty, *length)) {
                    return Err(self.error("unresolved checked array repeat"));
                }
                self.expression(element)?;
            }
            E::Index(base, index, site) => self.array_index(base, index, site, value.ty)?,
            E::SliceIndex(base, index) => {
                if self.slice_element(base.ty) != Some(value.ty) || !self.is_size(index.ty) {
                    return Err(self.error("expected an immutable checked slice and a usize index"));
                }
                self.expression(base)?;
                self.expression(index)?;
            }
            E::RawPtrIndex(..) => return Err(self.error("raw pointer indexing is unsupported")),
            // The checker attaches loan metadata to slice-valued expressions.
            E::Reference(inner, _)
                if inner.ty == value.ty && self.slice_element(value.ty).is_some() =>
            {
                self.expression(inner)?;
            }
            E::Deref(reference)
                if self
                    .resolve_borrow(*self.active_calls.last().unwrap(), reference)
                    .is_some_and(|loan| {
                        self.reference_parts(reference.ty) == Some((value.ty, loan.exclusive))
                    }) => {}
            E::Borrow(..)
            | E::BorrowTemp(..)
            | E::Deref(..)
            | E::Reference(..)
            | E::Permission { .. } => {
                return Err(self.error("borrows, references and permissions are unsupported"));
            }
            E::Cpu(..)
            | E::Sync(..)
            | E::TaskCreate(..)
            | E::Task(..)
            | E::Cancellation(..)
            | E::Await(..)
            | E::ScopedTasks(..)
            | E::Yield => {
                return Err(self.error("async operations and concurrency are unsupported"));
            }
            E::Closure(..)
            | E::ClosureCall { .. }
            | E::View { .. }
            | E::OwnView { .. }
            | E::BorrowView(..)
            | E::ReleaseView(..)
            | E::DynamicCall { .. } => {
                return Err(self.error("closures and dynamic dispatch are unsupported"));
            }
            E::CallbackCall { .. } | E::FunctionPointer(_) | E::PointerSentinel(_) => {
                return Err(self.error("raw pointers and foreign callbacks are unsupported"));
            }
            E::Memory(op, arguments) => self.sequence_operation(*op, arguments, value.ty)?,
            E::Interior(..) | E::HostOs(..) | E::Net(..) | E::TestExpect(..) | E::OrderTest(..) => {
                return Err(self.error("memory, interior mutability, I/O, test and ordering primitives are unsupported"));
            }
        }
        Ok(())
    }

    fn literal(&self, literal: &str) -> Result<(), Failure> {
        if literal.parse::<num_bigint::BigInt>().is_ok() {
            Ok(())
        } else {
            Err(self.error("unresolved checked integer literal"))
        }
    }

    fn aggregate(&mut self, ty: Type, values: &[(usize, Expression)]) -> Result<(), Failure> {
        let fields = self
            .fields(ty)
            .ok_or_else(|| self.error("expected a plain record or enum payload"))?;
        let mut seen = BTreeSet::new();
        for (index, value) in values {
            if fields.get(*index) != Some(&value.ty) || !seen.insert(*index) {
                return Err(self.error("unresolved checked constructor field"));
            }
            self.expression(value)?;
        }
        if seen.len() != fields.len() {
            return Err(self.error("missing checked constructor field"));
        }
        Ok(())
    }
}

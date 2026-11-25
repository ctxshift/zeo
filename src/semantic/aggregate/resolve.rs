use super::Types;
use crate::check::Type;
use crate::project::Project;
use crate::syntax::{Diagnostic, Result, Token, TypeExpr, TypeKind, Visibility};

#[derive(Clone, Copy)]
pub(crate) enum Declaration<'a> {
    Record(&'a crate::syntax::Record),
    Enumeration(&'a crate::syntax::Enumeration),
}

impl<'a> Declaration<'a> {
    pub(crate) fn name(&self) -> &Token {
        match self {
            Self::Record(r) => &r.name,
            Self::Enumeration(e) => &e.name,
        }
    }
    pub(crate) fn visibility(self) -> Visibility {
        match self {
            Self::Record(r) => r.visibility,
            Self::Enumeration(e) => e.visibility,
        }
    }
    pub(crate) fn lifetimes(self) -> &'a [Token] {
        match self {
            Self::Record(r) => &r.lifetimes,
            Self::Enumeration(e) => &e.lifetimes,
        }
    }
    pub(crate) fn generics(self) -> &'a [crate::syntax::GenericParameter] {
        match self {
            Self::Record(r) => &r.generics,
            Self::Enumeration(e) => &e.generics,
        }
    }
}

pub(crate) type DeclarationLookup<'a> = (
    Vec<(usize, Declaration<'a>)>,
    Option<(usize, Declaration<'a>)>,
);

pub(crate) fn lookup_declaration<'a>(
    project: &'a Project,
    file: usize,
    token: &Token,
) -> DeclarationLookup<'a> {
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
    if candidates
        .iter()
        .any(|(_, r)| r.visibility() == Visibility::Private)
    {
        candidates.retain(|(_, r)| r.visibility() == Visibility::Private);
    }
    (candidates, inaccessible)
}

pub(super) fn specialize_type(
    expression: &TypeExpr,
    bindings: &[(&str, Type)],
    values: &[(&str, &str)],
    lifetimes: &[(&str, &str)],
) -> TypeExpr {
    let mut expression = expression.clone();
    if matches!(expression.kind, TypeKind::Name) {
        if let Some((_, ty)) = bindings
            .iter()
            .find(|(name, _)| *name == expression.token.text)
        {
            expression.kind = TypeKind::Resolved(*ty);
            return expression;
        }
        if let Some((_, value)) = values
            .iter()
            .find(|(name, _)| *name == expression.token.text)
        {
            expression.token.text = (*value).into();
            return expression;
        }
        if expression.token.text.starts_with('\'')
            && let Some((_, lifetime)) = lifetimes
                .iter()
                .find(|(name, _)| *name == expression.token.text)
        {
            expression.token.text = (*lifetime).into();
            return expression;
        }
    }
    expression.kind = match expression.kind {
        TypeKind::Applied(arguments) => TypeKind::Applied(
            arguments
                .iter()
                .map(|argument| specialize_type(argument, bindings, values, lifetimes))
                .collect(),
        ),
        TypeKind::Tuple(elements) => TypeKind::Tuple(
            elements
                .iter()
                .map(|element| specialize_type(element, bindings, values, lifetimes))
                .collect(),
        ),
        TypeKind::Array(element, mut count) => {
            if let Some((_, value)) = values.iter().find(|(name, _)| *name == count.text) {
                count.text = (*value).into();
            }
            TypeKind::Array(
                Box::new(specialize_type(&element, bindings, values, lifetimes)),
                count,
            )
        }
        TypeKind::Reference {
            inner,
            mutable,
            mut lifetime,
        } => {
            if let Some(lt) = &mut lifetime
                && let Some((_, target)) = lifetimes.iter().find(|(name, _)| *name == lt.text)
            {
                lt.text = (*target).into();
            }
            TypeKind::Reference {
                inner: Box::new(specialize_type(&inner, bindings, values, lifetimes)),
                mutable,
                lifetime,
            }
        }
        other => other,
    };
    expression
}

pub(super) fn specialize_fields(
    fields: &[(Token, TypeExpr, Visibility)],
    bindings: &[(&str, Type)],
    values: &[(&str, &str)],
    lifetimes: &[(&str, &str)],
) -> Vec<(Token, TypeExpr, Visibility)> {
    fields
        .iter()
        .map(|(name, ty, visibility)| {
            (
                name.clone(),
                specialize_type(ty, bindings, values, lifetimes),
                *visibility,
            )
        })
        .collect()
}

pub(super) fn specialize_payload(
    payload: &crate::syntax::Payload,
    bindings: &[(&str, Type)],
    values: &[(&str, &str)],
    lifetimes: &[(&str, &str)],
) -> crate::syntax::Payload {
    match payload {
        crate::syntax::Payload::Unit => crate::syntax::Payload::Unit,
        crate::syntax::Payload::Tuple(elements) => crate::syntax::Payload::Tuple(
            elements
                .iter()
                .map(|element| specialize_type(element, bindings, values, lifetimes))
                .collect(),
        ),
        crate::syntax::Payload::Record(fields) => {
            crate::syntax::Payload::Record(specialize_fields(fields, bindings, values, lifetimes))
        }
    }
}

impl Types {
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
                if token.text == "SmallCString" && Self::builtin_generic(project, file, &token.text)
                {
                    let capacity = match arguments.as_slice() {
                        [capacity] | [_, capacity]
                            if !capacity.token.text.starts_with('\'')
                                && (arguments.len() == 1
                                    || arguments[0].token.text.starts_with('\'')) =>
                        {
                            capacity
                        }
                        _ => {
                            return Err(Diagnostic::new(
                                token.offset,
                                "SmallCString expects an optional lifetime and one usize capacity",
                            ));
                        }
                    };
                    let pointer_bits = project.settings.pointer_bits;
                    let usize_ty = Type::parse(
                        &Token {
                            text: "usize".into(),
                            ..capacity.token.clone()
                        },
                        pointer_bits,
                    )?;
                    let value = if matches!(capacity.kind, TypeKind::Name)
                        && let Some(constant) =
                            crate::constants::lookup(project, file, &capacity.token)?
                    {
                        if constant.ty != crate::constants::Kind::Scalar(usize_ty) {
                            return Err(Diagnostic::new(
                                capacity.token.offset,
                                "SmallCString capacity must have type usize",
                            ));
                        }
                        constant.integer(capacity.token.offset)?
                    } else {
                        Self::resolve_comptime_type_arg(project, file, capacity, usize_ty)?
                    };
                    let size =
                        crate::constants::integer_length(&value, &capacity.token, pointer_bits)?;
                    return self.small_c_string(size, &capacity.token);
                }
                if token.text == "CancelToken" && Self::builtin_generic(project, file, &token.text)
                {
                    if arguments.len() != 1 || !arguments[0].token.text.starts_with('\'') {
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
                if token.text == "RawPtr" && Self::builtin_generic(project, file, &token.text) {
                    if arguments.len() != 1 {
                        return Err(Diagnostic::new(
                            token.offset,
                            "RawPtr expects one type argument",
                        ));
                    }
                    let element = self.resolve(project, file, &arguments[0])?;
                    self.value_type(element, token)?;
                    return Ok(self.raw_ptr(element));
                }
                if token.text == "HashMap" && Self::builtin_generic(project, file, &token.text) {
                    if arguments.len() != 2 {
                        return Err(Diagnostic::new(
                            token.offset,
                            "HashMap expects two type arguments: HashMap<K, V>",
                        ));
                    }
                    let key = self.resolve(project, file, &arguments[0])?;
                    let value = self.resolve(project, file, &arguments[1])?;
                    self.validate_map_key(key, token)?;
                    self.owner_element(value, token)?;
                    return Ok(self.map(key, value));
                }
                if matches!(
                    token.text.as_str(),
                    "Mutex" | "MutexGuard" | "RwLock" | "RwReadGuard" | "RwWriteGuard" | "Arc"
                ) && Self::builtin_generic(project, file, &token.text)
                {
                    if arguments.len() != 1 {
                        return Err(Diagnostic::new(
                            token.offset,
                            format!("{} expects one type argument", token.text),
                        ));
                    }
                    let inner = self.resolve(project, file, &arguments[0])?;
                    self.value_type(inner, token)?;
                    self.owner_element(inner, token)?;
                    let kind = match token.text.as_str() {
                        "Mutex" => crate::sync::Kind::MutexValue(inner),
                        "MutexGuard" => crate::sync::Kind::MutexGuard(inner),
                        "RwLock" => crate::sync::Kind::RwLockValue(inner),
                        "RwReadGuard" => crate::sync::Kind::RwReadGuard(inner),
                        "RwWriteGuard" => crate::sync::Kind::RwWriteGuard(inner),
                        "Arc" => crate::sync::Kind::Arc(inner),
                        _ => unreachable!(),
                    };
                    return Ok(self.sync(kind));
                }
                if matches!(token.text.as_str(), "JoinHandle" | "ScopedThread")
                    && Self::builtin_generic(project, file, &token.text)
                {
                    if arguments.len() != 1 {
                        return Err(Diagnostic::new(
                            token.offset,
                            format!("{} expects one result type argument", token.text),
                        ));
                    }
                    let result = self.resolve(project, file, &arguments[0])?;
                    if result != Type::Void {
                        self.value_type(result, token)?;
                    }
                    if self.carries_borrow(result) {
                        return Err(Diagnostic::new(
                            token.offset,
                            "thread return type cannot carry borrowed references",
                        ));
                    }
                    let kind = if token.text == "JoinHandle" {
                        crate::sync::Kind::JoinHandle(result)
                    } else {
                        crate::sync::Kind::ScopedThread(result)
                    };
                    return Ok(self.sync(kind));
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
                    return self.named_instantiated_with(
                        project,
                        file,
                        token,
                        Some(arguments),
                        &[],
                    );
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
            if token.text == "SmallCString" {
                return Err(Diagnostic::new(
                    token.offset,
                    "SmallCString requires a usize capacity",
                ));
            }
            if let Some(kind) = crate::memory::Kind::parse(&token.text) {
                if kind == crate::memory::Kind::ExecBuffer && project.settings.platform.is_wasm() {
                    return Err(Diagnostic::new(
                        token.offset,
                        "ExecBuffer is not supported on WASM targets",
                    ));
                }
                return Ok(self.memory(kind));
            }
            if let Some(kind) = crate::interior::Kind::parse(&token.text) {
                if kind.is_atomic()
                    && !project.settings.atomic32
                    && !project.settings.single_threaded
                {
                    return Err(Diagnostic::new(
                        token.offset,
                        "target does not provide declared lock-free 32-bit atomics",
                    ));
                }
                return Ok(self.interior(kind));
            }
            if let Some(kind) = crate::sync::Kind::parse(&token.text) {
                return Ok(self.sync(kind));
            }
            if let Some(kind) = crate::host_os::Kind::parse(&token.text) {
                if project.settings.platform.is_wasm() {
                    let qualified = match kind {
                        crate::host_os::Kind::File => "intrinsic.fs.File",
                        crate::host_os::Kind::MappedFile => "intrinsic.fs.MappedFile",
                        crate::host_os::Kind::DynLib => "intrinsic.os.DynLib",
                    };
                    return Err(Diagnostic::new(
                        token.offset,
                        format!("{qualified} is not supported on WASM targets"),
                    ));
                }
                return Ok(self.host_os(kind));
            }
            if let Some(kind) = crate::net::Kind::parse(&token.text) {
                if project.settings.platform.is_wasm() {
                    return Err(Diagnostic::new(
                        token.offset,
                        "intrinsic.net is not supported on WebAssembly targets",
                    ));
                }
                return Ok(self.net(kind));
            }
            if token.text == "NetError" {
                if project.settings.platform.is_wasm() {
                    return Err(Diagnostic::new(
                        token.offset,
                        "intrinsic.net is not supported on WebAssembly targets",
                    ));
                }
                return Ok(self.net_error());
            }
            if token.text == "Order" {
                return Ok(self.order());
            }
            if token.text == "Ordering" {
                return Ok(self.ordering());
            }
            if token.text == "IoError" {
                if project.settings.platform.is_wasm() {
                    return Err(Diagnostic::new(
                        token.offset,
                        "IoError is not supported on WASM targets",
                    ));
                }
                return Ok(self.io_error());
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
        let converted = arguments.map(|args| {
            args.iter()
                .map(|ty| TypeExpr {
                    token: token.clone(),
                    kind: TypeKind::Resolved(*ty),
                })
                .collect::<Vec<_>>()
        });
        self.named_instantiated_with(project, file, token, converted.as_deref(), &[])
    }

    pub(crate) fn resolve_comptime_type_arg(
        project: &Project,
        file: usize,
        arg: &TypeExpr,
        expected: Type,
    ) -> Result<String> {
        if !matches!(arg.kind, TypeKind::Name) {
            return Err(Diagnostic::new(
                arg.token.offset,
                "comptime type arguments must be constant literals or constant names",
            ));
        }
        if let Some(constant) = crate::constants::lookup(project, file, &arg.token)? {
            return match (expected, constant.ty, &constant.data) {
                (
                    Type::Bool,
                    crate::constants::Kind::Scalar(Type::Bool),
                    crate::constants::Data::Bool(value),
                ) => Ok(if *value { "true" } else { "false" }.into()),
                (
                    Type::Integer(target),
                    crate::constants::Kind::Scalar(Type::Integer(_)),
                    crate::constants::Data::Integer(value),
                ) => crate::check::integer(&value.to_string(), arg.token.offset, target),
                _ => Err(Diagnostic::new(
                    arg.token.offset,
                    "comptime type argument does not match parameter type",
                )),
            };
        }
        match expected {
            Type::Bool => match arg.token.text.as_str() {
                "true" | "false" => Ok(arg.token.text.clone()),
                _ => Err(Diagnostic::new(
                    arg.token.offset,
                    "comptime type argument does not match bool",
                )),
            },
            Type::Integer(target) => {
                crate::check::integer(&arg.token.text, arg.token.offset, target)
            }
            _ => Err(Diagnostic::new(
                arg.token.offset,
                "comptime value parameters currently require bool or integer types",
            )),
        }
    }
}

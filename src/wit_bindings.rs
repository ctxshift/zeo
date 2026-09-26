//! Generated Zeo and C edges for the selected synchronous WIT world.
//! The WIT package closure, not a checked-in adapter, determines the bindings.

use crate::{c, check, config, diagnostics, fingerprint, packages, project, syntax, wit};
use std::path::{Path, PathBuf};
use wit_parser::{FunctionKind, Handle, Type, TypeDefKind, TypeOwner, WorldItem, WorldKey};

#[derive(Clone)]
struct Record {
    name: String,
    wit_name: String,
    wit_id: wit_parser::TypeId,
    fields: Vec<(String, String)>,
    import_c: String,
    export_c: String,
}

#[derive(Clone)]
struct Variant {
    name: String,
    wit_name: String,
    wit_id: wit_parser::TypeId,
    cases: Vec<(String, Option<String>)>,
    import_c: String,
    export_c: String,
}

#[derive(Clone)]
struct Resource {
    name: String,
    wit_name: String,
    drop_zeo: String,
    exported: bool,
    wit_id: wit_parser::TypeId,
    import_c: String,
    borrow_c: String,
    drop_c: String,
}

#[derive(Clone)]
struct Function {
    wit_name: String,
    zeo_name: String,
    c_name: String,
    binder_name: String,
    c_prefix: String,
    interface: bool,
    parameters: Vec<BindingType>,
    result: BindingType,
    asynchronous: bool,
}

#[derive(Clone)]
enum Shape {
    Void,
    Scalar,
    Text {
        owned: bool,
    },
    Bytes {
        owned: bool,
    },
    List(Box<BindingType>),
    Map,
    Record(wit_parser::TypeId),
    Variant(wit_parser::TypeId),
    Resource {
        id: wit_parser::TypeId,
        borrowed: bool,
    },
    Option(Box<BindingType>),
    Result(Box<BindingType>, Box<BindingType>),
    FutureU32,
    FutureResultU32,
    ByteStream,
}

#[derive(Clone)]
struct BindingType {
    name: String,
    shape: Shape,
}

impl std::fmt::Display for BindingType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.fmt(f)
    }
}

impl Shape {
    fn special(&self) -> bool {
        match self {
            Self::FutureU32 | Self::FutureResultU32 | Self::ByteStream => true,
            Self::Option(inner) | Self::List(inner) => inner.shape.special(),
            Self::Result(ok, err) => ok.shape.special() || err.shape.special(),
            _ => false,
        }
    }

    fn bridged(&self) -> bool {
        matches!(
            self,
            Self::Text { .. }
                | Self::Bytes { .. }
                | Self::List(_)
                | Self::Map
                | Self::Record(_)
                | Self::Variant(_)
                | Self::Resource { .. }
                | Self::Option(_)
                | Self::Result(_, _)
        )
    }

    fn resource(&self) -> Option<(wit_parser::TypeId, bool)> {
        match self {
            Self::Resource { id, borrowed } => Some((*id, *borrowed)),
            _ => None,
        }
    }

    fn option(&self) -> Option<&BindingType> {
        match self {
            Self::Option(inner) => Some(inner),
            _ => None,
        }
    }

    fn result(&self) -> Option<(&BindingType, &BindingType)> {
        match self {
            Self::Result(ok, err) => Some((ok, err)),
            _ => None,
        }
    }

    fn list_element(&self) -> Option<&str> {
        match self {
            Self::List(inner) => Some(&inner.name),
            Self::Map => Some("WitMapU32U32Entry"),
            _ => None,
        }
    }

    fn byte_sequence(&self) -> bool {
        matches!(self, Self::Text { .. } | Self::Bytes { .. })
    }

    fn record(&self) -> Option<wit_parser::TypeId> {
        match self {
            Self::Record(id) => Some(*id),
            _ => None,
        }
    }

    fn variant(&self) -> Option<wit_parser::TypeId> {
        match self {
            Self::Variant(id) => Some(*id),
            _ => None,
        }
    }
}

pub(crate) struct Prepared {
    pub(crate) world: String,
    pub(crate) wit_directory: PathBuf,
    source_files: Vec<(String, String)>,
    records: Vec<Record>,
    variants: Vec<Variant>,
    resources: Vec<Resource>,
    imports: Vec<Function>,
    exports: Vec<Function>,
}

pub(crate) struct Preparation {
    pub(crate) identity: String,
    bindings: Bindings,
}

enum Bindings {
    Command,
    Native(Prepared),
    Zeo(Prepared),
}

impl Preparation {
    pub(crate) fn bindings(&self) -> Option<&Prepared> {
        match &self.bindings {
            Bindings::Command => None,
            Bindings::Native(bindings) | Bindings::Zeo(bindings) => Some(bindings),
        }
    }

    pub(crate) fn export_adapters(
        &self,
        program: &check::Program,
        project: &project::Project,
    ) -> Result<Option<String>, diagnostics::Failure> {
        match &self.bindings {
            Bindings::Zeo(bindings) => export_adapters(bindings, program, project).map(Some),
            _ => Ok(None),
        }
    }
}

fn pascal(name: &str) -> Result<String, String> {
    names(name)?;
    Ok(name
        .to_ascii_lowercase()
        .split('-')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().unwrap().to_ascii_uppercase().to_string() + chars.as_str()
        })
        .collect())
}

fn names(name: &str) -> Result<(String, String), String> {
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphabetic() || byte.is_ascii_digit() || byte == b'-')
        || name.is_empty()
    {
        return Err(format!(
            "WIT name {name:?} cannot be represented as a Zeo identifier"
        ));
    }
    let zeo = name.to_ascii_lowercase().replace('-', "_");
    if zeo.starts_with('_') || zeo.ends_with('_') || zeo.contains("__") {
        return Err(format!(
            "WIT name {name:?} cannot be represented as a Zeo identifier"
        ));
    }
    Ok((zeo.clone(), zeo))
}

fn wit_error(resolved: &wit::Resolved, name: &str, error: String) -> String {
    for (path, contents) in &resolved.source_files {
        if let Some(offset) = [
            format!("{name}:"),
            format!("record {name}"),
            format!("variant {name}"),
        ]
        .iter()
        .find_map(|needle| contents.find(needle))
        {
            let before = &contents[..offset];
            let line = before.bytes().filter(|byte| *byte == b'\n').count() + 1;
            let column = before.rsplit('\n').next().unwrap().chars().count() + 1;
            return format!("{path}:{line}:{column}: {error}");
        }
    }
    error
}

fn scalar(ty: Type) -> Result<&'static str, String> {
    Ok(match ty {
        Type::Bool => "bool",
        Type::U8 => "u8",
        Type::U16 => "u16",
        Type::U32 | Type::Char => "u32",
        Type::U64 => "u64",
        Type::S8 => "i8",
        Type::S16 => "i16",
        Type::S32 => "i32",
        Type::S64 => "i64",
        Type::F32 => "f32",
        Type::F64 => "f64",
        _ => {
            return Err(format!(
                "WIT type {ty:?} needs a generated aggregate binding"
            ));
        }
    })
}

fn canonical_type(
    resolved: &wit::Resolved,
    mut id: wit_parser::TypeId,
) -> Result<wit_parser::TypeId, String> {
    for _ in 0..resolved.resolve.types.len() {
        if let TypeDefKind::Type(Type::Id(inner)) = resolved.resolve.types[id].kind {
            id = inner;
        } else {
            return Ok(id);
        }
    }
    Err("cyclic WIT type alias".into())
}

fn owner_names(
    resolved: &wit::Resolved,
    id: wit_parser::TypeId,
) -> Result<(String, String), String> {
    match resolved.resolve.types[id].owner {
        TypeOwner::Interface(interface_id) => {
            let interface = &resolved.resolve.interfaces[interface_id];
            let name = interface
                .name
                .as_deref()
                .ok_or("inline WIT interfaces are not supported yet")?;
            let package = &resolved.resolve.packages
                [interface.package.ok_or("WIT interface has no package")?]
            .name;
            Ok((
                name.to_owned(),
                format!(
                    "{}_{}_{}",
                    names(&package.namespace)?.1,
                    names(&package.name)?.1,
                    names(name)?.1
                ),
            ))
        }
        TypeOwner::World(world_id) => {
            let world = &resolved.resolve.worlds[world_id];
            Ok((world.name.clone(), names(&world.name)?.1))
        }
        TypeOwner::None => Err("anonymous WIT aggregate has no binding owner".into()),
    }
}

fn wasi_import(resolved: &wit::Resolved, item: &WorldItem) -> bool {
    let interface = match item {
        WorldItem::Interface { id, .. } => Some(*id),
        WorldItem::Type { id, .. } => match resolved.resolve.types[*id].owner {
            TypeOwner::Interface(id) => Some(id),
            _ => None,
        },
        WorldItem::Function(_) => None,
    };
    interface
        .and_then(|id| resolved.resolve.interfaces[id].package)
        .is_some_and(|id| resolved.resolve.packages[id].name.namespace == "wasi")
}

fn record_contains_resource(
    resolved: &wit::Resolved,
    id: wit_parser::TypeId,
    seen: &mut std::collections::BTreeSet<wit_parser::TypeId>,
) -> Result<bool, String> {
    let id = canonical_type(resolved, id)?;
    if !seen.insert(id) {
        return Ok(false);
    }
    let TypeDefKind::Record(record) = &resolved.resolve.types[id].kind else {
        return Ok(false);
    };
    for field in &record.fields {
        if let Type::Id(field_id) = field.ty {
            let field_id = canonical_type(resolved, field_id)?;
            if matches!(
                resolved.resolve.types[field_id].kind,
                TypeDefKind::Resource | TypeDefKind::Handle(_)
            ) || record_contains_resource(resolved, field_id, seen)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn record_field_type(
    resolved: &wit::Resolved,
    ty: Type,
    resources: &[Resource],
) -> Result<String, String> {
    if let Type::Id(id) = ty {
        let id = canonical_type(resolved, id)?;
        if let Some(resource) = resources.iter().find(|resource| resource.wit_id == id) {
            return Ok(resource.name.clone());
        }
        if let TypeDefKind::Handle(handle) = resolved.resolve.types[id].kind {
            let resource_id = match handle {
                Handle::Own(id) | Handle::Borrow(id) => canonical_type(resolved, id)?,
            };
            let resource = resources
                .iter()
                .find(|resource| resource.wit_id == resource_id)
                .ok_or("WIT resource field needs a generated binding")?;
            if matches!(handle, Handle::Borrow(_)) {
                return Err(
                    "borrowed WIT resource fields need an explicit lifetime binding".into(),
                );
            }
            return Ok(resource.name.clone());
        }
        if matches!(resolved.resolve.types[id].kind, TypeDefKind::Record(_)) {
            if record_contains_resource(resolved, id, &mut std::collections::BTreeSet::new())? {
                return Err(
                    "nested WIT resource records need a generated ownership adapter".into(),
                );
            }
            let name = resolved.resolve.types[id]
                .name
                .as_deref()
                .ok_or("anonymous WIT record needs a named binding")?;
            let (owner, _) = owner_names(resolved, id)?;
            return Ok(format!("{}{}", pascal(&owner)?, pascal(name)?));
        }
        if let TypeDefKind::Type(inner) = resolved.resolve.types[id].kind {
            return scalar(inner).map(str::to_owned);
        }
    }
    scalar(ty).map(str::to_owned)
}

fn record_binding(
    resolved: &wit::Resolved,
    id: wit_parser::TypeId,
    resources: &[Resource],
) -> Result<Option<Record>, String> {
    let id = canonical_type(resolved, id)?;
    let definition = &resolved.resolve.types[id];
    let TypeDefKind::Record(record) = &definition.kind else {
        return Ok(None);
    };
    let name = definition
        .name
        .as_deref()
        .ok_or("anonymous WIT record needs a named binding")?;
    let (owner, prefix) = owner_names(resolved, id)?;
    let fields = record
        .fields
        .iter()
        .map(|field| {
            Ok((
                names(&field.name)?.0,
                record_field_type(resolved, field.ty, resources)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()
        .map_err(|error| wit_error(resolved, name, error))?;
    let c = format!("{prefix}_{}_t", names(name)?.1);
    Ok(Some(Record {
        name: format!("{}{}", pascal(&owner)?, pascal(name)?),
        wit_name: name.to_owned(),
        wit_id: id,
        fields,
        import_c: c.clone(),
        export_c: format!("exports_{c}"),
    }))
}

fn records(resolved: &wit::Resolved, resources: &[Resource]) -> Result<Vec<Record>, String> {
    let world = &resolved.resolve.worlds[resolved.world_id];
    let mut records = Vec::new();
    for item in world
        .imports
        .values()
        .filter(|item| !wasi_import(resolved, item))
        .chain(world.exports.values())
    {
        let types: Vec<_> = match item {
            WorldItem::Interface { id, .. } => resolved.resolve.interfaces[*id]
                .types
                .values()
                .copied()
                .collect(),
            WorldItem::Type { id, .. } => vec![*id],
            WorldItem::Function(_) => Vec::new(),
        };
        for id in types {
            if let Some(mut record) = record_binding(resolved, id, resources)? {
                if let Some(existing) = records
                    .iter_mut()
                    .find(|existing: &&mut Record| existing.wit_id == record.wit_id)
                {
                    if matches!(item, WorldItem::Type { .. }) {
                        existing.export_c = existing.import_c.clone();
                    }
                } else {
                    if matches!(item, WorldItem::Type { .. }) {
                        record.export_c = record.import_c.clone();
                    }
                    records.push(record);
                }
            }
        }
    }
    Ok(records)
}

fn variant_binding(
    resolved: &wit::Resolved,
    id: wit_parser::TypeId,
    resources: &[Resource],
) -> Result<Option<Variant>, String> {
    let id = canonical_type(resolved, id)?;
    let definition = &resolved.resolve.types[id];
    let TypeDefKind::Variant(variant) = &definition.kind else {
        return Ok(None);
    };
    let name = definition
        .name
        .as_deref()
        .ok_or("anonymous WIT variant needs a named binding")?;
    let (owner, prefix) = owner_names(resolved, id)?;
    let cases = variant
        .cases
        .iter()
        .map(|case| {
            Ok((
                names(&case.name)?.0,
                case.ty
                    .map(|ty| record_field_type(resolved, ty, resources))
                    .transpose()?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()
        .map_err(|error| wit_error(resolved, name, error))?;
    let c = format!("{prefix}_{}_t", names(name)?.1);
    Ok(Some(Variant {
        name: format!("{}{}", pascal(&owner)?, pascal(name)?),
        wit_name: name.to_owned(),
        wit_id: id,
        cases,
        import_c: c.clone(),
        export_c: format!("exports_{c}"),
    }))
}

fn variants(resolved: &wit::Resolved, resources: &[Resource]) -> Result<Vec<Variant>, String> {
    let world = &resolved.resolve.worlds[resolved.world_id];
    let mut variants = Vec::new();
    for item in world
        .imports
        .values()
        .filter(|item| !wasi_import(resolved, item))
        .chain(world.exports.values())
    {
        let types: Vec<_> = match item {
            WorldItem::Interface { id, .. } => resolved.resolve.interfaces[*id]
                .types
                .values()
                .copied()
                .collect(),
            WorldItem::Type { id, .. } => vec![*id],
            WorldItem::Function(_) => Vec::new(),
        };
        for id in types {
            if let Some(mut variant) = variant_binding(resolved, id, resources)? {
                if let Some(existing) = variants
                    .iter_mut()
                    .find(|existing: &&mut Variant| existing.wit_id == variant.wit_id)
                {
                    if matches!(item, WorldItem::Type { .. }) {
                        existing.export_c = existing.import_c.clone();
                    }
                } else {
                    if matches!(item, WorldItem::Type { .. }) {
                        variant.export_c = variant.import_c.clone();
                    }
                    variants.push(variant);
                }
            }
        }
    }
    Ok(variants)
}

fn resources(resolved: &wit::Resolved) -> Result<Vec<Resource>, String> {
    let world = &resolved.resolve.worlds[resolved.world_id];
    let mut result = Vec::new();
    for (exported, item) in world
        .imports
        .values()
        .filter(|item| !wasi_import(resolved, item))
        .map(|item| (false, item))
        .chain(world.exports.values().map(|item| (true, item)))
    {
        let types: Vec<_> = match item {
            WorldItem::Interface { id, .. } => resolved.resolve.interfaces[*id]
                .types
                .values()
                .copied()
                .collect(),
            WorldItem::Type { id, .. } => vec![*id],
            WorldItem::Function(_) => Vec::new(),
        };
        for id in types {
            let id = canonical_type(resolved, id)?;
            if !matches!(resolved.resolve.types[id].kind, TypeDefKind::Resource) {
                continue;
            }
            let name = resolved.resolve.types[id]
                .name
                .as_deref()
                .ok_or("anonymous WIT resource needs a named binding")?;
            let (owner, prefix) = owner_names(resolved, id)?;
            let prefix = if exported {
                format!("exports_{prefix}")
            } else {
                prefix
            };
            let stem = format!("{prefix}_{}", names(name)?.1);
            if let Some(previous) = result
                .iter()
                .find(|resource: &&Resource| resource.wit_id == id)
            {
                if previous.exported != exported {
                    return Err(format!(
                        "WIT resource {name} cannot be both imported and exported"
                    ));
                }
                continue;
            }
            result.push(Resource {
                name: format!("{}{}", pascal(&owner)?, pascal(name)?),
                wit_name: name.to_owned(),
                drop_zeo: format!("{}_{}_drop", names(&owner)?.0, names(name)?.0),
                exported,
                wit_id: id,
                import_c: format!("{prefix}_own_{}_t", names(name)?.1),
                borrow_c: format!("{prefix}_borrow_{}_t", names(name)?.1),
                drop_c: format!("{stem}_drop_own"),
            });
        }
    }
    Ok(result)
}

fn value_type(
    resolved: &wit::Resolved,
    ty: Type,
    records: &[Record],
    variants: &[Variant],
    resources: &[Resource],
    result: bool,
) -> Result<BindingType, String> {
    if ty == Type::String {
        return Ok(BindingType {
            name: if result {
                "OwnedString<'static>"
            } else {
                "Text"
            }
            .into(),
            shape: Shape::Text { owned: result },
        });
    }
    if let Type::Id(id) = ty {
        let id = canonical_type(resolved, id)?;
        if let TypeDefKind::Handle(handle) = resolved.resolve.types[id].kind {
            let (resource_id, borrowed) = match handle {
                Handle::Own(id) => (id, false),
                Handle::Borrow(id) => (id, true),
            };
            let resource_id = canonical_type(resolved, resource_id)?;
            let resource = resources
                .iter()
                .find(|resource| resource.wit_id == resource_id)
                .ok_or("WIT resource needs a generated binding")?;
            return Ok(BindingType {
                name: if borrowed {
                    format!("&{}", resource.name)
                } else {
                    resource.name.clone()
                },
                shape: Shape::Resource {
                    id: resource_id,
                    borrowed,
                },
            });
        }
        if let Some(resource) = resources.iter().find(|resource| resource.wit_id == id) {
            return Ok(BindingType {
                name: resource.name.clone(),
                shape: Shape::Resource {
                    id,
                    borrowed: false,
                },
            });
        }
        if let TypeDefKind::List(Type::U8) = &resolved.resolve.types[id].kind {
            return Ok(BindingType {
                name: if result {
                    "Buffer<'static>"
                } else {
                    "Slice<'a>"
                }
                .into(),
                shape: Shape::Bytes { owned: result },
            });
        }
        if matches!(
            resolved.resolve.types[id].kind,
            TypeDefKind::Future(Some(Type::U32))
        ) {
            return Ok(BindingType {
                name: "WitFutureU32".into(),
                shape: Shape::FutureU32,
            });
        }
        if let TypeDefKind::Future(Some(Type::Id(inner))) = resolved.resolve.types[id].kind {
            let inner = canonical_type(resolved, inner)?;
            if let TypeDefKind::Result(value) = &resolved.resolve.types[inner].kind
                && value.ok == Some(Type::U32)
                && value.err == Some(Type::U32)
            {
                return Ok(BindingType {
                    name: "WitFutureResultU32".into(),
                    shape: Shape::FutureResultU32,
                });
            }
        }
        if matches!(
            resolved.resolve.types[id].kind,
            TypeDefKind::Stream(Some(Type::U8))
        ) {
            return Ok(BindingType {
                name: "WitByteStream".into(),
                shape: Shape::ByteStream,
            });
        }
        if let TypeDefKind::Map(key, value) = &resolved.resolve.types[id].kind {
            if *key == Type::U32 && *value == Type::U32 {
                return Ok(BindingType {
                    name: "VectorStorage<WitMapU32U32Entry>".into(),
                    shape: Shape::Map,
                });
            }
            return Err("WIT maps currently require u32 keys and u32 values".into());
        }
        if let TypeDefKind::List(inner) = &resolved.resolve.types[id].kind {
            if *inner == Type::Char {
                return Err("WIT list<char> needs a distinct scalar binding".into());
            }
            if let Type::Id(inner_id) = inner
                && !records
                    .iter()
                    .any(|record| canonical_type(resolved, *inner_id).ok() == Some(record.wit_id))
            {
                return Err(
                    "WIT lists currently require scalar or scalar-field record elements".into(),
                );
            }
            let element = value_type(resolved, *inner, records, variants, resources, false)?;
            return Ok(BindingType {
                name: format!("VectorStorage<{element}>"),
                shape: Shape::List(Box::new(element)),
            });
        }
        if let Some(record) = records.iter().find(|record| record.wit_id == id) {
            return Ok(BindingType {
                name: record.name.clone(),
                shape: Shape::Record(id),
            });
        }
        if let Some(variant) = variants.iter().find(|variant| variant.wit_id == id) {
            return Ok(BindingType {
                name: variant.name.clone(),
                shape: Shape::Variant(id),
            });
        }
        if let TypeDefKind::Option(inner) = &resolved.resolve.types[id].kind {
            let inner = value_type(resolved, *inner, records, variants, resources, result)?;
            if matches!(inner.shape, Shape::Record(_) | Shape::Scalar) {
                return Ok(BindingType {
                    name: format!("Option<{inner}>"),
                    shape: Shape::Option(Box::new(inner)),
                });
            }
            return Err(format!(
                "WIT option<{inner}> needs a generated value adapter"
            ));
        }
        if let TypeDefKind::Result(result_def) = &resolved.resolve.types[id].kind {
            let ok = result_def
                .ok
                .ok_or("WIT result without an ok value needs a unit binding")?;
            let err = result_def
                .err
                .ok_or("WIT result without an err value needs a unit binding")?;
            let ok = value_type(resolved, ok, records, variants, resources, result)?;
            let err = value_type(resolved, err, records, variants, resources, result)?;
            if matches!(
                ok.shape,
                Shape::Resource {
                    borrowed: false,
                    ..
                }
            ) && matches!(err.shape, Shape::Scalar)
            {
                return Ok(BindingType {
                    name: format!("Result<{ok}, {err}>"),
                    shape: Shape::Result(Box::new(ok), Box::new(err)),
                });
            }
            if [&ok, &err]
                .into_iter()
                .all(|value| matches!(value.shape, Shape::Record(_) | Shape::Scalar))
            {
                return Ok(BindingType {
                    name: format!("Result<{ok}, {err}>"),
                    shape: Shape::Result(Box::new(ok), Box::new(err)),
                });
            }
            return Err(format!(
                "WIT result<{ok}, {err}> needs a generated value adapter"
            ));
        }
        return Err(format!(
            "WIT type {ty:?} needs a generated aggregate binding"
        ));
    }
    scalar(ty).map(|name| BindingType {
        name: name.into(),
        shape: Shape::Scalar,
    })
}

fn wit_c_scalar(name: &str) -> &str {
    match name {
        "i8" => "s8",
        "i16" => "s16",
        "i32" => "s32",
        "i64" => "s64",
        _ => name,
    }
}

fn async_shape(shape: &Shape, result: bool, imports: bool, resources: &[Resource]) -> bool {
    match shape {
        Shape::Void | Shape::Scalar => true,
        Shape::Result(ok, err) if result => {
            (matches!(ok.shape, Shape::Scalar)
                || (!imports
                    && ok.shape.resource().is_some_and(|(id, borrowed)| {
                        !borrowed
                            && resources
                                .iter()
                                .any(|resource| resource.wit_id == id && resource.exported)
                    })))
                && matches!(err.shape, Shape::Scalar)
        }
        Shape::Resource {
            id,
            borrowed: false,
        } => resources.iter().any(|resource| {
            resource.wit_id == *id
                && ((imports && !resource.exported) || (!imports && !result && resource.exported))
        }),
        _ => false,
    }
}

fn functions(
    resolved: &wit::Resolved,
    records: &[Record],
    variants: &[Variant],
    resources: &[Resource],
    imports: bool,
) -> Result<Vec<Function>, String> {
    let world = &resolved.resolve.worlds[resolved.world_id];
    let world_c = names(&world.name)?.1;
    let items = if imports {
        &world.imports
    } else {
        &world.exports
    };
    let mut result = Vec::new();
    for (key, item) in items {
        if imports && wasi_import(resolved, item) {
            continue;
        }
        let mut append = |name: &str,
                          function: &wit_parser::Function,
                          zeo_prefix: &str,
                          c_prefix: &str,
                          interface: bool|
         -> Result<(), String> {
            let (zeo_name, c_name) = match function.kind {
                FunctionKind::Freestanding | FunctionKind::AsyncFreestanding => names(name)?,
                FunctionKind::Method(id)
                | FunctionKind::Static(id)
                | FunctionKind::Constructor(id) => {
                    let id = canonical_type(resolved, id)?;
                    let resource_name = resolved.resolve.types[id]
                        .name
                        .as_deref()
                        .ok_or("WIT resource method needs a named resource")?;
                    let resource_name = names(resource_name)?.0;
                    let item = if matches!(function.kind, FunctionKind::Constructor(_)) {
                        "new".to_owned()
                    } else {
                        names(function.item_name())?.0
                    };
                    let kind = match function.kind {
                        FunctionKind::Method(_) => "method",
                        FunctionKind::Static(_) => "static",
                        FunctionKind::Constructor(_) => "constructor",
                        _ => unreachable!(),
                    };
                    (
                        format!("{resource_name}_{item}"),
                        if kind == "constructor" {
                            format!("constructor_{resource_name}")
                        } else {
                            format!("{kind}_{resource_name}_{item}")
                        },
                    )
                }
                _ => unreachable!(),
            };
            let parameters = function
                .params
                .iter()
                .map(|parameter| {
                    value_type(resolved, parameter.ty, records, variants, resources, false)
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| wit_error(resolved, name, error))?;
            let result_type = function
                .result
                .map(|ty| value_type(resolved, ty, records, variants, resources, true))
                .transpose()
                .map_err(|error| wit_error(resolved, name, error))?
                .unwrap_or(BindingType {
                    name: "void".into(),
                    shape: Shape::Void,
                });
            if parameters
                .iter()
                .map(|ty: &BindingType| &ty.shape)
                .any(|shape| {
                    shape.special()
                        && !(matches!(shape, Shape::ByteStream) && imports && !interface)
                })
                || (result_type.shape.special()
                    && (!matches!(
                        result_type.shape,
                        Shape::FutureU32 | Shape::FutureResultU32 | Shape::ByteStream
                    ) || !imports
                        || interface))
            {
                return Err(wit_error(
                    resolved,
                    name,
                    "supported futures require a freestanding import result; stream<u8> requires a freestanding import parameter or result"
                        .into(),
                ));
            }
            if function.kind.is_async()
                && (!matches!(function.kind, FunctionKind::AsyncFreestanding)
                    || parameters
                        .iter()
                        .any(|ty| !async_shape(&ty.shape, false, imports, resources))
                    || !async_shape(&result_type.shape, true, imports, resources))
            {
                return Err(wit_error(
                    resolved,
                    name,
                    format!(
                        "async WIT function {} currently requires a freestanding scalar signature",
                        function.name
                    ),
                ));
            }
            let binder_name = format!(
                "{}{c_prefix}_{c_name}",
                if imports || (interface && c_prefix == zeo_prefix.trim_end_matches('_')) {
                    ""
                } else {
                    "exports_"
                }
            );
            let bridged = (interface && c_prefix == zeo_prefix.trim_end_matches('_'))
                || parameters
                    .iter()
                    .chain([&result_type])
                    .any(|ty| ty.shape.bridged());
            result.push(Function {
                wit_name: format!("{zeo_prefix}{name}"),
                zeo_name: format!("{zeo_prefix}{zeo_name}"),
                c_name: if imports && function.kind.is_async() {
                    format!("{binder_name}_zeo_start")
                } else if imports && bridged {
                    format!("{binder_name}_zeo_bridge")
                } else {
                    binder_name.clone()
                },
                binder_name,
                c_prefix: c_prefix.to_owned(),
                interface,
                parameters,
                result: result_type,
                asynchronous: function.kind.is_async(),
            });
            Ok(())
        };
        match item {
            WorldItem::Function(function) => {
                let WorldKey::Name(name) = key else {
                    return Err("anonymous WIT function binding is unsupported".into());
                };
                append(name, function, "", &world_c, false)?;
            }
            WorldItem::Interface { id, .. } => {
                let interface = &resolved.resolve.interfaces[*id];
                let name = interface
                    .name
                    .as_deref()
                    .ok_or("inline WIT interfaces are not supported yet")?;
                let package = interface.package.ok_or("WIT interface has no package")?;
                let package = &resolved.resolve.packages[package].name;
                let label = match key {
                    WorldKey::Name(label) => label.as_str(),
                    WorldKey::Interface(_) => name,
                };
                let zeo_prefix = format!("{}_", names(label)?.0);
                let c_prefix = if matches!(key, WorldKey::Name(_)) {
                    names(label)?.1
                } else {
                    format!(
                        "{}_{}_{}",
                        names(&package.namespace)?.1,
                        names(&package.name)?.1,
                        names(name)?.1
                    )
                };
                for (name, function) in &interface.functions {
                    append(name, function, &zeo_prefix, &c_prefix, true)?;
                }
            }
            WorldItem::Type { .. } => {}
        }
    }
    Ok(result)
}

fn write_if_changed(path: &Path, contents: &[u8]) -> Result<(), String> {
    if std::fs::read(path).ok().as_deref() == Some(contents) {
        return Ok(());
    }
    std::fs::write(path, contents).map_err(|error| format!("{}: {error}", path.display()))
}

fn materialize(resolved: &wit::Resolved, directory: &Path) -> Result<(), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    for (index, (_, files)) in resolved.packages.iter().enumerate() {
        let destination = if index == 0 {
            directory.to_path_buf()
        } else {
            directory.join("deps").join(format!("dependency-{index}"))
        };
        std::fs::create_dir_all(&destination).map_err(|error| error.to_string())?;
        for (source, contents) in files {
            let file = Path::new(source)
                .file_name()
                .ok_or_else(|| format!("WIT file {source:?} has no name"))?;
            write_if_changed(&destination.join(file), contents.as_bytes())?;
        }
    }
    Ok(())
}

fn generated_source(
    records: &[Record],
    variants: &[Variant],
    resources: &[Resource],
    imports: &[Function],
    exports: &[Function],
) -> String {
    let mut source = String::from("// Generated from the selected WIT world. Do not edit.\n");
    let has_byte_stream = imports.iter().any(|function| {
        matches!(function.result.shape, Shape::ByteStream)
            || function
                .parameters
                .iter()
                .map(|ty| &ty.shape)
                .any(|shape| matches!(shape, Shape::ByteStream))
    });
    if imports.iter().chain(exports).any(|function| {
        function
            .parameters
            .iter()
            .map(|ty| &ty.shape)
            .chain([&function.result.shape])
            .any(|shape| matches!(shape, Shape::Map))
    }) {
        source.push_str("pub repr(C) struct WitMapU32U32Entry { pub key: u32, pub value: u32 }\n");
    }
    if !resources.is_empty()
        || imports.iter().any(|function| {
            function.asynchronous
                || matches!(
                    function.result.shape,
                    Shape::FutureU32 | Shape::FutureResultU32 | Shape::ByteStream
                )
                || function
                    .parameters
                    .iter()
                    .map(|ty| &ty.shape)
                    .any(|shape| matches!(shape, Shape::ByteStream))
        })
    {
        source.push_str("use std;\n");
    }
    if imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureU32))
    {
        source.push_str("pub resource struct WitFutureU32 { handle: u32 }\npub enum WitFutureError { Dropped, Cancelled }\nrepr(C) struct WitFutureOutcome { status: u32, value: u32 }\nconst FUTURE_COMPLETED: u32 = 0;\nconst FUTURE_DROPPED: u32 = 1;\nextern C fn zeo_wit_future_u32_drop(handle: u32) -> void;\nextern C fn zeo_wit_future_u32_start(handle: u32) -> RawPointer;\nextern C fn zeo_wit_future_u32_ready(call: RawPointer) -> bool;\nextern C fn zeo_wit_future_u32_release(call: RawPointer) -> WitFutureOutcome;\nfn future_start(handle: u32) -> RawPointer { unsafe { return zeo_wit_future_u32_start(handle); } }\nfn future_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_future_u32_ready(call); } }\nfn future_release(call: RawPointer) -> WitFutureOutcome { unsafe { return zeo_wit_future_u32_release(call); } }\npub fn future_u32_drop(value: WitFutureU32) -> void { const handle = value.handle; unsafe { std.ownership.assume_released(move value); zeo_wit_future_u32_drop(handle); } }\npub async fn future_u32_read(value: WitFutureU32) -> Result<u32, WitFutureError> { const handle = value.handle; unsafe { std.ownership.assume_released(move value); } const call = future_start(handle); while !future_ready(call) { await std.task.suspend(); } const outcome = future_release(call); if outcome.status == FUTURE_COMPLETED { return Result.Ok(outcome.value); } if outcome.status == FUTURE_DROPPED { return Result.Err(WitFutureError.Dropped); } return Result.Err(WitFutureError.Cancelled); }\n");
    }
    if imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureResultU32))
    {
        source.push_str(concat!(
            "pub resource struct WitFutureResultU32 { handle: u32 }\n",
            "pub enum WitFutureResultError { Dropped, Cancelled }\n",
            "repr(C) struct WitFutureResultOutcome { status: u32, is_err: bool, value: u32 }\n",
            "const FUTURE_RESULT_COMPLETED: u32 = 0;\nconst FUTURE_RESULT_DROPPED: u32 = 1;\n",
            "extern C fn zeo_wit_future_result_u32_drop(handle: u32) -> void;\n",
            "extern C fn zeo_wit_future_result_u32_start(handle: u32) -> RawPointer;\n",
            "extern C fn zeo_wit_future_result_u32_ready(call: RawPointer) -> bool;\n",
            "extern C fn zeo_wit_future_result_u32_release(call: RawPointer) -> WitFutureResultOutcome;\n",
            "fn future_result_start(handle: u32) -> RawPointer { unsafe { return zeo_wit_future_result_u32_start(handle); } }\n",
            "fn future_result_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_future_result_u32_ready(call); } }\n",
            "fn future_result_release(call: RawPointer) -> WitFutureResultOutcome { unsafe { return zeo_wit_future_result_u32_release(call); } }\n",
            "pub fn future_result_u32_drop(value: WitFutureResultU32) -> void { const handle = value.handle; unsafe { std.ownership.assume_released(move value); zeo_wit_future_result_u32_drop(handle); } }\n",
            "pub async fn future_result_u32_read(value: WitFutureResultU32) -> Result<Result<u32, u32>, WitFutureResultError> { const handle = value.handle; unsafe { std.ownership.assume_released(move value); } const call = future_result_start(handle); while !future_result_ready(call) { await std.task.suspend(); } const outcome = future_result_release(call); if outcome.status == FUTURE_RESULT_COMPLETED { if outcome.is_err { return Result.Ok(Result.Err(outcome.value)); } return Result.Ok(Result.Ok(outcome.value)); } if outcome.status == FUTURE_RESULT_DROPPED { return Result.Err(WitFutureResultError.Dropped); } return Result.Err(WitFutureResultError.Cancelled); }\n"
        ));
    }
    if has_byte_stream {
        source.push_str("pub resource struct WitByteStream { handle: u32 }\npub enum WitStreamError { Cancelled }\npub struct WitStreamRead { pub count: usize, pub eof: bool }\nrepr(C) struct WitStreamOutcome { status: u32, count: usize }\nconst STREAM_COMPLETED: u32 = 0;\nconst STREAM_DROPPED: u32 = 1;\nextern C fn zeo_wit_stream_u8_drop(handle: u32) -> void;\nextern C fn zeo_wit_stream_u8_start(handle: u32, output: RawPointer, capacity: usize) -> RawPointer;\nextern C fn zeo_wit_stream_u8_ready(call: RawPointer) -> bool;\nextern C fn zeo_wit_stream_u8_release(call: RawPointer) -> WitStreamOutcome;\nfn stream_start(handle: u32, output: &SliceMut) -> RawPointer { const capacity = std.mem.len(*output); unsafe { return zeo_wit_stream_u8_start(handle, std.mem.raw_slice_mut(output), capacity); } }\nfn stream_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_stream_u8_ready(call); } }\nfn stream_release(call: RawPointer) -> WitStreamOutcome { unsafe { return zeo_wit_stream_u8_release(call); } }\npub fn stream_u8_drop(value: WitByteStream) -> void { const handle = value.handle; unsafe { std.ownership.assume_released(move value); zeo_wit_stream_u8_drop(handle); } }\npub async fn stream_u8_read(value: &WitByteStream, output: SliceMut) -> Result<WitStreamRead, WitStreamError> { const call = stream_start((*value).handle, &output); while !stream_ready(call) { await std.task.suspend(); } const outcome = stream_release(call); _ = std.mem.len(output); if outcome.status == STREAM_COMPLETED { return Result.Ok(new WitStreamRead { count: outcome.count, eof: false }); } if outcome.status == STREAM_DROPPED { return Result.Ok(new WitStreamRead { count: outcome.count, eof: true }); } return Result.Err(WitStreamError.Cancelled); }\n");
    }
    if imports.iter().any(|function| {
        function
            .parameters
            .iter()
            .map(|ty| &ty.shape)
            .any(|shape| matches!(shape, Shape::ByteStream))
    }) {
        source.push_str(concat!(
            "pub resource struct WitByteStreamWriter { handle: u32, reader: u32, reader_taken: bool }\n",
            "pub enum WitStreamWriteError { Closed, Cancelled, ReaderTaken }\n",
            "repr(C) struct WitByteStreamHandles { reader: u32, writer: u32 }\n",
            "extern C fn zeo_wit_stream_u8_new() -> WitByteStreamHandles;\n",
            "extern C fn zeo_wit_stream_u8_drop_writer(handle: u32) -> void;\n",
            "extern C fn zeo_wit_stream_u8_write_start<'a>(handle: u32, input: Slice<'a>) -> RawPointer;\n",
            "extern C fn zeo_wit_stream_u8_write_ready(call: RawPointer) -> bool;\n",
            "extern C fn zeo_wit_stream_u8_write_release(call: RawPointer) -> WitStreamOutcome;\n",
            "fn stream_new() -> WitByteStreamHandles { unsafe { return zeo_wit_stream_u8_new(); } }\n",
            "fn stream_write_start<'a>(handle: u32, input: Slice<'a>) -> RawPointer { unsafe { return zeo_wit_stream_u8_write_start(handle, input); } }\n",
            "fn stream_write_ready(call: RawPointer) -> bool { unsafe { return zeo_wit_stream_u8_write_ready(call); } }\n",
            "fn stream_write_release(call: RawPointer) -> WitStreamOutcome { unsafe { return zeo_wit_stream_u8_write_release(call); } }\n",
            "pub fn stream_u8_new() -> WitByteStreamWriter { const handles = stream_new(); return new WitByteStreamWriter { handle: handles.writer, reader: handles.reader, reader_taken: false }; }\n",
            "pub fn stream_u8_take_reader(value: &mut WitByteStreamWriter) -> Result<WitByteStream, WitStreamWriteError> { if (*value).reader_taken { return Result.Err(WitStreamWriteError.ReaderTaken); } (*value).reader_taken = true; return Result.Ok(new WitByteStream { handle: (*value).reader }); }\n",
            "pub fn stream_u8_drop_writer(value: WitByteStreamWriter) -> void { const handle = value.handle; const reader = value.reader; const reader_taken = value.reader_taken; unsafe { std.ownership.assume_released(move value); if !reader_taken { zeo_wit_stream_u8_drop(reader); } zeo_wit_stream_u8_drop_writer(handle); } }\n",
            "pub async fn stream_u8_write<'a>(value: &WitByteStreamWriter, input: Slice<'a>) -> Result<usize, WitStreamWriteError> { const call = stream_write_start((*value).handle, input); while !stream_write_ready(call) { await std.task.suspend(); } const outcome = stream_write_release(call); _ = std.mem.len(input); if outcome.status == STREAM_COMPLETED { return Result.Ok(outcome.count); } if outcome.status == STREAM_DROPPED { return Result.Err(WitStreamWriteError.Closed); } return Result.Err(WitStreamWriteError.Cancelled); }\n"
        ));
    }
    for record in records {
        if record_exports_resource(record, resources) {
            continue;
        }
        let owns_resource = record_owns_resource(record, resources);
        source.push_str(&format!(
            "pub {}struct {} {{ ",
            if owns_resource { "" } else { "repr(C) " },
            record.name
        ));
        for (name, ty) in &record.fields {
            source.push_str(&format!("pub {name}: {ty}, "));
        }
        source.push_str("}\n");
        if owns_resource {
            source.push_str(&format!("repr(C) struct {} {{ ", raw_record_name(record)));
            for (name, ty) in &record.fields {
                source.push_str(&format!(
                    "{name}: {}, ",
                    if resources.iter().any(|resource| resource.name == *ty) {
                        "i32"
                    } else {
                        ty
                    }
                ));
            }
            source.push_str("}\n");
        }
    }
    for variant in variants {
        if variant_exports_resource(variant, resources) {
            continue;
        }
        source.push_str(&format!("pub enum {} {{ ", variant.name));
        for (name, payload) in &variant.cases {
            source.push_str(&pascal(name).unwrap());
            if let Some(ty) = payload {
                source.push_str(&format!("({ty})"));
            }
            source.push_str(", ");
        }
        source.push_str("}\n");
        if variant_owns_resource(variant, resources) {
            source.push_str(&format!("enum {} {{ ", raw_variant_name(variant)));
            for (name, payload) in &variant.cases {
                source.push_str(&pascal(name).unwrap());
                if let Some(ty) = payload {
                    source.push_str(&format!(
                        "({}), ",
                        if resources.iter().any(|resource| resource.name == *ty) {
                            "i32"
                        } else {
                            ty
                        }
                    ));
                } else {
                    source.push_str(", ");
                }
            }
            source.push_str("}\n");
        }
    }
    for resource in resources {
        if resource.exported {
            continue;
        }
        source.push_str(&format!(
            "pub resource struct {} {{ handle: i32 }}\n",
            resource.name
        ));
        source.push_str(&format!(
            "extern C fn {}_zeo_drop(handle: i32) -> void;\n",
            resource.drop_c
        ));
        source.push_str(&format!(
            "pub fn {}(value: {}) -> void {{\n    const handle = value.handle;\n    unsafe {{ std.ownership.assume_released(move value); }}\n    unsafe {{ {}_zeo_drop(handle); }}\n}}\n",
            resource.drop_zeo, resource.name, resource.drop_c
        ));
    }
    if imports.iter().any(|function| {
        function.asynchronous
            && resources.iter().any(|resource| {
                !resource.exported
                    && function.result.shape.resource() == Some((resource.wit_id, false))
            })
    }) {
        source.push_str("pub enum WitAsyncError { Cancelled }\nrepr(C) struct WitAsyncResourceOutcome { status: u32, handle: i32 }\n");
    }
    for function in imports {
        let parameters = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("p{index}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        if function.asynchronous {
            let raw_parameters = function
                .parameters
                .iter()
                .enumerate()
                .map(|(index, ty)| {
                    format!(
                        "p{index}: {}",
                        if resources.iter().any(|resource| !resource.exported
                            && ty.shape.resource() == Some((resource.wit_id, false)))
                        {
                            "i32"
                        } else {
                            &ty.name
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let owned_parameter = |ty: &BindingType| {
                resources.iter().any(|resource| {
                    !resource.exported && ty.shape.resource() == Some((resource.wit_id, false))
                })
            };
            let moved = function.parameters.iter().enumerate().filter(|(_, ty)| owned_parameter(ty)).map(|(index, _)| format!("const h{index} = p{index}.handle; std.ownership.assume_released(move p{index}); ")).collect::<String>();
            let arguments = function
                .parameters
                .iter()
                .enumerate()
                .map(|(index, ty)| {
                    if owned_parameter(ty) {
                        format!("h{index}")
                    } else {
                        format!("p{index}")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let owned_result = owned_parameter(&function.result);
            source.push_str(&format!("extern C fn {}({raw_parameters}) -> RawPointer;\nextern C fn {}_ready(call: RawPointer) -> bool;\nextern C fn {}_release(call: RawPointer) -> {};\n",
                function.c_name, function.c_name, function.c_name, if owned_result { "WitAsyncResourceOutcome" } else { &function.result.name }));
            let release = if matches!(function.result.shape, Shape::Void) {
                format!("{}_release(call); return;", function.c_name)
            } else if owned_result {
                format!(
                    "const outcome = {}_release(call); if outcome.status != 0 {{ return Result.Err(WitAsyncError.Cancelled); }} return Result.Ok(new {} {{ handle: outcome.handle }});",
                    function.c_name, function.result
                )
            } else {
                format!("return {}_release(call);", function.c_name)
            };
            source.push_str(&format!("pub async fn {}({parameters}) -> {} {{\n  unsafe {{ {moved}const call = {}({arguments}); while !{}_ready(call) {{ await std.task.suspend(); }} {release} }}\n}}\n",
                function.zeo_name, if owned_result { format!("Result<{}, WitAsyncError>", function.result) } else { function.result.name.clone() }, function.c_name, function.c_name));
            continue;
        }
        let raw_parameters = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                let raw = if matches!(ty.shape, Shape::ByteStream) {
                    return format!("p{index}: u32");
                } else if let Some((_, raw)) = owned_resource_result(resources, ty) {
                    return format!("p{index}: {raw}");
                } else if let Some(record) = records.iter().find(|record| {
                    ty.shape.record() == Some(record.wit_id)
                        && record_owns_resource(record, resources)
                }) {
                    return format!("p{index}: {}", raw_record_name(record));
                } else if let Some(variant) = variants.iter().find(|variant| {
                    ty.shape.variant() == Some(variant.wit_id)
                        && variant_owns_resource(variant, resources)
                }) {
                    return format!("p{index}: {}", raw_variant_name(variant));
                } else if ty.shape.resource().is_some() {
                    "i32"
                } else {
                    &ty.name
                };
                format!("p{index}: {raw}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let lifetime = if function
            .parameters
            .iter()
            .any(|ty| matches!(ty.shape, Shape::Bytes { .. }))
        {
            "<'a>"
        } else {
            ""
        };
        source.push_str(&format!(
            "extern C fn {}{lifetime}({raw_parameters}) -> {};\n",
            function.c_name,
            if let Some((_, raw)) = owned_resource_result(resources, &function.result) {
                raw
            } else if matches!(
                function.result.shape,
                Shape::FutureU32 | Shape::FutureResultU32 | Shape::ByteStream
            ) {
                "u32".to_owned()
            } else if resources
                .iter()
                .any(|resource| function.result.shape.resource() == Some((resource.wit_id, false)))
            {
                "i32".to_owned()
            } else if let Some(variant) = variants.iter().find(|variant| {
                function.result.shape.variant() == Some(variant.wit_id)
                    && variant_owns_resource(variant, resources)
            }) {
                raw_variant_name(variant)
            } else {
                function.result.name.clone()
            }
        ));
        source.push_str(&format!(
            "pub fn {}{lifetime}({parameters}) -> {} {{\n    unsafe {{ ",
            function.zeo_name, function.result
        ));
        for (index, ty) in function.parameters.iter().enumerate() {
            if matches!(ty.shape, Shape::ByteStream)
                || ty.shape.resource().is_some_and(|(_, borrowed)| !borrowed)
            {
                source.push_str(&format!(
                    "const raw{index} = p{index}.handle; std.ownership.assume_released(move p{index}); "
                ));
            } else if let Some((_, raw)) = owned_resource_result(resources, ty) {
                source.push_str(&format!(
                    "var raw{index}: {raw}; match move p{index} {{ Result.Ok(value) => {{ const handle = value.handle; std.ownership.assume_released(move value); raw{index} = Result.Ok(handle); }} Result.Err(error) => {{ raw{index} = Result.Err(error); }} }} "
                ));
            } else if let Some(record) = records.iter().find(|record| {
                ty.shape.record() == Some(record.wit_id) && record_owns_resource(record, resources)
            }) {
                source.push_str(&format!(
                    "const raw{index} = new {} {{ ",
                    raw_record_name(record)
                ));
                for (field, nested) in &record.fields {
                    source.push_str(&format!(
                        "{field}: p{index}.{field}{}, ",
                        if resources.iter().any(|resource| resource.name == *nested) {
                            ".handle"
                        } else {
                            ""
                        }
                    ));
                }
                source.push_str(&format!(
                    "}}; std.ownership.assume_released(move p{index}); "
                ));
            } else if let Some(variant) = variants.iter().find(|variant| {
                ty.shape.variant() == Some(variant.wit_id)
                    && variant_owns_resource(variant, resources)
            }) {
                source.push_str(&format!(
                    "var raw{index}: {}; match move p{index} {{ ",
                    raw_variant_name(variant)
                ));
                for (case_name, payload) in &variant.cases {
                    let case = pascal(case_name).unwrap();
                    if let Some(payload) = payload {
                        if resources.iter().any(|resource| resource.name == *payload) {
                            source.push_str(&format!("{}.{case}(value) => {{ const handle = value.handle; std.ownership.assume_released(move value); raw{index} = {}.{case}(handle); }} ", variant.name, raw_variant_name(variant)));
                        } else {
                            source.push_str(&format!(
                                "{}.{case}(value) => {{ raw{index} = {}.{case}(value); }} ",
                                variant.name,
                                raw_variant_name(variant)
                            ));
                        }
                    } else {
                        source.push_str(&format!(
                            "{}.{case} => {{ raw{index} = {}.{case}; }} ",
                            variant.name,
                            raw_variant_name(variant)
                        ));
                    }
                }
                source.push_str("} ");
            }
        }
        let arguments = function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                if matches!(ty.shape, Shape::ByteStream)
                    || ty.shape.resource().is_some_and(|(_, borrowed)| !borrowed)
                    || owned_resource_result(resources, ty).is_some()
                {
                    format!("raw{index}")
                } else if ty.shape.resource().is_some_and(|(_, borrowed)| borrowed) {
                    format!("(*p{index}).handle")
                } else if records.iter().any(|record| {
                    ty.shape.record() == Some(record.wit_id)
                        && record_owns_resource(record, resources)
                }) || variants.iter().any(|variant| {
                    ty.shape.variant() == Some(variant.wit_id)
                        && variant_owns_resource(variant, resources)
                }) {
                    format!("raw{index}")
                } else if ty.shape.list_element().is_some() {
                    format!("move p{index}")
                } else {
                    format!("p{index}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        if matches!(function.result.shape, Shape::FutureU32) {
            source.push_str(&format!(
                "return new WitFutureU32 {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.c_name
            ));
            continue;
        }
        if matches!(function.result.shape, Shape::FutureResultU32) {
            source.push_str(&format!(
                "return new WitFutureResultU32 {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.c_name
            ));
            continue;
        }
        if matches!(function.result.shape, Shape::ByteStream) {
            source.push_str(&format!(
                "return new WitByteStream {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.c_name
            ));
            continue;
        }
        if resources
            .iter()
            .any(|resource| function.result.shape.resource() == Some((resource.wit_id, false)))
        {
            source.push_str(&format!(
                "return new {} {{ handle: {}({arguments}) }}; }}\n}}\n",
                function.result, function.c_name
            ));
            continue;
        }
        if let Some((resource, _)) = owned_resource_result(resources, &function.result) {
            source.push_str(&format!(
                "const raw = {}({arguments}); match raw {{ Result.Ok(handle) => {{ return Result.Ok(new {} {{ handle: handle }}); }} Result.Err(error) => {{ return Result.Err(error); }} }} }}\n}}\n",
                function.c_name, resource.name
            ));
            continue;
        }
        if let Some(variant) = variants.iter().find(|variant| {
            function.result.shape.variant() == Some(variant.wit_id)
                && variant_owns_resource(variant, resources)
        }) {
            source.push_str(&format!(
                "const raw = {}({arguments}); match move raw {{ ",
                function.c_name
            ));
            for (case_name, payload) in &variant.cases {
                let case = pascal(case_name).unwrap();
                if let Some(payload) = payload {
                    if resources.iter().any(|resource| resource.name == *payload) {
                        source.push_str(&format!("{}.{case}(handle) => {{ return {}.{case}(new {payload} {{ handle: handle }}); }} ", raw_variant_name(variant), variant.name));
                    } else {
                        source.push_str(&format!(
                            "{}.{case}(value) => {{ return {}.{case}(value); }} ",
                            raw_variant_name(variant),
                            variant.name
                        ));
                    }
                } else {
                    source.push_str(&format!(
                        "{}.{case} => {{ return {}.{case}; }} ",
                        raw_variant_name(variant),
                        variant.name
                    ));
                }
            }
            source.push_str("} }\n}\n");
            continue;
        }
        if !matches!(function.result.shape, Shape::Void) {
            source.push_str("return ");
        }
        source.push_str(&format!("{}({arguments}); }}\n", function.c_name));
        if matches!(function.result.shape, Shape::Void) {
            source.push_str("    return;\n");
        }
        source.push_str("}\n");
    }
    source
}

pub(crate) fn prepare(
    graph: &mut packages::Graph,
    target: &config::Target,
) -> Result<Option<Preparation>, String> {
    let root = graph.packages.get_mut(&graph.root).unwrap();
    if root.wit_generated.take().is_some() {
        root.generated.remove("wit");
    }
    if target.kind != config::ArtifactKind::Component {
        return Ok(None);
    }
    let world = target.world.as_deref().unwrap();
    if config::command_world_version(world).is_some() {
        return Ok(Some(Preparation {
            identity: wit::resolve(graph, world)?,
            bindings: Bindings::Command,
        }));
    }
    let resolved = wit::resolve_full(graph, world)?;
    let identity = resolved.identity.clone();
    if target.wit_bindings == config::WitBindings::Native {
        let root = &graph.packages[&graph.root];
        let wit_directory = root
            .directory
            .join("build/.zeo-wit")
            .join(format!(
                "{}-{}",
                fingerprint::bytes(world.as_bytes()),
                resolved.identity
            ))
            .join("wit");
        materialize(&resolved, &wit_directory)?;
        return Ok(Some(Preparation {
            identity,
            bindings: Bindings::Native(Prepared {
                world: world.to_owned(),
                wit_directory,
                source_files: resolved.source_files,
                records: Vec::new(),
                variants: Vec::new(),
                resources: Vec::new(),
                imports: Vec::new(),
                exports: Vec::new(),
            }),
        }));
    }
    let resources = resources(&resolved)?;
    let records = records(&resolved, &resources)?;
    let variants = variants(&resolved, &resources)?;
    let imports = functions(&resolved, &records, &variants, &resources, true)?;
    let exports = functions(&resolved, &records, &variants, &resources, false)?;
    let root = &graph.packages[&graph.root];
    let directory = root.directory.join("build/.zeo-wit").join(format!(
        "{}-{}",
        fingerprint::bytes(world.as_bytes()),
        resolved.identity
    ));
    let wit_directory = directory.join("wit");
    materialize(&resolved, &wit_directory)?;
    let module = directory.join("module");
    std::fs::create_dir_all(&module).map_err(|error| error.to_string())?;
    write_if_changed(
        &module.join("generated.zeo"),
        generated_source(&records, &variants, &resources, &imports, &exports).as_bytes(),
    )?;
    if graph.packages[&graph.root]
        .directory
        .join(&graph.packages[&graph.root].manifest.package.source_root)
        .join("wit")
        .exists()
    {
        return Err(
            "component bindings reserve the `wit` Zeo module; rename the source module".into(),
        );
    }
    let root = graph.packages.get_mut(&graph.root).unwrap();
    root.generated.insert("wit".into(), module.clone());
    root.wit_generated = Some(module);
    Ok(Some(Preparation {
        identity,
        bindings: Bindings::Zeo(Prepared {
            world: world.to_owned(),
            wit_directory,
            source_files: resolved.source_files,
            records,
            variants,
            resources,
            imports,
            exports,
        }),
    }))
}

fn c_type(name: &str) -> &'static str {
    match name {
        "bool" => "bool",
        "u8" => "uint8_t",
        "u16" => "uint16_t",
        "u32" => "uint32_t",
        "u64" => "uint64_t",
        "i8" => "int8_t",
        "i16" => "int16_t",
        "i32" => "int32_t",
        "i64" => "int64_t",
        "f32" => "float",
        "f64" => "double",
        _ => "void",
    }
}

fn resource<'a>(bindings: &'a Prepared, name: &str) -> Option<(&'a Resource, bool)> {
    bindings.resources.iter().find_map(|resource| {
        if name == resource.name {
            Some((resource, false))
        } else if name == format!("&{}", resource.name) {
            Some((resource, true))
        } else {
            None
        }
    })
}

fn resource_type<'a>(bindings: &'a Prepared, ty: &BindingType) -> Option<(&'a Resource, bool)> {
    let (id, borrowed) = ty.shape.resource()?;
    bindings
        .resources
        .iter()
        .find(|resource| resource.wit_id == id)
        .map(|resource| (resource, borrowed))
}

fn record_type<'a>(bindings: &'a Prepared, ty: &BindingType) -> Option<&'a Record> {
    let id = ty.shape.record()?;
    bindings.records.iter().find(|record| record.wit_id == id)
}

fn variant_type<'a>(bindings: &'a Prepared, ty: &BindingType) -> Option<&'a Variant> {
    let id = ty.shape.variant()?;
    bindings
        .variants
        .iter()
        .find(|variant| variant.wit_id == id)
}

fn record_owns_resource(record: &Record, resources: &[Resource]) -> bool {
    record
        .fields
        .iter()
        .any(|(_, field)| resources.iter().any(|resource| field == &resource.name))
}

fn record_exports_resource(record: &Record, resources: &[Resource]) -> bool {
    record.fields.iter().any(|(_, field)| {
        resources
            .iter()
            .any(|resource| field == &resource.name && resource.exported)
    })
}

fn raw_record_name(record: &Record) -> String {
    format!("{}Raw", record.name)
}

fn variant_owns_resource(variant: &Variant, resources: &[Resource]) -> bool {
    variant.cases.iter().any(|(_, payload)| {
        resources
            .iter()
            .any(|resource| payload.as_deref() == Some(resource.name.as_str()))
    })
}

fn variant_exports_resource(variant: &Variant, resources: &[Resource]) -> bool {
    variant.cases.iter().any(|(_, payload)| {
        resources
            .iter()
            .any(|resource| payload.as_deref() == Some(resource.name.as_str()) && resource.exported)
    })
}

fn raw_variant_name(variant: &Variant) -> String {
    format!("{}Raw", variant.name)
}

fn owned_resource_result<'a>(
    resources: &'a [Resource],
    ty: &BindingType,
) -> Option<(&'a Resource, String)> {
    let (ok, err) = ty.shape.result()?;
    let (id, borrowed) = ok.shape.resource()?;
    let resource = resources
        .iter()
        .find(|resource| resource.wit_id == id && !borrowed)?;
    (matches!(err.shape, Shape::Scalar)).then(|| (resource, format!("Result<i32, {err}>")))
}

fn zeo_c_type(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    ty: &BindingType,
    raw: Option<&str>,
) -> String {
    if let Some(raw) = raw.filter(|raw| *raw != ty.name) {
        return types
            .get(raw)
            .cloned()
            .unwrap_or_else(|| c_type(raw).into());
    }
    if matches!(ty.shape, Shape::ByteStream) {
        return "uint32_t".into();
    }
    if let Some((resource, borrowed)) = resource_type(bindings, ty) {
        if resource.exported {
            let c_type = types[&resource.name].clone();
            return if borrowed {
                format!("{c_type}*")
            } else {
                c_type
            };
        }
        return "int32_t".into();
    }
    if matches!(
        ty.shape,
        Shape::Text { owned: false } | Shape::Bytes { owned: false }
    ) {
        return "zeo_slice".into();
    }
    if matches!(
        ty.shape,
        Shape::Text { owned: true } | Shape::Bytes { owned: true }
    ) {
        return "zeo_buffer".into();
    }
    if types.contains_key(&ty.name) {
        types[&ty.name].clone()
    } else {
        c_type(&ty.name).into()
    }
}

fn binding_c_type(bindings: &Prepared, ty: &BindingType, export: bool) -> String {
    if let Some((resource, borrowed)) = resource_type(bindings, ty) {
        return if borrowed {
            resource.borrow_c.clone()
        } else {
            resource.import_c.clone()
        };
    }
    if let Some(inner) = ty.shape.list_element() {
        if matches!(ty.shape, Shape::Map) {
            let world = bindings
                .world
                .split('/')
                .next_back()
                .unwrap()
                .split('@')
                .next()
                .unwrap()
                .replace('-', "_");
            return format!("{world}_map_u32_u32_t");
        }
        if let Shape::List(element) = &ty.shape
            && let Some(record) = record_type(bindings, element)
        {
            let peer = if export {
                &record.export_c
            } else {
                &record.import_c
            };
            let stem = peer
                .strip_suffix(&format!("_{}_t", names(&record.wit_name).unwrap().1))
                .unwrap();
            return format!("{stem}_list_{}_t", names(&record.wit_name).unwrap().1);
        }
        let world = bindings
            .world
            .split('/')
            .next_back()
            .unwrap()
            .split('@')
            .next()
            .unwrap()
            .replace('-', "_");
        return format!("{world}_list_{}_t", wit_c_scalar(inner));
    }
    if ty.shape.byte_sequence() {
        let world = bindings
            .world
            .split('/')
            .next_back()
            .unwrap()
            .split('@')
            .next()
            .unwrap()
            .replace('-', "_");
        return format!(
            "{world}_{}",
            if matches!(ty.shape, Shape::Text { .. }) {
                "string_t"
            } else {
                "list_u8_t"
            }
        );
    }
    if let Some(variant) = variant_type(bindings, ty) {
        return if export {
            variant.export_c.clone()
        } else {
            variant.import_c.clone()
        };
    }
    match record_type(bindings, ty) {
        Some(record) if export => record.export_c.clone(),
        Some(record) => record.import_c.clone(),
        None => c_type(&ty.name).into(),
    }
}

fn result_c_type(
    bindings: &Prepared,
    function: &Function,
    ty: &BindingType,
    export: bool,
) -> String {
    let (ok, err) = ty.shape.result().unwrap();
    let prefix = if function.interface && export {
        "exports_"
    } else {
        ""
    };
    let wit_name = |ty: &BindingType| {
        if let Some((resource, _)) = resource_type(bindings, ty) {
            return format!("own_{}", names(&resource.wit_name).unwrap().1);
        }
        record_type(bindings, ty)
            .map(|record| record.wit_name.clone())
            .unwrap_or_else(|| ty.name.clone())
    };
    format!(
        "{prefix}{}_result_{}_{}_t",
        function.c_prefix,
        wit_c_scalar(&wit_name(ok)),
        wit_c_scalar(&wit_name(err))
    )
}

fn binder_parameters(bindings: &Prepared, function: &Function, export: bool) -> String {
    let mut parameters = function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, name)| {
            if name.shape.result().is_some() {
                return format!(
                    "{}* p{index}",
                    result_c_type(bindings, function, name, export)
                );
            }
            if let Some(inner) = name.shape.option() {
                return format!("{}* p{index}", binding_c_type(bindings, inner, export));
            }
            let ty = binding_c_type(bindings, name, export);
            format!(
                "{ty}{} p{index}",
                if name.shape.list_element().is_some()
                    || name.shape.record().is_some()
                    || name.shape.variant().is_some()
                    || name.shape.byte_sequence()
                {
                    "*"
                } else {
                    ""
                }
            )
        })
        .collect::<Vec<_>>();
    if let Some((ok, err)) = function.result.shape.result() {
        parameters.push(format!("{}* ret", binding_c_type(bindings, ok, export)));
        parameters.push(format!("{}* err", binding_c_type(bindings, err, export)));
    } else if let Some(inner) = function.result.shape.option() {
        parameters.push(format!("{}* ret", binding_c_type(bindings, inner, export)));
    } else if function.result.shape.list_element().is_some()
        || function.result.shape.byte_sequence()
        || function.result.shape.record().is_some()
        || function.result.shape.variant().is_some()
    {
        parameters.push(format!(
            "{}* ret",
            binding_c_type(bindings, &function.result, export)
        ));
    }
    parameters.join(", ")
}

fn zeo_parameters(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
    raw_resource_results: bool,
) -> String {
    function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let raw = if raw_resource_results {
                bindings
                    .records
                    .iter()
                    .find(|record| {
                        name.shape.record() == Some(record.wit_id)
                            && record_owns_resource(record, &bindings.resources)
                    })
                    .map(raw_record_name)
                    .or_else(|| {
                        bindings
                            .variants
                            .iter()
                            .find(|variant| {
                                name.shape.variant() == Some(variant.wit_id)
                                    && variant_owns_resource(variant, &bindings.resources)
                            })
                            .map(raw_variant_name)
                    })
                    .or_else(|| {
                        owned_resource_result(&bindings.resources, name).map(|(_, raw)| raw)
                    })
                    .unwrap_or_else(|| name.name.clone())
            } else {
                name.name.clone()
            };
            format!("{} p{index}", zeo_c_type(bindings, types, name, Some(&raw)))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn variant_to_c(
    bindings: &Prepared,
    variant: &Variant,
    zeo: &str,
    output: &str,
    export: bool,
) -> String {
    let c_ty = if export {
        &variant.export_c
    } else {
        &variant.import_c
    };
    let mut source = format!(
        "  if ({zeo}.tag >= {}) abort();\n  {c_ty} {output} = {{0}}; {output}.tag = (uint8_t){zeo}.tag;\n",
        variant.cases.len()
    );
    for (index, (name, payload)) in variant.cases.iter().enumerate() {
        if let Some(payload) = payload {
            if let Some((resource, _)) = resource(bindings, payload) {
                if export && resource.exported {
                    let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                    source.push_str(&format!("  if ({zeo}.tag == {index}) {{ {stem}_t* rep = malloc(sizeof(*rep)); if (!rep) abort(); rep->value = {zeo}.payload.v{index}.f0; rep->transferred = false; {output}.val.{name} = {stem}_new(rep); }}\n"));
                } else {
                    source.push_str(&format!("  if ({zeo}.tag == {index}) {output}.val.{name} = ({}){{{zeo}.payload.v{index}.f0}};\n", resource.import_c));
                }
            } else if c_type(payload) == "void" {
                source.push_str(&format!("  if ({zeo}.tag == {index}) memcpy(&{output}.val.{name}, &{zeo}.payload.v{index}.f0, sizeof({output}.val.{name}));\n"));
            } else {
                source.push_str(&format!(
                    "  if ({zeo}.tag == {index}) {output}.val.{name} = {zeo}.payload.v{index}.f0;\n"
                ));
            }
        }
    }
    source
}

fn variant_from_c(
    bindings: &Prepared,
    variant: &Variant,
    zeo_ty: &str,
    input: &str,
    output: &str,
    export: bool,
) -> String {
    let mut source = format!(
        "  if ({input}.tag >= {}) abort();\n  {zeo_ty} {output} = {{0}}; {output}.tag = {input}.tag;\n",
        variant.cases.len()
    );
    for (index, (name, payload)) in variant.cases.iter().enumerate() {
        if let Some(payload) = payload {
            if let Some((resource, _)) = resource(bindings, payload) {
                if export && resource.exported {
                    let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                    source.push_str(&format!("  if ({input}.tag == {index}) {{ {stem}_t* rep = {stem}_rep({input}.val.{name}); if (!rep) abort(); {output}.payload.v{index}.f0 = rep->value; rep->transferred = true; {}({input}.val.{name}); }}\n", resource.drop_c));
                } else {
                    source.push_str(&format!("  if ({input}.tag == {index}) {output}.payload.v{index}.f0 = {input}.val.{name}.__handle;\n"));
                }
            } else if c_type(payload) == "void" {
                source.push_str(&format!("  if ({input}.tag == {index}) memcpy(&{output}.payload.v{index}.f0, &{input}.val.{name}, sizeof({input}.val.{name}));\n"));
            } else {
                source.push_str(&format!("  if ({input}.tag == {index}) {output}.payload.v{index}.f0 = {input}.val.{name};\n"));
            }
        }
    }
    source
}

fn sequence_to_c(bindings: &Prepared, name: &BindingType, input: &str, output: &str) -> String {
    format!(
        "  {} {output} = {{ (uint8_t*){input}.data, {input}.length }};\n",
        binding_c_type(bindings, name, false)
    )
}

fn sequence_from_c(input: &str, output: &str, text: bool, owned: bool) -> String {
    let mut source = format!("  if ({input}.len && !{input}.ptr) abort();\n");
    if text {
        source.push_str(&format!(
            "  if (!zeo_text_valid((zeo_slice){{{input}.ptr, {input}.len}})) abort();\n"
        ));
    }
    if owned {
        source.push_str(&format!("  zeo_buffer {output} = {{0}}; {output}.length = {input}.len; {output}.data = {input}.len ? {input}.ptr : malloc(1); if (!{output}.data) abort();\n"));
    } else {
        source.push_str(&format!(
            "  zeo_slice {output} = {{{input}.ptr, {input}.len}};\n"
        ));
    }
    source
}

fn typed_list_from_c(
    bindings: &Prepared,
    name: &BindingType,
    input: &str,
    output: &str,
    zeo_type: &str,
    release_input: bool,
) -> String {
    let c_element = if let Shape::List(inner) = &name.shape {
        binding_c_type(bindings, inner, !release_input)
    } else {
        let world = bindings
            .world
            .split('/')
            .next_back()
            .unwrap()
            .split('@')
            .next()
            .unwrap()
            .replace('-', "_");
        format!("{world}_map_u32_u32_entry_t")
    };
    let mut source = format!(
        "  if ({input}.len && !{input}.ptr) abort();\n  {zeo_type} {output} = {{0}};\n  if ({input}.len > SIZE_MAX / sizeof(*{output}.data)) abort();\n  {output}.data = calloc({input}.len ? {input}.len : 1, sizeof(*{output}.data)); if (!{output}.data) abort();\n  {output}.capacity = {output}.length = {input}.len; {output}.heap = true;\n  _Static_assert(sizeof({c_element}) == sizeof({output}.data[0].payload.value), \"WIT list element size mismatch\");\n  for (size_t i = 0; i < {input}.len; ++i) {{ memcpy(&{output}.data[i].payload.value, &{input}.ptr[i], sizeof({c_element})); {output}.data[i].used = true; }}\n"
    );
    if matches!(name.shape, Shape::Map) {
        source.push_str(&format!("  for (size_t i = 0; i < {input}.len; ++i) for (size_t j = 0; j < i; ++j) if ({input}.ptr[i].key == {input}.ptr[j].key) abort();\n"));
    }
    if release_input {
        source.push_str(&format!("  if ({input}.len) free({input}.ptr);\n"));
    }
    source
}

fn typed_list_to_c(
    bindings: &Prepared,
    name: &BindingType,
    input: &str,
    output: &str,
    export: bool,
) -> String {
    let c_list = binding_c_type(bindings, name, export);
    let mut source = format!(
        "  {c_list} {output} = {{0}};\n  if ({input}.length > SIZE_MAX / sizeof(*{output}.ptr)) abort();\n  if ({input}.length && !{input}.data) abort();\n  {output}.len = {input}.length; if ({output}.len) {{ {output}.ptr = malloc({output}.len * sizeof(*{output}.ptr)); if (!{output}.ptr) abort(); }}\n  _Static_assert(sizeof(*{output}.ptr) == sizeof({input}.data[0].payload.value), \"WIT list element size mismatch\");\n  for (size_t i = 0; i < {output}.len; ++i) {{ if (!{input}.data[i].used) abort(); memcpy(&{output}.ptr[i], &{input}.data[i].payload.value, sizeof(*{output}.ptr)); {input}.data[i].used = false; }}\n  if ({input}.heap) free({input}.data);\n"
    );
    if matches!(name.shape, Shape::Map) {
        source.push_str(&format!("  for (size_t i = 0; i < {output}.len; ++i) for (size_t j = 0; j < i; ++j) if ({output}.ptr[i].key == {output}.ptr[j].key) abort();\n"));
    }
    if !export {
        source.push_str(&format!(
            "  /* {output} is released after the imported call. */\n"
        ));
    }
    source
}

fn import_bridge(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
) -> String {
    let raw_result = owned_resource_result(&bindings.resources, &function.result)
        .map(|(_, raw)| raw)
        .or_else(|| {
            bindings
                .variants
                .iter()
                .find(|variant| {
                    function.result.shape.variant() == Some(variant.wit_id)
                        && variant_owns_resource(variant, &bindings.resources)
                })
                .map(raw_variant_name)
        })
        .unwrap_or_else(|| function.result.name.clone());
    let mut source = format!(
        "{} {}({}) {{\n",
        zeo_c_type(bindings, types, &function.result, Some(&raw_result)),
        function.c_name,
        zeo_parameters(bindings, types, function, true)
    );
    let mut arguments = Vec::new();
    let mut cleanup = String::new();
    for (index, name) in function.parameters.iter().enumerate() {
        if let Some((resource, borrowed)) = resource_type(bindings, name) {
            let ty = if borrowed {
                &resource.borrow_c
            } else {
                &resource.import_c
            };
            source.push_str(&format!("  {ty} c{index} = {{p{index}}};\n"));
            arguments.push(format!("c{index}"));
        } else if name.shape.result().is_some() {
            source.push_str(&format!("  if (p{index}.tag > 1) abort();\n"));
            source.push_str(&format!(
                "  {} c{index} = {{0}}; c{index}.is_err = p{index}.tag == 1;\n",
                result_c_type(bindings, function, name, false)
            ));
            let (ok, err) = name.shape.result().unwrap();
            for (arm, field, tag) in [(ok, "ok", 0), (err, "err", 1)] {
                if let Some((resource, _)) = resource_type(bindings, arm) {
                    source.push_str(&format!("  if (p{index}.tag == {tag}) c{index}.val.{field} = ({}){{p{index}.payload.v{tag}.f0}};\n", resource.import_c));
                } else if record_type(bindings, arm).is_some() {
                    source.push_str(&format!("  if (p{index}.tag == {tag}) memcpy(&c{index}.val.{field}, &p{index}.payload.v{tag}.f0, sizeof(c{index}.val.{field}));\n"));
                } else {
                    source.push_str(&format!("  if (p{index}.tag == {tag}) c{index}.val.{field} = p{index}.payload.v{tag}.f0;\n"));
                }
            }
            arguments.push(format!("&c{index}"));
        } else if let Some(inner) = name.shape.option() {
            source.push_str(&format!("  if (p{index}.tag > 1) abort();\n"));
            if record_type(bindings, inner).is_some() {
                source.push_str(&format!("  {} c{index}; if (p{index}.tag) memcpy(&c{index}, &p{index}.payload.v1.f0, sizeof(c{index}));\n", binding_c_type(bindings, inner, false)));
                arguments.push(format!("p{index}.tag ? &c{index} : NULL"));
            } else {
                arguments.push(format!("p{index}.tag ? &p{index}.payload.v1.f0 : NULL"));
            }
        } else if name.shape.list_element().is_some() {
            source.push_str(&typed_list_to_c(
                bindings,
                name,
                &format!("p{index}"),
                &format!("c{index}"),
                false,
            ));
            arguments.push(format!("&c{index}"));
            cleanup.push_str(&format!("  free(c{index}.ptr);\n"));
        } else if name.shape.byte_sequence() {
            source.push_str(&sequence_to_c(
                bindings,
                name,
                &format!("p{index}"),
                &format!("c{index}"),
            ));
            arguments.push(format!("&c{index}"));
        } else if let Some(variant) = variant_type(bindings, name) {
            source.push_str(&variant_to_c(
                bindings,
                variant,
                &format!("p{index}"),
                &format!("c{index}"),
                false,
            ));
            arguments.push(format!("&c{index}"));
        } else if let Some(record) = record_type(bindings, name) {
            source.push_str(&format!(
                "  {} c{index}; memcpy(&c{index}, &p{index}, sizeof(c{index}));\n",
                record.import_c
            ));
            arguments.push(format!("&c{index}"));
        } else {
            arguments.push(format!("p{index}"));
        }
    }
    if let Some((resource, _)) = resource_type(bindings, &function.result) {
        source.push_str(&format!(
            "  {} result = {}({});\n  return result.__handle;\n",
            resource.import_c,
            function.binder_name,
            arguments.join(", ")
        ));
    } else if let Some((ok, err)) = function.result.shape.result() {
        source.push_str(&format!(
            "  {} c_ok; {} c_err;\n",
            binding_c_type(bindings, ok, false),
            binding_c_type(bindings, err, false)
        ));
        arguments.push("&c_ok".into());
        arguments.push("&c_err".into());
        source.push_str(&format!(
            "  bool is_ok = {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
        let raw_result = owned_resource_result(&bindings.resources, &function.result)
            .map_or_else(|| function.result.name.clone(), |(_, raw)| raw);
        source.push_str(&format!(
            "  {} result = {{0}}; result.tag = is_ok ? 0 : 1;\n",
            types[&raw_result]
        ));
        for (arm, field, tag) in [(ok, "ok", 0), (err, "err", 1)] {
            if resource_type(bindings, arm).is_some() {
                source.push_str(&format!(
                    "  if (result.tag == {tag}) result.payload.v{tag}.f0 = c_{field}.__handle;\n"
                ));
            } else if record_type(bindings, arm).is_some() {
                source.push_str(&format!("  if (result.tag == {tag}) memcpy(&result.payload.v{tag}.f0, &c_{field}, sizeof(c_{field}));\n"));
            } else {
                source.push_str(&format!(
                    "  if (result.tag == {tag}) result.payload.v{tag}.f0 = c_{field};\n"
                ));
            }
        }
        source.push_str("  return result;\n");
    } else if let Some(inner) = function.result.shape.option() {
        source.push_str(&format!(
            "  {} c_ret;\n",
            binding_c_type(bindings, inner, false)
        ));
        arguments.push("&c_ret".into());
        source.push_str(&format!(
            "  bool is_some = {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
        if record_type(bindings, inner).is_some() {
            source.push_str(&format!("  {} result = {{0}}; if (is_some) {{ result.tag = 1; memcpy(&result.payload.v1.f0, &c_ret, sizeof(c_ret)); }} return result;\n", types[&function.result.name]));
        } else {
            source.push_str(&format!("  {} result = {{0}}; if (is_some) {{ result.tag = 1; result.payload.v1.f0 = c_ret; }} return result;\n", types[&function.result.name]));
        }
    } else if function.result.shape.byte_sequence() {
        source.push_str(&format!(
            "  {} c_ret;\n",
            binding_c_type(bindings, &function.result, false)
        ));
        arguments.push("&c_ret".into());
        source.push_str(&format!(
            "  {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
        source.push_str(&sequence_from_c(
            "c_ret",
            "result",
            matches!(function.result.shape, Shape::Text { .. }),
            true,
        ));
        source.push_str("  return result;\n");
    } else if function.result.shape.list_element().is_some() {
        source.push_str(&format!(
            "  {} c_ret;\n",
            binding_c_type(bindings, &function.result, false)
        ));
        arguments.push("&c_ret".into());
        source.push_str(&format!(
            "  {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
        source.push_str(&typed_list_from_c(
            bindings,
            &function.result,
            "c_ret",
            "result",
            &types[&function.result.name],
            true,
        ));
        source.push_str("  return result;\n");
    } else if let Some(variant) = variant_type(bindings, &function.result) {
        source.push_str(&format!("  {} c_ret;\n", variant.import_c));
        arguments.push("&c_ret".into());
        source.push_str(&format!(
            "  {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
        source.push_str(&variant_from_c(
            bindings,
            variant,
            &types[&raw_result],
            "c_ret",
            "result",
            false,
        ));
        source.push_str("  return result;\n");
    } else if let Some(record) = record_type(bindings, &function.result) {
        source.push_str(&format!("  {} c_ret;\n", record.import_c));
        arguments.push("&c_ret".into());
        source.push_str(&format!(
            "  {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
        source.push_str(&format!(
            "  {} result; memcpy(&result, &c_ret, sizeof(result)); return result;\n",
            types[&function.result.name]
        ));
    } else if matches!(function.result.shape, Shape::Void) {
        source.push_str(&format!(
            "  {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
    } else if cleanup.is_empty() {
        source.push_str(&format!(
            "  return {}({});\n",
            function.binder_name,
            arguments.join(", ")
        ));
    } else {
        source.push_str(&format!(
            "  {} result = {}({});\n",
            c_type(&function.result.name),
            function.binder_name,
            arguments.join(", ")
        ));
        source.push_str(&cleanup);
        source.push_str("  return result;\n");
    }
    source.push_str("}\n");
    source
}

fn export_bridge(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
    symbol: &str,
) -> String {
    let zeo_result = zeo_c_type(bindings, types, &function.result, None);
    let mut source = format!(
        "extern {zeo_result} {symbol}({});\n",
        zeo_parameters(bindings, types, function, false)
    );
    let binder_result =
        if function.result.shape.result().is_some() || function.result.shape.option().is_some() {
            "bool".into()
        } else if function.result.shape.list_element().is_some()
            || function.result.shape.byte_sequence()
            || function.result.shape.record().is_some()
            || function.result.shape.variant().is_some()
        {
            "void".into()
        } else {
            binding_c_type(bindings, &function.result, true)
        };
    source.push_str(&format!(
        "{binder_result} {}({}) {{\n",
        function.binder_name,
        binder_parameters(bindings, function, true)
    ));
    let mut arguments = Vec::new();
    for (index, name) in function.parameters.iter().enumerate() {
        if let Some((resource, borrowed)) = resource_type(bindings, name) {
            if resource.exported {
                if borrowed {
                    source.push_str(&format!("  if (!p{index}) abort();\n"));
                    arguments.push(format!("&p{index}->value"));
                } else {
                    let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                    source.push_str(&format!(
                        "  {stem}_t* rep{index} = {stem}_rep(p{index}); if (!rep{index}) abort();\n  {} z{index} = rep{index}->value; rep{index}->transferred = true; {}(p{index});\n",
                        types[&resource.name], resource.drop_c
                    ));
                    arguments.push(format!("z{index}"));
                }
            } else {
                arguments.push(format!("p{index}.__handle"));
            }
        } else if name.shape.result().is_some() {
            source.push_str(&format!(
                "  {} z{index} = {{0}}; z{index}.tag = p{index}->is_err ? 1 : 0;\n",
                types[&name.name]
            ));
            let (ok, err) = name.shape.result().unwrap();
            for (arm, field, tag) in [(ok, "ok", 0), (err, "err", 1)] {
                if let Some((resource, _)) = resource_type(bindings, arm) {
                    if resource.exported {
                        let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                        source.push_str(&format!("  if (z{index}.tag == {tag}) {{ {stem}_t* rep = {stem}_rep(p{index}->val.{field}); if (!rep) abort(); z{index}.payload.v{tag}.f0 = rep->value; rep->transferred = true; {}(p{index}->val.{field}); }}\n", resource.drop_c));
                    } else {
                        source.push_str(&format!("  if (z{index}.tag == {tag}) z{index}.payload.v{tag}.f0.handle = p{index}->val.{field}.__handle;\n"));
                    }
                } else if record_type(bindings, arm).is_some() {
                    source.push_str(&format!("  if (z{index}.tag == {tag}) memcpy(&z{index}.payload.v{tag}.f0, &p{index}->val.{field}, sizeof(p{index}->val.{field}));\n"));
                } else {
                    source.push_str(&format!("  if (z{index}.tag == {tag}) z{index}.payload.v{tag}.f0 = p{index}->val.{field};\n"));
                }
            }
            arguments.push(format!("z{index}"));
        } else if let Some(inner) = name.shape.option() {
            if record_type(bindings, inner).is_some() {
                source.push_str(&format!("  {} z{index} = {{0}}; if (p{index}) {{ z{index}.tag = 1; memcpy(&z{index}.payload.v1.f0, p{index}, sizeof(*p{index})); }}\n", types[&name.name]));
            } else {
                source.push_str(&format!("  {} z{index} = {{0}}; if (p{index}) {{ z{index}.tag = 1; z{index}.payload.v1.f0 = *p{index}; }}\n", types[&name.name]));
            }
            arguments.push(format!("z{index}"));
        } else if name.shape.list_element().is_some() {
            source.push_str(&typed_list_from_c(
                bindings,
                name,
                &format!("(*p{index})"),
                &format!("z{index}"),
                &types[&name.name],
                false,
            ));
            arguments.push(format!("z{index}"));
        } else if name.shape.byte_sequence() {
            source.push_str(&sequence_from_c(
                &format!("(*p{index})"),
                &format!("z{index}"),
                matches!(name.shape, Shape::Text { .. }),
                false,
            ));
            arguments.push(format!("z{index}"));
        } else if let Some(variant) = variant_type(bindings, name) {
            source.push_str(&variant_from_c(
                bindings,
                variant,
                &types[&name.name],
                &format!("(*p{index})"),
                &format!("z{index}"),
                true,
            ));
            arguments.push(format!("z{index}"));
        } else if let Some(record) = record_type(bindings, name)
            .filter(|record| record_exports_resource(record, &bindings.resources))
        {
            source.push_str(&format!("  {} z{index} = {{0}};\n", types[&name.name]));
            for (field_index, (field, ty)) in record.fields.iter().enumerate() {
                if let Some((resource, _)) = resource(bindings, ty) {
                    let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                    source.push_str(&format!("  {stem}_t* rep{index}_{field} = {stem}_rep(p{index}->{field}); if (!rep{index}_{field}) abort(); z{index}.f{field_index} = rep{index}_{field}->value; rep{index}_{field}->transferred = true; {}(p{index}->{field});\n", resource.drop_c));
                } else {
                    source.push_str(&format!("  z{index}.f{field_index} = p{index}->{field};\n"));
                }
            }
            arguments.push(format!("z{index}"));
        } else if record_type(bindings, name).is_some() {
            source.push_str(&format!(
                "  {} z{index}; memcpy(&z{index}, p{index}, sizeof(z{index}));\n",
                types[&name.name]
            ));
            arguments.push(format!("z{index}"));
        } else {
            arguments.push(format!("p{index}"));
        }
    }
    if let Some((resource, _)) = resource_type(bindings, &function.result)
        && resource.exported
    {
        let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
        source.push_str(&format!(
            "  {} value = {symbol}({});\n  {stem}_t* rep = malloc(sizeof(*rep)); if (!rep) abort();\n  rep->value = value; rep->transferred = false;\n  return {stem}_new(rep);\n",
            types[&resource.name], arguments.join(", ")
        ));
    } else if function.result.shape.result().is_some() {
        source.push_str(&format!(
            "  {zeo_result} result = {symbol}({}); if (result.tag > 1) abort();\n",
            arguments.join(", ")
        ));
        let (ok, err) = function.result.shape.result().unwrap();
        for (arm, output, tag) in [(ok, "ret", 0), (err, "err", 1)] {
            if let Some((resource, _)) =
                resource_type(bindings, arm).filter(|(resource, _)| resource.exported)
            {
                let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                source.push_str(&format!("  if (result.tag == {tag}) {{ {stem}_t* rep = malloc(sizeof(*rep)); if (!rep) abort(); rep->value = result.payload.v{tag}.f0; rep->transferred = false; *{output} = {stem}_new(rep); }}\n"));
            } else if record_type(bindings, arm).is_some() {
                source.push_str(&format!("  if (result.tag == {tag}) memcpy({output}, &result.payload.v{tag}.f0, sizeof(*{output}));\n"));
            } else {
                source.push_str(&format!(
                    "  if (result.tag == {tag}) *{output} = result.payload.v{tag}.f0;\n"
                ));
            }
        }
        source.push_str("  return result.tag == 0;\n");
    } else if let Some(inner) = function.result.shape.option() {
        if record_type(bindings, inner).is_some() {
            source.push_str(&format!("  {zeo_result} result = {symbol}({}); if (result.tag > 1) abort(); if (result.tag) memcpy(ret, &result.payload.v1.f0, sizeof(*ret)); return result.tag != 0;\n", arguments.join(", ")));
        } else {
            source.push_str(&format!("  {zeo_result} result = {symbol}({}); if (result.tag > 1) abort(); if (result.tag) *ret = result.payload.v1.f0; return result.tag != 0;\n", arguments.join(", ")));
        }
    } else if function.result.shape.list_element().is_some() {
        source.push_str(&format!(
            "  {zeo_result} result = {symbol}({});\n",
            arguments.join(", ")
        ));
        source.push_str(&typed_list_to_c(
            bindings,
            &function.result,
            "result",
            "c_ret",
            true,
        ));
        source.push_str("  *ret = c_ret;\n");
    } else if function.result.shape.byte_sequence() {
        source.push_str(&format!(
            "  {zeo_result} result = {symbol}({});\n",
            arguments.join(", ")
        ));
        if matches!(function.result.shape, Shape::Text { .. }) {
            source.push_str(
                "  if (!zeo_text_valid((zeo_slice){result.data, result.length})) abort();\n",
            );
        }
        source.push_str("  if (result.length && !result.data) abort();\n");
        source.push_str("  ret->len = result.length; if (!result.length) { ret->ptr = NULL; zeo_release(result); } else if (!result.allocator) { ret->ptr = result.data; } else { ret->ptr = malloc(result.length); if (!ret->ptr) abort(); memcpy(ret->ptr, result.data, result.length); zeo_release(result); }\n");
    } else if let Some(variant) = variant_type(bindings, &function.result) {
        source.push_str(&format!(
            "  {zeo_result} result = {symbol}({});\n",
            arguments.join(", ")
        ));
        source.push_str(&variant_to_c(bindings, variant, "result", "c_ret", true));
        source.push_str("  *ret = c_ret;\n");
    } else if let Some(record) = record_type(bindings, &function.result)
        .filter(|record| record_exports_resource(record, &bindings.resources))
    {
        source.push_str(&format!(
            "  {zeo_result} result = {symbol}({});\n  {} c_ret = {{0}};\n",
            arguments.join(", "),
            record.export_c
        ));
        for (field_index, (field, ty)) in record.fields.iter().enumerate() {
            if let Some((resource, _)) = resource(bindings, ty) {
                let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                source.push_str(&format!("  {stem}_t* rep_{field} = malloc(sizeof(*rep_{field})); if (!rep_{field}) abort(); rep_{field}->value = result.f{field_index}; rep_{field}->transferred = false; c_ret.{field} = {stem}_new(rep_{field});\n"));
            } else {
                source.push_str(&format!("  c_ret.{field} = result.f{field_index};\n"));
            }
        }
        source.push_str("  *ret = c_ret;\n");
    } else if record_type(bindings, &function.result).is_some() {
        source.push_str(&format!(
            "  {zeo_result} result = {symbol}({}); memcpy(ret, &result, sizeof(result));\n",
            arguments.join(", ")
        ));
    } else {
        source.push_str(&format!(
            "  {}{symbol}({});\n",
            if matches!(function.result.shape, Shape::Void) {
                ""
            } else {
                "return "
            },
            arguments.join(", ")
        ));
    }
    source.push_str("}\n");
    source
}

fn async_scalar_export_bridge(
    bindings: &Prepared,
    function: &Function,
    implementation: &check::Function,
    world_c: &str,
) -> String {
    let frame = format!("{}_frame", implementation.symbol);
    let mut source = format!(
        "extern bool {}_poll({frame} *zeo_frame);\n",
        implementation.symbol
    );
    let state = format!("{}_state", function.binder_name);
    let returned = if let Some((ok, _)) = function.result.shape.result() {
        let result = result_c_type(bindings, function, &function.result, true);
        if let Some((resource, _)) =
            resource_type(bindings, ok).filter(|(resource, _)| resource.exported)
        {
            let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
            format!(
                "  if (zeo_frame->result.tag > 1) abort();\n  {result} value = {{0}}; value.is_err = zeo_frame->result.tag == 1; if (value.is_err) value.val.err = zeo_frame->result.payload.v1.f0; else {{ {stem}_t* rep = malloc(sizeof(*rep)); if (!rep) abort(); rep->value = zeo_frame->result.payload.v0.f0; rep->transferred = false; value.val.ok = {stem}_new(rep); }}\n  {}_return(value);\n",
                function.binder_name
            )
        } else {
            format!(
                "  if (zeo_frame->result.tag > 1) abort();\n  {result} value = {{0}}; value.is_err = zeo_frame->result.tag == 1; if (value.is_err) value.val.err = zeo_frame->result.payload.v1.f0; else value.val.ok = zeo_frame->result.payload.v0.f0;\n  {}_return(value);\n",
                function.binder_name
            )
        }
    } else if matches!(function.result.shape, Shape::Void) {
        format!("  {}_return();\n", function.binder_name)
    } else {
        format!("  {}_return(zeo_frame->result);\n", function.binder_name)
    };
    // WASI SDK C TLS is scoped to the implicit component thread and survives
    // stackless callback turns, including cancellation events with no handle.
    source.push_str(&format!(
        "typedef struct {state} {{ app_waitable_set_t set; wasip3_subtask_t timer; bool cancelled; {frame} frame; }} {state};\nstatic _Thread_local {state} *{state}_current;\nstatic void {state}_drop({state} *entry) {{ if ({state}_current != entry) abort(); {state}_current = NULL; app_waitable_set_drop(entry->set); free(entry); }}\nstatic app_callback_code_t {state}_wait({state} *entry) {{ if (entry->timer || zeo_wit_pending(&entry->set)) return APP_CALLBACK_CODE_WAIT(entry->set); wasip3_subtask_status_t status = monotonic_clock_wait_for(1000000); if (WASIP3_SUBTASK_STATE(status) == WASIP3_SUBTASK_RETURNED) return APP_CALLBACK_CODE_YIELD; if (WASIP3_SUBTASK_STATE(status) != WASIP3_SUBTASK_STARTED) abort(); entry->timer = WASIP3_SUBTASK_HANDLE(status); app_waitable_join(entry->timer, entry->set); return APP_CALLBACK_CODE_WAIT(entry->set); }}\n"
    ));
    source.push_str(&format!(
        "app_callback_code_t {}({}) {{\n  if ({state}_current) abort();\n  {state} *entry = calloc(1, sizeof(*entry)); if (!entry) abort();\n  entry->set = app_waitable_set_new();\n  {state}_current = entry;\n  {frame} *zeo_frame = &entry->frame;\n",
        function.binder_name,
        function
            .parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("{} p{index}", binding_c_type(bindings, ty, true)))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    for (index, (id, _)) in implementation.parameters.iter().enumerate() {
        if let Some((resource, _)) = resource_type(bindings, &function.parameters[index]) {
            let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
            source.push_str(&format!(
                "  {stem}_t* rep{index} = {stem}_rep(p{index}); if (!rep{index}) abort(); zeo_frame->zeo_v{id} = rep{index}->value; rep{index}->transferred = true; {}(p{index});\n",
                resource.drop_c
            ));
        } else {
            source.push_str(&format!("  zeo_frame->zeo_v{id} = p{index};\n"));
        }
    }
    source.push_str(&format!(
        "  zeo_wit_current_set = &entry->set; bool ready = {}_poll(zeo_frame); zeo_wit_current_set = NULL;\n  if (!ready) return {state}_wait(entry);\n",
        implementation.symbol
    ));
    source.push_str(&returned);
    source.push_str(&format!(
        "  {state}_drop(entry); return APP_CALLBACK_CODE_EXIT;\n}}\n"
    ));
    source.push_str(&format!(
        "app_callback_code_t {}_callback(app_event_t *event) {{\n  {state} *entry = {state}_current; if (!entry) abort();\n  if (event->event >= APP_EVENT_SUBTASK && event->event <= APP_EVENT_FUTURE_WRITE) {{\n    if (event->event == APP_EVENT_SUBTASK && entry->timer == event->waitable) {{ app_subtask_drop(entry->timer); entry->timer = 0; }}\n    else if (!zeo_wit_native_complete(event->waitable, &entry->set, event->event, event->code)) {{ if (event->event != APP_EVENT_SUBTASK) abort(); zeo_wit_async_call *call = zeo_wit_async_calls; while (call && call->handle != event->waitable) call = call->next; if (!call || call->set != &entry->set) abort(); if (event->code == WASIP3_SUBTASK_STARTED) call->starting = false; else {{ call->terminal = event->code; call->ready = true; app_subtask_drop(call->handle); call->handle = 0; }} }}\n  }}\n  else if (event->event == APP_EVENT_CANCEL) {{ entry->cancelled = true; zeo_wit_cancel_native_waits(&entry->set); zeo_wit_cancel_imports(&entry->set); if (entry->timer || zeo_wit_pending(&entry->set)) return APP_CALLBACK_CODE_WAIT(entry->set); }}\n  else if (event->event == APP_EVENT_NONE) {{ if (entry->timer) abort(); }}\n  else abort();\n  {frame} *zeo_frame = &entry->frame;\n  zeo_wit_current_set = &entry->set; bool ready = {}_poll(zeo_frame); zeo_wit_current_set = NULL;\n  if (!ready) return {state}_wait(entry);\n  if (entry->cancelled) {{ {state}_drop(entry); app_task_cancel(); return APP_CALLBACK_CODE_EXIT; }}\n",
        function.binder_name,
        implementation.symbol
    ));
    source.push_str(&returned);
    source.push_str(&format!(
        "  {state}_drop(entry); return APP_CALLBACK_CODE_EXIT;\n}}\n"
    ));
    source
        .replace("app_", &format!("{world_c}_"))
        .replace("APP_", &format!("{}_", world_c.to_ascii_uppercase()))
}

fn async_scalar_import_bridge(
    bindings: &Prepared,
    types: &std::collections::BTreeMap<String, String>,
    function: &Function,
    world_c: &str,
) -> String {
    let parameters = function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            format!(
                "{} p{index}",
                if resource_type(bindings, ty).is_some() {
                    "int32_t"
                } else {
                    c_type(&ty.name)
                }
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let native_parameters = function
        .parameters
        .iter()
        .enumerate()
        .filter_map(|(index, ty)| {
            resource_type(bindings, ty)
                .map(|(resource, _)| format!("{} c{index} = {{p{index}}}; ", resource.import_c))
        })
        .collect::<String>();
    let owned_parameters = function
        .parameters
        .iter()
        .enumerate()
        .filter_map(|(index, ty)| {
            resource_type(bindings, ty).map(|(resource, _)| (index, resource))
        })
        .collect::<Vec<_>>();
    let captured = if owned_parameters.is_empty() {
        String::new()
    } else {
        let values = owned_parameters
            .iter()
            .enumerate()
            .map(|(slot, (index, _))| format!("call->owned[{slot}] = p{index}; "))
            .collect::<String>();
        format!(
            "call->owned = calloc({}, sizeof(*call->owned)); if (!call->owned) abort(); {values}",
            owned_parameters.len()
        )
    };
    let cleanup = if owned_parameters.is_empty() {
        String::new()
    } else {
        let drops = owned_parameters
            .iter()
            .enumerate()
            .map(|(slot, (_, resource))| {
                format!(
                    "{}(({}){{call->owned[{slot}]}}); ",
                    resource.drop_c, resource.import_c
                )
            })
            .collect::<String>();
        format!(
            "if (call->starting && call->terminal == WASIP3_SUBTASK_RETURNED_CANCELLED) {{ {drops} }} free(call->owned); "
        )
    };
    let arguments = function
        .parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            if resource_type(bindings, ty).is_some() {
                format!("c{index}")
            } else {
                format!("p{index}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let native_arguments = if matches!(function.result.shape, Shape::Void) {
        arguments
    } else if arguments.is_empty() {
        "(void *)&call->result".into()
    } else {
        format!("{arguments}, (void *)&call->result")
    };
    let owned_result = resource_type(bindings, &function.result).is_some();
    let result = if owned_result {
        "zeo_wit_async_resource_outcome"
    } else {
        types
            .get(&function.result.name)
            .map(String::as_str)
            .unwrap_or_else(|| c_type(&function.result.name))
    };
    let mut source = format!(
        "void *{}({parameters}) {{ zeo_wit_async_call *call = calloc(1, sizeof(*call)); if (!call) abort(); {captured}{native_parameters}wasip3_subtask_status_t status = {}({native_arguments}); switch (WASIP3_SUBTASK_STATE(status)) {{ case WASIP3_SUBTASK_RETURNED: call->ready = true; call->terminal = WASIP3_SUBTASK_RETURNED; break; case WASIP3_SUBTASK_STARTING: call->starting = true; __attribute__((fallthrough)); case WASIP3_SUBTASK_STARTED: if (!zeo_wit_current_set) abort(); call->handle = WASIP3_SUBTASK_HANDLE(status); call->set = zeo_wit_current_set; app_waitable_join(call->handle, *call->set); call->next = zeo_wit_async_calls; zeo_wit_async_calls = call; break; default: abort(); }} return call; }}\nbool {}_ready(void *raw) {{ zeo_wit_async_call *call = raw; if (!call) abort(); return call->ready; }}\n{result} {}_release(void *raw) {{ zeo_wit_async_call *call = raw; if (!call || !call->ready || (call->terminal != WASIP3_SUBTASK_RETURNED && call->terminal != WASIP3_SUBTASK_RETURNED_CANCELLED)) abort(); zeo_wit_async_call **slot = &zeo_wit_async_calls; while (*slot && *slot != call) slot = &(*slot)->next; if (*slot) *slot = call->next; {cleanup}",
        function.c_name, function.binder_name, function.c_name, function.c_name
    );
    if let Some((resource, _)) = resource_type(bindings, &function.result) {
        source.push_str(&format!("{result} outcome = {{0}}; outcome.status = call->terminal == WASIP3_SUBTASK_RETURNED ? 0 : 1; if (!outcome.status) {{ {} value; memcpy(&value, &call->result, sizeof(value)); outcome.handle = value.__handle; }} free(call); return outcome; }}\n", resource.import_c));
    } else if function.result.shape.result().is_some() {
        let raw = result_c_type(bindings, function, &function.result, false);
        source.push_str(&format!("_Static_assert(sizeof({raw}) <= sizeof(call->result), \"async WIT result storage\"); {raw} value; memcpy(&value, &call->result, sizeof(value)); {result} output = {{0}}; output.tag = value.is_err ? 1 : 0; if (value.is_err) output.payload.v1.f0 = value.val.err; else output.payload.v0.f0 = value.val.ok; free(call); return output; }}\n"));
    } else if matches!(function.result.shape, Shape::Void) {
        source.push_str("free(call); return; }\n");
    } else {
        source.push_str(&format!("{result} value; memcpy(&value, &call->result, sizeof(value)); free(call); return value; }}\n"));
    }
    source.replace("app_", &format!("{world_c}_"))
}

fn binding_type_name(program: &check::Program, bindings: &Prepared, ty: check::Type) -> String {
    let mut name = program.types.name(ty);
    for binding in bindings
        .records
        .iter()
        .map(|record| &record.name)
        .chain(bindings.variants.iter().map(|variant| &variant.name))
        .chain(bindings.resources.iter().map(|resource| &resource.name))
    {
        if let Some(definition) = program
            .types
            .definitions
            .iter()
            .find(|definition| definition.name.ends_with(&format!("::{}", binding)))
        {
            name = name.replace(&definition.name, binding);
        }
    }
    name
}

fn export_adapters(
    bindings: &Prepared,
    program: &check::Program,
    project: &project::Project,
) -> Result<String, crate::diagnostics::Failure> {
    let world_c = bindings
        .world
        .split('/')
        .next_back()
        .unwrap()
        .split('@')
        .next()
        .unwrap()
        .replace('-', "_");
    let mut source =
        format!("#include \"{world_c}.h\"\n#include <string.h>\n#include <stdlib.h>\n");
    source.push_str("#include <wasi/__generated_wasip3.h>\n");
    source.push_str(
        "typedef struct { uint32_t status; int32_t handle; } zeo_wit_async_resource_outcome;\n",
    );
    source.push_str("typedef struct { uint8_t reserved; } zeo_heap_allocator;\ntypedef struct { uint8_t *data; uintptr_t capacity; bool used; } zeo_fixed_allocator;\ntypedef struct { zeo_fixed_allocator *allocator; uint8_t *data; uintptr_t length; } zeo_buffer;\ntypedef struct { const uint8_t *data; uintptr_t length; } zeo_slice;\ntypedef struct { uint8_t *data; uintptr_t length; } zeo_slice_mut;\n");
    // wasi-sdk and wit-bindgen share the Component Model callback event codes.
    source.push_str("typedef struct zeo_wit_native_wait { struct zeo_wit_native_wait *next; uint32_t handle; uint32_t event; uint32_t *set; void (*complete)(void *, uint32_t); void (*cancel)(void *); void *context; bool pending; bool cancel_requested; } zeo_wit_native_wait;\nstatic zeo_wit_native_wait *zeo_wit_native_waits;\nstatic uint32_t *zeo_wit_current_set;\nbool zeo_wit_register_waitable(uint32_t handle, uint32_t event, void (*complete)(void *, uint32_t), void (*cancel)(void *), void *context) { if (!zeo_wit_current_set) return false; if (event < WASIP3_EVENT_SUBTASK || event > WASIP3_EVENT_FUTURE_WRITE) abort(); zeo_wit_native_wait *wait = calloc(1, sizeof(*wait)); if (!wait) abort(); wait->handle = handle; wait->event = event; wait->set = zeo_wit_current_set; wait->complete = complete; wait->cancel = cancel; wait->context = context; wait->pending = true; wait->next = zeo_wit_native_waits; zeo_wit_native_waits = wait; wasip3_waitable_join(handle, *wait->set); return true; }\nbool zeo_wit_register_subtask(uint32_t handle, void (*complete)(void *, uint32_t), void *context) { return zeo_wit_register_waitable(handle, WASIP3_EVENT_SUBTASK, complete, NULL, context); }\nvoid zeo_wit_unregister_waitable(uint32_t handle) { zeo_wit_native_wait **slot = &zeo_wit_native_waits; while (*slot && (*slot)->handle != handle) slot = &(*slot)->next; if (!*slot) abort(); zeo_wit_native_wait *wait = *slot; *slot = wait->next; free(wait); }\nvoid zeo_wit_unregister_subtask(uint32_t handle) { zeo_wit_unregister_waitable(handle); }\nstatic bool zeo_wit_native_pending(uint32_t *set) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->set == set && wait->pending) return true; return false; }\nstatic void zeo_wit_cancel_native_waits(uint32_t *set) { zeo_wit_native_wait *wait = zeo_wit_native_waits; while (wait) { zeo_wit_native_wait *next = wait->next; if (wait->set == set && wait->pending && wait->cancel && !wait->cancel_requested) { wait->cancel_requested = true; wait->cancel(wait->context); } wait = next; } }\nstatic bool zeo_wit_native_complete(uint32_t handle, uint32_t *set, uint32_t event, uint32_t code) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->handle == handle && wait->set == set && wait->pending) { if (wait->event != event) abort(); wait->pending = false; wait->complete(wait->context, code); return true; } return false; }\n");
    source.push_str("void zeo_wit_detach_waitable(uint32_t handle) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->handle == handle && wait->pending) { wasip3_waitable_join(handle, 0); return; } abort(); }\nvoid zeo_wit_rejoin_waitable(uint32_t handle) { for (zeo_wit_native_wait *wait = zeo_wit_native_waits; wait; wait = wait->next) if (wait->handle == handle && wait->pending) { wasip3_waitable_join(handle, *wait->set); return; } abort(); }\nvoid zeo_wit_detach_subtask(uint32_t handle) { zeo_wit_detach_waitable(handle); }\nvoid zeo_wit_rejoin_subtask(uint32_t handle) { zeo_wit_rejoin_waitable(handle); }\n");
    if bindings
        .imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureU32))
    {
        source.push_str(
            &r#"typedef struct { uint32_t status; uint32_t value; } zeo_wit_future_outcome;
typedef struct { uint32_t handle; uint32_t value; uint32_t code; bool ready; bool registered; } zeo_wit_future_read;
static void zeo_wit_future_complete(void *raw, uint32_t code) { zeo_wit_future_read *read = raw; read->code = code; read->ready = true; }
static void zeo_wit_future_cancel(void *raw) {
  zeo_wit_future_read *read = raw;
  zeo_wit_detach_waitable(read->handle);
  uint32_t code = hello_future_u32_cancel_read(read->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(read->handle); return; }
  read->code = code;
  read->ready = true;
  zeo_wit_unregister_waitable(read->handle);
  read->registered = false;
}
void *zeo_wit_future_u32_start(uint32_t handle) {
  zeo_wit_future_read *read = calloc(1, sizeof(*read));
  if (!read) abort();
  read->handle = handle;
  read->code = hello_future_u32_read(handle, &read->value);
  if (read->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    read->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_FUTURE_READ, zeo_wit_future_complete, zeo_wit_future_cancel, read);
    if (!read->registered) abort();
  } else read->ready = true;
  return read;
}
bool zeo_wit_future_u32_ready(void *raw) { return ((zeo_wit_future_read *)raw)->ready; }
zeo_wit_future_outcome zeo_wit_future_u32_release(void *raw) {
  zeo_wit_future_read *read = raw;
  if (!read || !read->ready) abort();
  if (read->registered) { wasip3_waitable_join(read->handle, 0); zeo_wit_unregister_waitable(read->handle); }
  zeo_wit_future_outcome result = { HELLO_WAITABLE_STATE(read->code), read->value };
  hello_future_u32_drop_readable(read->handle);
  free(read);
  return result;
}
void zeo_wit_future_u32_drop(uint32_t handle) { hello_future_u32_drop_readable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings
        .imports
        .iter()
        .any(|function| matches!(function.result.shape, Shape::FutureResultU32))
    {
        source.push_str(
            &r#"typedef struct { uint32_t status; bool is_err; uint32_t value; } zeo_wit_future_result_outcome;
typedef struct { uint32_t handle; hello_result_u32_u32_t value; uint32_t code; bool ready; bool registered; } zeo_wit_future_result_read;
static void zeo_wit_future_result_complete(void *raw, uint32_t code) { zeo_wit_future_result_read *read = raw; read->code = code; read->ready = true; }
static void zeo_wit_future_result_cancel(void *raw) {
  zeo_wit_future_result_read *read = raw;
  zeo_wit_detach_waitable(read->handle);
  uint32_t code = hello_future_result_u32_u32_cancel_read(read->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(read->handle); return; }
  read->code = code;
  read->ready = true;
  zeo_wit_unregister_waitable(read->handle);
  read->registered = false;
}
void *zeo_wit_future_result_u32_start(uint32_t handle) {
  zeo_wit_future_result_read *read = calloc(1, sizeof(*read));
  if (!read) abort();
  read->handle = handle;
  read->code = hello_future_result_u32_u32_read(handle, &read->value);
  if (read->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    read->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_FUTURE_READ, zeo_wit_future_result_complete, zeo_wit_future_result_cancel, read);
    if (!read->registered) abort();
  } else read->ready = true;
  return read;
}
bool zeo_wit_future_result_u32_ready(void *raw) { return ((zeo_wit_future_result_read *)raw)->ready; }
zeo_wit_future_result_outcome zeo_wit_future_result_u32_release(void *raw) {
  zeo_wit_future_result_read *read = raw;
  if (!read || !read->ready) abort();
  if (read->registered) { wasip3_waitable_join(read->handle, 0); zeo_wit_unregister_waitable(read->handle); }
  uint32_t state = HELLO_WAITABLE_STATE(read->code);
  zeo_wit_future_result_outcome result = { state, false, 0 };
  if (state == HELLO_WAITABLE_COMPLETED) {
    result.is_err = read->value.is_err;
    result.value = result.is_err ? read->value.val.err : read->value.val.ok;
  }
  hello_future_result_u32_u32_drop_readable(read->handle);
  free(read);
  return result;
}
void zeo_wit_future_result_u32_drop(uint32_t handle) { hello_future_result_u32_u32_drop_readable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings.imports.iter().any(|function| {
        matches!(function.result.shape, Shape::ByteStream)
            || function
                .parameters
                .iter()
                .any(|ty| matches!(ty.shape, Shape::ByteStream))
    }) {
        source.push_str(
            &r#"typedef struct { uint32_t status; uintptr_t count; } zeo_wit_stream_outcome;
typedef struct { uint32_t handle; uintptr_t capacity; uint32_t code; bool ready; bool registered; } zeo_wit_stream_read;
static void zeo_wit_stream_complete(void *raw, uint32_t code) { zeo_wit_stream_read *read = raw; read->code = code; read->ready = true; }
static void zeo_wit_stream_cancel(void *raw) {
  zeo_wit_stream_read *read = raw;
  zeo_wit_detach_waitable(read->handle);
  uint32_t code = hello_stream_u8_cancel_read(read->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(read->handle); return; }
  read->code = code;
  read->ready = true;
  zeo_wit_unregister_waitable(read->handle);
  read->registered = false;
}
void *zeo_wit_stream_u8_start(uint32_t handle, uint8_t *output, uintptr_t capacity) {
  zeo_wit_stream_read *read = calloc(1, sizeof(*read));
  if (!read) abort();
  read->handle = handle;
  read->capacity = capacity;
  read->code = hello_stream_u8_read(handle, output, capacity);
  if (read->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    read->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_STREAM_READ, zeo_wit_stream_complete, zeo_wit_stream_cancel, read);
    if (!read->registered) abort();
  } else read->ready = true;
  return read;
}
bool zeo_wit_stream_u8_ready(void *raw) { return ((zeo_wit_stream_read *)raw)->ready; }
zeo_wit_stream_outcome zeo_wit_stream_u8_release(void *raw) {
  zeo_wit_stream_read *read = raw;
  if (!read || !read->ready) abort();
  if (read->registered) { wasip3_waitable_join(read->handle, 0); zeo_wit_unregister_waitable(read->handle); }
  zeo_wit_stream_outcome result = { HELLO_WAITABLE_STATE(read->code), HELLO_WAITABLE_COUNT(read->code) };
  if (result.count > read->capacity) abort();
  free(read);
  return result;
}
void zeo_wit_stream_u8_drop(uint32_t handle) { hello_stream_u8_drop_readable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings.imports.iter().any(|function| {
        function
            .parameters
            .iter()
            .any(|ty| matches!(ty.shape, Shape::ByteStream))
    }) {
        source.push_str(
            &r#"typedef struct { uint32_t reader; uint32_t writer; } zeo_wit_stream_handles;
typedef struct { uint32_t handle; uintptr_t capacity; uint32_t code; bool ready; bool registered; } zeo_wit_stream_write;
static void zeo_wit_stream_write_complete(void *raw, uint32_t code) { zeo_wit_stream_write *write = raw; write->code = code; write->ready = true; }
static void zeo_wit_stream_write_cancel(void *raw) {
  zeo_wit_stream_write *write = raw;
  zeo_wit_detach_waitable(write->handle);
  uint32_t code = hello_stream_u8_cancel_write(write->handle);
  if (code == HELLO_WAITABLE_STATUS_BLOCKED) { zeo_wit_rejoin_waitable(write->handle); return; }
  write->code = code;
  write->ready = true;
  zeo_wit_unregister_waitable(write->handle);
  write->registered = false;
}
zeo_wit_stream_handles zeo_wit_stream_u8_new(void) {
  hello_stream_u8_writer_t writer;
  hello_stream_u8_t reader = hello_stream_u8_new(&writer);
  return (zeo_wit_stream_handles){ reader, writer };
}
void *zeo_wit_stream_u8_write_start(uint32_t handle, zeo_slice input) {
  zeo_wit_stream_write *write = calloc(1, sizeof(*write));
  if (!write) abort();
  write->handle = handle;
  write->capacity = input.length;
  write->code = hello_stream_u8_write(handle, input.data, input.length);
  if (write->code == HELLO_WAITABLE_STATUS_BLOCKED) {
    write->registered = zeo_wit_register_waitable(handle, WASIP3_EVENT_STREAM_WRITE, zeo_wit_stream_write_complete, zeo_wit_stream_write_cancel, write);
    if (!write->registered) abort();
  } else write->ready = true;
  return write;
}
bool zeo_wit_stream_u8_write_ready(void *raw) { return ((zeo_wit_stream_write *)raw)->ready; }
zeo_wit_stream_outcome zeo_wit_stream_u8_write_release(void *raw) {
  zeo_wit_stream_write *write = raw;
  if (!write || !write->ready) abort();
  if (write->registered) { wasip3_waitable_join(write->handle, 0); zeo_wit_unregister_waitable(write->handle); }
  zeo_wit_stream_outcome result = { HELLO_WAITABLE_STATE(write->code), HELLO_WAITABLE_COUNT(write->code) };
  if (result.count > write->capacity) abort();
  free(write);
  return result;
}
void zeo_wit_stream_u8_drop_writer(uint32_t handle) { hello_stream_u8_drop_writable(handle); }
"#
                .replace("hello_", &format!("{world_c}_"))
                .replace("HELLO_", &format!("{}_", world_c.to_ascii_uppercase())),
        );
    }
    if bindings
        .exports
        .iter()
        .any(|function| function.asynchronous)
        || bindings
            .imports
            .iter()
            .any(|function| function.asynchronous)
    {
        source.push_str("typedef struct zeo_wit_async_call { struct zeo_wit_async_call *next; uint64_t result; uint32_t handle; uint32_t *set; uint32_t terminal; uint32_t *owned; bool ready; bool cancelling; bool starting; } zeo_wit_async_call;\nstatic zeo_wit_async_call *zeo_wit_async_calls;\nstatic bool zeo_wit_pending(uint32_t *set) { if (zeo_wit_native_pending(set)) return true; for (zeo_wit_async_call *call = zeo_wit_async_calls; call; call = call->next) if (call->set == set && !call->ready) return true; return false; }\nstatic void zeo_wit_cancel_imports(uint32_t *set) { for (zeo_wit_async_call *call = zeo_wit_async_calls; call; call = call->next) { if (call->set != set || call->ready || call->cancelling) continue; call->cancelling = true; wasip3_waitable_join(call->handle, 0); wasip3_subtask_status_t status = wasip3_subtask_cancel(call->handle); switch (WASIP3_SUBTASK_STATE(status)) { case WASIP3_SUBTASK_RETURNED: case WASIP3_SUBTASK_RETURNED_CANCELLED: call->terminal = WASIP3_SUBTASK_STATE(status); call->ready = true; wasip3_subtask_drop(call->handle); call->handle = 0; break; case WASIP3_SUBTASK_STARTED_CANCELLED: if (call->starting) { call->terminal = WASIP3_SUBTASK_RETURNED_CANCELLED; call->ready = true; wasip3_subtask_drop(call->handle); call->handle = 0; } else wasip3_waitable_join(call->handle, *set); break; default: abort(); } } }\n");
    }
    source.push_str(include_str!("runtime/buffer.c"));
    source.push_str(include_str!("runtime/utf8.c"));
    for resource in &bindings.resources {
        if resource.exported {
            continue;
        }
        source.push_str(&format!(
            "void {}_zeo_drop(int32_t handle) {{ {}(({}){{handle}}); }}\n",
            resource.drop_c, resource.drop_c, resource.import_c
        ));
    }
    let mut types = std::collections::BTreeMap::new();
    let mut zeo_values = Vec::new();
    let mut assertions = String::new();
    for resource in bindings
        .resources
        .iter()
        .filter(|resource| resource.exported)
    {
        let Some(definition) = program.types.definitions.iter().find(|definition| {
            definition.name.rsplit("::").next() == Some(resource.name.as_str())
                && matches!(&definition.shape, crate::aggregate::Shape::Record { resource: true, file, .. } if project.sources[*file].module == project.entry)
        }) else {
            let (path, contents, offset) = bindings.wit_location(&resource.wit_name);
            return Err(diagnostics::Failure::source(
                syntax::Diagnostic::new(
                    offset,
                    format!(
                        "exported WIT resource `{}` requires a root-module `resource struct {}`",
                        resource.wit_name, resource.name
                    ),
                ),
                Path::new(path),
                contents,
            ));
        };
        types.insert(resource.name.clone(), definition.key.c_name());
        zeo_values.push(check::Type::Aggregate(definition.key));
    }
    for record in &bindings.records {
        let exported_resource = record_exports_resource(record, &bindings.resources);
        let Some(definition) = program.types.definitions.iter().find(|definition| {
            definition.name.rsplit("::").next() == Some(record.name.as_str())
                && matches!(&definition.shape, crate::aggregate::Shape::Record { file, resource: false, .. } if if exported_resource { project.sources[*file].module == project.entry } else { project.sources[*file].wit_generated })
        }) else {
            if exported_resource {
                let (path, contents, offset) = bindings.wit_location(&record.wit_name);
                return Err(diagnostics::Failure::source(
                    syntax::Diagnostic::new(offset, format!("WIT record `{}` with an exported resource requires root-module `pub struct {}`", record.wit_name, record.name)),
                    Path::new(path), contents,
                ));
            }
            continue;
        };
        if exported_resource {
            let crate::aggregate::Shape::Record { fields, .. } = &definition.shape else {
                unreachable!()
            };
            let valid = fields.len() == record.fields.len()
                && fields
                    .iter()
                    .zip(&record.fields)
                    .all(|(actual, (name, ty))| {
                        actual.name == *name
                            && program.types.name(actual.ty).rsplit("::").next()
                                == Some(ty.as_str())
                    });
            if !valid {
                let (path, contents, offset) = bindings.wit_location(&record.wit_name);
                return Err(diagnostics::Failure::source(
                    syntax::Diagnostic::new(
                        offset,
                        format!(
                            "root-module struct `{}` must match WIT record `{}` fields and types",
                            record.name, record.wit_name
                        ),
                    ),
                    Path::new(path),
                    contents,
                ));
            }
        }
        let c_name = definition.key.c_name();
        zeo_values.push(check::Type::Aggregate(definition.key));
        let owns_resource = record_owns_resource(record, &bindings.resources);
        let raw_name = raw_record_name(record);
        let layout_name = if owns_resource && !exported_resource {
            let raw = program.types.definitions.iter().find(|definition| {
                definition.name.rsplit("::").next() == Some(raw_name.as_str())
                    && matches!(&definition.shape, crate::aggregate::Shape::Record { file, .. } if project.sources[*file].wit_generated)
            }).ok_or_else(|| diagnostics::Failure::from(format!("missing generated WIT record {raw_name}")))?;
            zeo_values.push(check::Type::Aggregate(raw.key));
            let c_raw = raw.key.c_name();
            types.insert(raw_name, c_raw.clone());
            c_raw
        } else {
            c_name.clone()
        };
        let peers = [
            bindings
                .imports
                .iter()
                .any(|function| {
                    function
                        .parameters
                        .iter()
                        .chain([&function.result])
                        .any(|ty| ty.shape.record() == Some(record.wit_id) || matches!(&ty.shape, Shape::List(inner) if inner.shape.record() == Some(record.wit_id)))
                })
                .then_some(&record.import_c),
            bindings
                .exports
                .iter()
                .any(|function| {
                    function
                        .parameters
                        .iter()
                        .chain([&function.result])
                        .any(|ty| ty.shape.record() == Some(record.wit_id) || matches!(&ty.shape, Shape::List(inner) if inner.shape.record() == Some(record.wit_id)))
                })
                .then_some(&record.export_c),
        ];
        for peer in peers.into_iter().flatten() {
            if exported_resource {
                continue;
            }
            let layout = if owns_resource { &layout_name } else { &c_name };
            assertions.push_str(&format!("_Static_assert(sizeof({layout}) == sizeof({peer}), \"WIT record size mismatch\");\n"));
            assertions.push_str(&format!("_Static_assert(_Alignof({layout}) == _Alignof({peer}), \"WIT record alignment mismatch\");\n"));
            for (field, _) in &record.fields {
                assertions.push_str(&format!("_Static_assert(offsetof({layout}, {field}) == offsetof({peer}, {field}), \"WIT record field mismatch\");\n"));
            }
        }
        types.insert(record.name.clone(), c_name);
    }
    for variant in &bindings.variants {
        let exported_resource = variant_exports_resource(variant, &bindings.resources);
        let Some(definition) = program.types.definitions.iter().find(|definition| {
            definition.name.rsplit("::").next() == Some(variant.name.as_str())
                && matches!(
                    &definition.shape,
                    crate::aggregate::Shape::Enumeration { .. }
                )
                && (!exported_resource
                    || definition.name == format!("{}::{}", project.entry, variant.name))
        }) else {
            if exported_resource {
                let (path, contents, offset) = bindings.wit_location(&variant.wit_name);
                return Err(diagnostics::Failure::source(
                    syntax::Diagnostic::new(
                        offset,
                        format!(
                            "WIT variant `{}` with an exported resource requires root-module `pub enum {}`",
                            variant.wit_name, variant.name
                        ),
                    ),
                    Path::new(path),
                    contents,
                ));
            }
            continue;
        };
        if exported_resource {
            let crate::aggregate::Shape::Enumeration { variants, .. } = &definition.shape else {
                unreachable!()
            };
            let valid = variants.len() == variant.cases.len()
                && variants
                    .iter()
                    .zip(&variant.cases)
                    .all(|(actual, (name, payload))| {
                        let actual_payload = actual.payload.map(|ty| {
                            let inner = if let check::Type::Aggregate(key) = ty {
                                match program.types.get(key) {
                                    crate::aggregate::Shape::Tuple(elements)
                                        if elements.len() == 1 =>
                                    {
                                        elements[0]
                                    }
                                    _ => ty,
                                }
                            } else {
                                ty
                            };
                            program
                                .types
                                .name(inner)
                                .rsplit("::")
                                .next()
                                .unwrap()
                                .to_owned()
                        });
                        actual.name == pascal(name).unwrap() && actual_payload == *payload
                    });
            if !valid {
                let (path, contents, offset) = bindings.wit_location(&variant.wit_name);
                return Err(diagnostics::Failure::source(
                    syntax::Diagnostic::new(
                        offset,
                        format!(
                            "root-module enum `{}` must match WIT variant `{}` cases and payloads",
                            variant.name, variant.wit_name
                        ),
                    ),
                    Path::new(path),
                    contents,
                ));
            }
        }
        types.insert(variant.name.clone(), definition.key.c_name());
        zeo_values.push(check::Type::Aggregate(definition.key));
        if variant_owns_resource(variant, &bindings.resources) && !exported_resource {
            let raw_name = raw_variant_name(variant);
            let raw = program
                .types
                .definitions
                .iter()
                .find(|definition| {
                    definition.name.rsplit("::").next() == Some(raw_name.as_str())
                        && matches!(
                            &definition.shape,
                            crate::aggregate::Shape::Enumeration { .. }
                        )
                })
                .ok_or_else(|| {
                    diagnostics::Failure::from(format!("missing generated WIT variant {raw_name}"))
                })?;
            types.insert(raw_name, raw.key.c_name());
            zeo_values.push(check::Type::Aggregate(raw.key));
        }
    }
    for name in bindings
        .imports
        .iter()
        .chain(&bindings.exports)
        .flat_map(|function| function.parameters.iter().chain([&function.result]))
        .filter(|name| name.shape.list_element().is_some())
    {
        if types.contains_key(&name.name) {
            continue;
        }
        let inner = name.shape.list_element().unwrap();
        let Some(definition) = program.types.definitions.iter().find(|definition| {
            matches!(&definition.shape, crate::aggregate::Shape::Object { kind: crate::memory::objects::Kind::Vector, element } if program.types.name(*element).rsplit("::").next() == Some(inner))
        }) else { continue; };
        types.insert(name.name.clone(), definition.key.c_name());
        zeo_values.push(check::Type::Aggregate(definition.key));
    }
    for (_, raw) in bindings
        .imports
        .iter()
        .flat_map(|function| function.parameters.iter().chain([&function.result]))
        .filter_map(|name| owned_resource_result(&bindings.resources, name))
    {
        if types.contains_key(&raw) {
            continue;
        }
        if let Some(definition) = program.types.definitions.iter().find(|definition| {
            binding_type_name(program, bindings, check::Type::Aggregate(definition.key)) == raw
        }) {
            types.insert(raw, definition.key.c_name());
            zeo_values.push(check::Type::Aggregate(definition.key));
        }
    }
    for name in bindings
        .imports
        .iter()
        .chain(&bindings.exports)
        .flat_map(|function| function.parameters.iter().chain([&function.result]))
        .filter(|name| name.shape.option().is_some() || name.shape.result().is_some())
    {
        if types.contains_key(&name.name) {
            continue;
        }
        let Some(definition) = program.types.definitions.iter().find(|definition| {
            binding_type_name(program, bindings, check::Type::Aggregate(definition.key))
                == name.name
        }) else {
            continue;
        };
        types.insert(name.name.clone(), definition.key.c_name());
        zeo_values.push(check::Type::Aggregate(definition.key));
    }
    let async_frames = program
        .functions
        .iter()
        .enumerate()
        .filter_map(|(id, function)| {
            (function.task.is_some()
                && function.public
                && project.sources[function.file].module == project.entry)
                .then_some(id)
        })
        .collect::<Vec<_>>();
    source.push_str(&c::emit_type_definitions(
        program,
        &zeo_values,
        &async_frames,
    )?);
    source.push_str(&assertions);
    for resource in bindings
        .resources
        .iter()
        .filter(|resource| resource.exported)
    {
        let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
        let opaque = format!("{stem}_t");
        let destructor_name = format!("{}_destructor", resource.drop_zeo.trim_end_matches("_drop"));
        let key = program
            .types
            .definitions
            .iter()
            .find(|definition| definition.key.c_name() == types[&resource.name])
            .unwrap()
            .key;
        let destructor = program.functions.iter().find(|function| {
            project.sources[function.file].module == project.entry
                && function.public
                && project.sources[function.file].text[function.offset..]
                    .starts_with(&destructor_name)
        });
        let Some(destructor) = destructor.filter(|function| {
            function.parameters.len() == 1
                && function.parameters[0].1 == check::Type::Aggregate(key)
                && function.result == check::Type::Void
        }) else {
            let (path, contents, offset) = bindings.wit_location(&resource.wit_name);
            return Err(diagnostics::Failure::source(
                syntax::Diagnostic::new(
                    offset,
                    format!(
                        "exported WIT resource `{}` requires public fn {}(value: {}) -> void in the component root module",
                        resource.wit_name, destructor_name, resource.name
                    ),
                ),
                Path::new(path),
                contents,
            ));
        };
        source.push_str(&format!(
            "struct {opaque} {{ {} value; bool transferred; }};\nextern void {}({});\nvoid {stem}_destructor({opaque}* rep) {{ if (!rep->transferred) {}(rep->value); free(rep); }}\n",
            types[&resource.name], destructor.symbol, types[&resource.name], destructor.symbol
        ));
    }
    for import in &bindings.imports {
        if import.asynchronous {
            source.push_str(&async_scalar_import_bridge(
                bindings, &types, import, &world_c,
            ));
            continue;
        }
        if import.c_name != import.binder_name
            && import
                .parameters
                .iter()
                .chain([&import.result])
                .filter(|name| name.shape.bridged())
                .all(|name| {
                    name.shape.byte_sequence()
                        || name.shape.resource().is_some()
                        || types.contains_key(&name.name)
                })
        {
            source.push_str(&import_bridge(bindings, &types, import));
        }
    }
    for export in &bindings.exports {
        let matches = program
            .functions
            .iter()
            .filter(|function| {
                project.sources[function.file].module == project.entry
                    && function.public
                    && project.sources[function.file].text[function.offset..]
                        .starts_with(&export.zeo_name)
            })
            .collect::<Vec<_>>();
        let [function] = matches.as_slice() else {
            let message = format!(
                "WIT export `{}` requires exactly one public Zeo `fn {}` in the component root module",
                export.wit_name, export.zeo_name
            );
            let (path, contents, offset) = bindings.wit_location(&export.wit_name);
            return Err(diagnostics::Failure::source(
                syntax::Diagnostic::new(offset, message),
                Path::new(path),
                contents,
            ));
        };
        let function = *function;
        if export.asynchronous != function.task.is_some() {
            let (path, contents, offset) = bindings.wit_location(&export.wit_name);
            return Err(project.sources[function.file].diagnostic(
                syntax::Diagnostic::new(
                    function.offset,
                    format!(
                        "WIT export `{}` expects a public {}fn {}",
                        export.wit_name,
                        if export.asynchronous { "async " } else { "" },
                        export.zeo_name
                    ),
                )
                .related(diagnostics::Label::new(
                    Path::new(path),
                    contents,
                    offset,
                    None,
                    "WIT contract declared here".into(),
                )),
            ));
        }
        let actual = function
            .parameters
            .iter()
            .map(|(_, ty)| {
                if let check::Type::Aggregate(key) = ty
                    && let Some(definition) = program
                        .types
                        .definitions
                        .iter()
                        .find(|definition| definition.key == *key)
                    && let crate::aggregate::Shape::Memory(kind) = definition.shape
                {
                    match kind {
                        crate::memory::Kind::Text => return "Text".into(),
                        crate::memory::Kind::Slice => return "Slice<'a>".into(),
                        _ => {}
                    }
                }
                if let check::Type::Aggregate(key) = ty
                    && let Some((name, _)) = types.iter().find(|(_, c)| *c == &key.c_name())
                {
                    return name.clone();
                }
                binding_type_name(program, bindings, *ty)
            })
            .collect::<Vec<_>>();
        let result_name = if let check::Type::Aggregate(key) = function.result {
            if let Some(definition) = program
                .types
                .definitions
                .iter()
                .find(|definition| definition.key == key)
                && let crate::aggregate::Shape::Memory(kind) = definition.shape
            {
                match kind {
                    crate::memory::Kind::String => "OwnedString<'static>".into(),
                    crate::memory::Kind::Buffer => "Buffer<'static>".into(),
                    _ => binding_type_name(program, bindings, function.result),
                }
            } else {
                types.iter().find(|(_, c)| *c == &key.c_name()).map_or_else(
                    || binding_type_name(program, bindings, function.result),
                    |(name, _)| name.clone(),
                )
            }
        } else {
            binding_type_name(program, bindings, function.result)
        };
        if actual
            != export
                .parameters
                .iter()
                .map(|ty| ty.name.clone())
                .collect::<Vec<_>>()
            || result_name != export.result.name
        {
            let (path, contents, offset) = bindings.wit_location(&export.wit_name);
            return Err(project.sources[function.file].diagnostic(
                syntax::Diagnostic::new(
                    function.offset,
                    format!(
                        "WIT export `{}` expects fn {}({}) -> {}; found ({}) -> {}",
                        export.wit_name,
                        export.zeo_name,
                        export
                            .parameters
                            .iter()
                            .map(|ty| ty.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        export.result,
                        actual.join(", "),
                        result_name
                    ),
                )
                .related(diagnostics::Label::new(
                    Path::new(path),
                    contents,
                    offset,
                    None,
                    "WIT contract declared here".into(),
                )),
            ));
        }
        if export.asynchronous {
            source.push_str(&async_scalar_export_bridge(
                bindings, export, function, &world_c,
            ));
        } else {
            source.push_str(&export_bridge(bindings, &types, export, &function.symbol));
        }
    }
    Ok(source)
}

impl Prepared {
    pub(crate) fn input_identity(&self) -> Result<String, String> {
        Ok(crate::fingerprint::bytes(
            &serde_json::to_vec(&(&self.world, &self.source_files)).map_err(|e| e.to_string())?,
        ))
    }

    fn wit_location(&self, name: &str) -> (&str, &str, usize) {
        for (path, contents) in &self.source_files {
            if let Some(offset) = contents.find(&format!("{}:", name.rsplit('.').next().unwrap())) {
                return (path, contents, offset);
            }
        }
        let (path, contents) = &self.source_files[0];
        (path, contents, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::{names, pascal};

    #[test]
    fn mixed_case_wit_names_use_normalized_c_and_zeo_identifiers() {
        assert_eq!(
            names("DNS-timeout").unwrap(),
            ("dns_timeout".into(), "dns_timeout".into())
        );
        assert_eq!(pascal("TLS-protocol-error").unwrap(), "TlsProtocolError");
    }
}

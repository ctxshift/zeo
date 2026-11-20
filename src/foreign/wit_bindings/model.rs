use super::Prepared;
use crate::wit;
use wit_parser::{Handle, Type, TypeDefKind, TypeOwner, WorldItem};

#[derive(Clone)]
pub(super) struct Record {
    pub(super) name: String,
    pub(super) wit_name: String,
    pub(super) wit_id: wit_parser::TypeId,
    pub(super) fields: Vec<(String, String)>,
    pub(super) import_c: String,
    pub(super) export_c: String,
}

#[derive(Clone)]
pub(super) struct Variant {
    pub(super) name: String,
    pub(super) wit_name: String,
    pub(super) wit_id: wit_parser::TypeId,
    pub(super) cases: Vec<(String, Option<String>)>,
    pub(super) import_c: String,
    pub(super) export_c: String,
}

#[derive(Clone)]
pub(super) struct Resource {
    pub(super) name: String,
    pub(super) wit_name: String,
    pub(super) drop_zeo: String,
    pub(super) exported: bool,
    pub(super) wit_id: wit_parser::TypeId,
    pub(super) import_c: String,
    pub(super) borrow_c: String,
    pub(super) drop_c: String,
}

#[derive(Clone)]
pub(super) struct Function {
    pub(super) wit_name: String,
    pub(super) zeo_name: String,
    pub(super) c_name: String,
    pub(super) binder_name: String,
    pub(super) c_prefix: String,
    pub(super) interface: bool,
    pub(super) parameters: Vec<BindingType>,
    pub(super) result: BindingType,
    pub(super) asynchronous: bool,
}

#[derive(Clone)]
pub(super) enum Shape {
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
pub(super) struct BindingType {
    pub(super) name: String,
    pub(super) shape: Shape,
}

impl std::fmt::Display for BindingType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.fmt(f)
    }
}

impl Shape {
    pub(super) fn special(&self) -> bool {
        match self {
            Self::FutureU32 | Self::FutureResultU32 | Self::ByteStream => true,
            Self::Option(inner) | Self::List(inner) => inner.shape.special(),
            Self::Result(ok, err) => ok.shape.special() || err.shape.special(),
            _ => false,
        }
    }

    pub(super) fn bridged(&self) -> bool {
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

    pub(super) fn resource(&self) -> Option<(wit_parser::TypeId, bool)> {
        match self {
            Self::Resource { id, borrowed } => Some((*id, *borrowed)),
            _ => None,
        }
    }

    pub(super) fn option(&self) -> Option<&BindingType> {
        match self {
            Self::Option(inner) => Some(inner),
            _ => None,
        }
    }

    pub(super) fn result(&self) -> Option<(&BindingType, &BindingType)> {
        match self {
            Self::Result(ok, err) => Some((ok, err)),
            _ => None,
        }
    }

    pub(super) fn list_element(&self) -> Option<&str> {
        match self {
            Self::List(inner) => Some(&inner.name),
            Self::Map => Some("WitMapU32U32Entry"),
            _ => None,
        }
    }

    pub(super) fn byte_sequence(&self) -> bool {
        matches!(self, Self::Text { .. } | Self::Bytes { .. })
    }

    pub(super) fn record(&self) -> Option<wit_parser::TypeId> {
        match self {
            Self::Record(id) => Some(*id),
            _ => None,
        }
    }

    pub(super) fn variant(&self) -> Option<wit_parser::TypeId> {
        match self {
            Self::Variant(id) => Some(*id),
            _ => None,
        }
    }
}

pub(super) fn pascal(name: &str) -> Result<String, String> {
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

pub(super) fn names(name: &str) -> Result<(String, String), String> {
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

pub(super) fn wit_error(resolved: &wit::Resolved, name: &str, error: String) -> String {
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

pub(super) fn scalar(ty: Type) -> Result<&'static str, String> {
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

pub(super) fn canonical_type(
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

pub(super) fn wasi_import(resolved: &wit::Resolved, item: &WorldItem) -> bool {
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

pub(super) fn records(
    resolved: &wit::Resolved,
    resources: &[Resource],
) -> Result<Vec<Record>, String> {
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
                        record.export_c.clone_from(&record.import_c);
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

pub(super) fn variants(
    resolved: &wit::Resolved,
    resources: &[Resource],
) -> Result<Vec<Variant>, String> {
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
                        variant.export_c.clone_from(&variant.import_c);
                    }
                    variants.push(variant);
                }
            }
        }
    }
    Ok(variants)
}

pub(super) fn resources(resolved: &wit::Resolved) -> Result<Vec<Resource>, String> {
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

pub(super) fn wit_c_scalar(name: &str) -> &str {
    match name {
        "i8" => "s8",
        "i16" => "s16",
        "i32" => "s32",
        "i64" => "s64",
        _ => name,
    }
}

pub(super) fn c_type(name: &str) -> &'static str {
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

pub(super) fn resource<'a>(bindings: &'a Prepared, name: &str) -> Option<(&'a Resource, bool)> {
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

pub(super) fn resource_type<'a>(
    bindings: &'a Prepared,
    ty: &BindingType,
) -> Option<(&'a Resource, bool)> {
    let (id, borrowed) = ty.shape.resource()?;
    bindings
        .resources
        .iter()
        .find(|resource| resource.wit_id == id)
        .map(|resource| (resource, borrowed))
}

pub(super) fn record_type<'a>(bindings: &'a Prepared, ty: &BindingType) -> Option<&'a Record> {
    let id = ty.shape.record()?;
    bindings.records.iter().find(|record| record.wit_id == id)
}

pub(super) fn variant_type<'a>(bindings: &'a Prepared, ty: &BindingType) -> Option<&'a Variant> {
    let id = ty.shape.variant()?;
    bindings
        .variants
        .iter()
        .find(|variant| variant.wit_id == id)
}

pub(super) fn record_owns_resource(record: &Record, resources: &[Resource]) -> bool {
    record
        .fields
        .iter()
        .any(|(_, field)| resources.iter().any(|resource| field == &resource.name))
}

pub(super) fn record_exports_resource(record: &Record, resources: &[Resource]) -> bool {
    record.fields.iter().any(|(_, field)| {
        resources
            .iter()
            .any(|resource| field == &resource.name && resource.exported)
    })
}

pub(super) fn raw_record_name(record: &Record) -> String {
    format!("{}Raw", record.name)
}

pub(super) fn variant_owns_resource(variant: &Variant, resources: &[Resource]) -> bool {
    variant.cases.iter().any(|(_, payload)| {
        resources
            .iter()
            .any(|resource| payload.as_deref() == Some(resource.name.as_str()))
    })
}

pub(super) fn variant_exports_resource(variant: &Variant, resources: &[Resource]) -> bool {
    variant.cases.iter().any(|(_, payload)| {
        resources
            .iter()
            .any(|resource| payload.as_deref() == Some(resource.name.as_str()) && resource.exported)
    })
}

pub(super) fn raw_variant_name(variant: &Variant) -> String {
    format!("{}Raw", variant.name)
}

pub(super) fn owned_resource_result<'a>(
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

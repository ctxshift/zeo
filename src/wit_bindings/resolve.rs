use super::model::{
    BindingType, Function, Record, Resource, Shape, Variant, canonical_type, names, scalar,
    wasi_import, wit_error,
};
use crate::wit;
use wit_parser::{FunctionKind, Handle, Type, TypeDefKind, WorldItem, WorldKey};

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

pub(super) fn functions(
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

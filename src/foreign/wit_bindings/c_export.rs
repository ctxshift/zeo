use super::Prepared;
use super::async_bridge::{self, async_scalar_export_bridge, async_scalar_import_bridge};
use super::c_import::{
    binder_parameters, binding_c_type, import_bridge, sequence_from_c, typed_list_from_c,
    typed_list_to_c, variant_from_c, variant_to_c, zeo_c_type, zeo_parameters,
};
use super::model::{
    Function, Shape, owned_resource_result, pascal, raw_record_name, raw_variant_name,
    record_exports_resource, record_owns_resource, record_type, resource, resource_type,
    variant_exports_resource, variant_owns_resource, variant_type,
};
use crate::{c, check, diagnostics, project, syntax};
use std::fmt::Write as _;
use std::path::Path;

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
    let _ = writeln!(
        source,
        "{binder_result} {}({}) {{",
        function.binder_name,
        binder_parameters(bindings, function, true)
    );
    let mut arguments = Vec::new();
    for (index, name) in function.parameters.iter().enumerate() {
        if let Some((resource, borrowed)) = resource_type(bindings, name) {
            if resource.exported {
                if borrowed {
                    let _ = writeln!(source, "  if (!p{index}) abort();");
                    arguments.push(format!("&p{index}->value"));
                } else {
                    let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                    let _ = write!(
                        source,
                        "  {stem}_t* rep{index} = {stem}_rep(p{index}); if (!rep{index}) abort();\n  {} z{index} = rep{index}->value; rep{index}->transferred = true; {}(p{index});\n",
                        types[&resource.name], resource.drop_c
                    );
                    arguments.push(format!("z{index}"));
                }
            } else {
                arguments.push(format!("p{index}.__handle"));
            }
        } else if name.shape.result().is_some() {
            let _ = writeln!(
                source,
                "  {} z{index} = {{0}}; z{index}.tag = p{index}->is_err ? 1 : 0;",
                types[&name.name]
            );
            let (ok, err) = name.shape.result().unwrap();
            for (arm, field, tag) in [(ok, "ok", 0), (err, "err", 1)] {
                if let Some((resource, _)) = resource_type(bindings, arm) {
                    if resource.exported {
                        let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                        let _ = writeln!(
                            source,
                            "  if (z{index}.tag == {tag}) {{ {stem}_t* rep = {stem}_rep(p{index}->val.{field}); if (!rep) abort(); z{index}.payload.v{tag}.f0 = rep->value; rep->transferred = true; {}(p{index}->val.{field}); }}",
                            resource.drop_c
                        );
                    } else {
                        let _ = writeln!(
                            source,
                            "  if (z{index}.tag == {tag}) z{index}.payload.v{tag}.f0.handle = p{index}->val.{field}.__handle;"
                        );
                    }
                } else if record_type(bindings, arm).is_some() {
                    let _ = writeln!(
                        source,
                        "  if (z{index}.tag == {tag}) memcpy(&z{index}.payload.v{tag}.f0, &p{index}->val.{field}, sizeof(p{index}->val.{field}));"
                    );
                } else {
                    let _ = writeln!(
                        source,
                        "  if (z{index}.tag == {tag}) z{index}.payload.v{tag}.f0 = p{index}->val.{field};"
                    );
                }
            }
            arguments.push(format!("z{index}"));
        } else if let Some(inner) = name.shape.option() {
            if record_type(bindings, inner).is_some() {
                let _ = writeln!(
                    source,
                    "  {} z{index} = {{0}}; if (p{index}) {{ z{index}.tag = 1; memcpy(&z{index}.payload.v1.f0, p{index}, sizeof(*p{index})); }}",
                    types[&name.name]
                );
            } else {
                let _ = writeln!(
                    source,
                    "  {} z{index} = {{0}}; if (p{index}) {{ z{index}.tag = 1; z{index}.payload.v1.f0 = *p{index}; }}",
                    types[&name.name]
                );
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
            let _ = writeln!(source, "  {} z{index} = {{0}};", types[&name.name]);
            for (field_index, (field, ty)) in record.fields.iter().enumerate() {
                if let Some((resource, _)) = resource(bindings, ty) {
                    let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                    let _ = writeln!(
                        source,
                        "  {stem}_t* rep{index}_{field} = {stem}_rep(p{index}->{field}); if (!rep{index}_{field}) abort(); z{index}.f{field_index} = rep{index}_{field}->value; rep{index}_{field}->transferred = true; {}(p{index}->{field});",
                        resource.drop_c
                    );
                } else {
                    let _ = writeln!(source, "  z{index}.f{field_index} = p{index}->{field};");
                }
            }
            arguments.push(format!("z{index}"));
        } else if record_type(bindings, name).is_some() {
            let _ = writeln!(
                source,
                "  {} z{index}; memcpy(&z{index}, p{index}, sizeof(z{index}));",
                types[&name.name]
            );
            arguments.push(format!("z{index}"));
        } else {
            arguments.push(format!("p{index}"));
        }
    }
    if let Some((resource, _)) = resource_type(bindings, &function.result)
        && resource.exported
    {
        let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
        let _ = write!(
            source,
            "  {} value = {symbol}({});\n  {stem}_t* rep = malloc(sizeof(*rep)); if (!rep) abort();\n  rep->value = value; rep->transferred = false;\n  return {stem}_new(rep);\n",
            types[&resource.name],
            arguments.join(", ")
        );
    } else if function.result.shape.result().is_some() {
        let _ = writeln!(
            source,
            "  {zeo_result} result = {symbol}({}); if (result.tag > 1) abort();",
            arguments.join(", ")
        );
        let (ok, err) = function.result.shape.result().unwrap();
        for (arm, output, tag) in [(ok, "ret", 0), (err, "err", 1)] {
            if let Some((resource, _)) =
                resource_type(bindings, arm).filter(|(resource, _)| resource.exported)
            {
                let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                let _ = writeln!(
                    source,
                    "  if (result.tag == {tag}) {{ {stem}_t* rep = malloc(sizeof(*rep)); if (!rep) abort(); rep->value = result.payload.v{tag}.f0; rep->transferred = false; *{output} = {stem}_new(rep); }}"
                );
            } else if record_type(bindings, arm).is_some() {
                let _ = writeln!(
                    source,
                    "  if (result.tag == {tag}) memcpy({output}, &result.payload.v{tag}.f0, sizeof(*{output}));"
                );
            } else {
                let _ = writeln!(
                    source,
                    "  if (result.tag == {tag}) *{output} = result.payload.v{tag}.f0;"
                );
            }
        }
        source.push_str("  return result.tag == 0;\n");
    } else if let Some(inner) = function.result.shape.option() {
        if record_type(bindings, inner).is_some() {
            let _ = writeln!(
                source,
                "  {zeo_result} result = {symbol}({}); if (result.tag > 1) abort(); if (result.tag) memcpy(ret, &result.payload.v1.f0, sizeof(*ret)); return result.tag != 0;",
                arguments.join(", ")
            );
        } else {
            let _ = writeln!(
                source,
                "  {zeo_result} result = {symbol}({}); if (result.tag > 1) abort(); if (result.tag) *ret = result.payload.v1.f0; return result.tag != 0;",
                arguments.join(", ")
            );
        }
    } else if function.result.shape.list_element().is_some() {
        let _ = writeln!(
            source,
            "  {zeo_result} result = {symbol}({});",
            arguments.join(", ")
        );
        source.push_str(&typed_list_to_c(
            bindings,
            &function.result,
            "result",
            "c_ret",
            true,
        ));
        source.push_str("  *ret = c_ret;\n");
    } else if function.result.shape.byte_sequence() {
        let _ = writeln!(
            source,
            "  {zeo_result} result = {symbol}({});",
            arguments.join(", ")
        );
        if matches!(function.result.shape, Shape::Text { .. }) {
            source.push_str(
                "  if (!zeo_text_valid((zeo_slice){result.data, result.length})) abort();\n",
            );
        }
        source.push_str("  if (result.length && !result.data) abort();\n");
        source.push_str("  ret->len = result.length; if (!result.length) { ret->ptr = NULL; zeo_release(result); } else if (!result.allocator) { ret->ptr = result.data; } else { ret->ptr = malloc(result.length); if (!ret->ptr) abort(); memcpy(ret->ptr, result.data, result.length); zeo_release(result); }\n");
    } else if let Some(variant) = variant_type(bindings, &function.result) {
        let _ = writeln!(
            source,
            "  {zeo_result} result = {symbol}({});",
            arguments.join(", ")
        );
        source.push_str(&variant_to_c(bindings, variant, "result", "c_ret", true));
        source.push_str("  *ret = c_ret;\n");
    } else if let Some(record) = record_type(bindings, &function.result)
        .filter(|record| record_exports_resource(record, &bindings.resources))
    {
        let _ = write!(
            source,
            "  {zeo_result} result = {symbol}({});\n  {} c_ret = {{0}};\n",
            arguments.join(", "),
            record.export_c
        );
        for (field_index, (field, ty)) in record.fields.iter().enumerate() {
            if let Some((resource, _)) = resource(bindings, ty) {
                let stem = resource.drop_c.strip_suffix("_drop_own").unwrap();
                let _ = writeln!(
                    source,
                    "  {stem}_t* rep_{field} = malloc(sizeof(*rep_{field})); if (!rep_{field}) abort(); rep_{field}->value = result.f{field_index}; rep_{field}->transferred = false; c_ret.{field} = {stem}_new(rep_{field});"
                );
            } else {
                let _ = writeln!(source, "  c_ret.{field} = result.f{field_index};");
            }
        }
        source.push_str("  *ret = c_ret;\n");
    } else if record_type(bindings, &function.result).is_some() {
        let _ = writeln!(
            source,
            "  {zeo_result} result = {symbol}({}); memcpy(ret, &result, sizeof(result));",
            arguments.join(", ")
        );
    } else {
        let _ = writeln!(
            source,
            "  {}{symbol}({});",
            if matches!(function.result.shape, Shape::Void) {
                ""
            } else {
                "return "
            },
            arguments.join(", ")
        );
    }
    source.push_str("}\n");
    source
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
            .find(|definition| definition.name.ends_with(&format!("::{binding}")))
        {
            name = name.replace(&definition.name, binding);
        }
    }
    name
}

pub(super) fn export_adapters(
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
    source.push_str(&async_bridge::runtime_support(bindings, &world_c));
    source.push_str(include_str!("../../codegen/runtime/release.c"));
    source.push_str(include_str!("../../codegen/runtime/byte_vectors.h"));
    source.push_str(include_str!("../../codegen/runtime/ascii.c"));
    source.push_str(include_str!("../../codegen/runtime/utf8.c"));
    for resource in &bindings.resources {
        if resource.exported {
            continue;
        }
        let _ = writeln!(
            source,
            "void {}_zeo_drop(int32_t handle) {{ {}(({}){{handle}}); }}",
            resource.drop_c, resource.drop_c, resource.import_c
        );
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
            let _ = writeln!(
                assertions,
                "_Static_assert(sizeof({layout}) == sizeof({peer}), \"WIT record size mismatch\");"
            );
            let _ = writeln!(
                assertions,
                "_Static_assert(_Alignof({layout}) == _Alignof({peer}), \"WIT record alignment mismatch\");"
            );
            for (field, _) in &record.fields {
                let _ = writeln!(
                    assertions,
                    "_Static_assert(offsetof({layout}, {field}) == offsetof({peer}, {field}), \"WIT record field mismatch\");"
                );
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
        let _ = write!(
            source,
            "struct {opaque} {{ {} value; bool transferred; }};\nextern void {}({});\nvoid {stem}_destructor({opaque}* rep) {{ if (!rep->transferred) {}(rep->value); free(rep); }}\n",
            types[&resource.name], destructor.symbol, types[&resource.name], destructor.symbol
        );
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

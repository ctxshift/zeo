use super::Prepared;
use super::model::{
    BindingType, Function, Shape, Variant, c_type, names, owned_resource_result, raw_record_name,
    raw_variant_name, record_owns_resource, record_type, resource, resource_type,
    variant_owns_resource, variant_type, wit_c_scalar,
};

pub(super) fn zeo_c_type(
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

pub(super) fn binding_c_type(bindings: &Prepared, ty: &BindingType, export: bool) -> String {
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

pub(super) fn result_c_type(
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

pub(super) fn binder_parameters(bindings: &Prepared, function: &Function, export: bool) -> String {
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

pub(super) fn zeo_parameters(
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

pub(super) fn variant_to_c(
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

pub(super) fn variant_from_c(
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

pub(super) fn sequence_from_c(input: &str, output: &str, text: bool, owned: bool) -> String {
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

pub(super) fn typed_list_from_c(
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

pub(super) fn typed_list_to_c(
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

pub(super) fn import_bridge(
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

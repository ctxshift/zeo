use super::{
    Binding, Class, ClassContext, ClassExport, ClassOperation, ClassRendered, Field, Function,
    HandleMode, ValueStructDef, ValueType, zeo_type,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub fn render_class(
    class: &Class,
    context: &ClassContext<'_>,
    emitted_raw: &mut BTreeSet<String>,
) -> Result<ClassRendered, String> {
    if class
        .constructors
        .iter()
        .filter(|function| function.zeo_alias.is_none())
        .count()
        > 1
    {
        return Err(format!(
            "C++ class '{}' has multiple constructors; select an overload explicitly",
            context.cxx_name
        ));
    }
    let name = context.zeo_name;
    let mut source = if class.owned {
        format!("pub resource struct {name} {{ raw: RawPointer }}\n")
    } else {
        format!("pub struct {name} {{ pub raw: RawPointer }}\n")
    };
    let mut exports = vec![ClassExport {
        name: name.to_owned(),
        member: None,
        location: class.location.clone(),
    }];
    let mut needs_error = class.owned;
    let mut symbols = BTreeMap::new();
    let mut unsafe_wrappers = BTreeSet::new();
    let mut bindings = Vec::new();
    let mut make_binding = |function: Function, operation: ClassOperation, tag: &str| {
        let symbol = format!(
            "zcpp_{}",
            &crate::fingerprint::bytes(signature(context, &function, tag).as_bytes())[..24]
        );
        let binding = Binding {
            header: context.header.to_owned(),
            cxx_name: context.cxx_name.to_owned(),
            link_name: symbol.clone(),
            function,
            include_dirs: context.include_dirs.clone(),
            standard: context.standard.to_owned(),
            defines: context.defines.clone(),
            operation: Some(operation),
            import_digest: context.import_digest.to_owned(),
        };
        bindings.push(binding);
        symbol
    };
    let implicit = class
        .implicit_default_ctor
        .then(|| super::select::default_constructor(class, None));
    for constructor in class.constructors.iter().chain(implicit.iter()) {
        let ctor = format!(
            "{name}_{}",
            constructor.zeo_alias.as_deref().unwrap_or("new")
        );
        exports.push(ClassExport {
            name: ctor.clone(),
            member: Some(("new".into(), constructor.zeo_alias.clone())),
            location: constructor.location.clone(),
        });
        let symbol = make_binding(
            constructor.clone(),
            ClassOperation::Constructor(context.cxx_name.to_owned()),
            "new",
        );
        let raw = render_callable(
            &mut source,
            &ctor,
            &symbol,
            constructor,
            None,
            Some(name),
            emitted_raw,
        )?;
        symbols.insert(raw, symbol);
        unsafe_wrappers.insert(ctor);
    }
    for method in &class.methods {
        let method_name = method
            .name
            .strip_prefix(&format!("{}::", class.name))
            .unwrap_or(&method.name);
        let short_name = method.zeo_alias.as_deref().unwrap_or(method_name);
        let zeo_name = format!("{name}_{short_name}");
        exports.push(ClassExport {
            name: zeo_name.clone(),
            member: Some((method_name.to_owned(), method.zeo_alias.clone())),
            location: method.location.clone(),
        });
        let symbol = make_binding(
            method.clone(),
            ClassOperation::Method {
                class: context.cxx_name.to_owned(),
                name: method_name.to_owned(),
            },
            &format!("method:{method_name}"),
        );
        needs_error |= method.may_throw;
        let raw = render_callable(
            &mut source,
            &zeo_name,
            &symbol,
            method,
            (!method.static_method).then_some((name, method.const_method)),
            None,
            emitted_raw,
        )?;
        symbols.insert(raw, symbol);
        unsafe_wrappers.insert(zeo_name);
    }
    if class.owned {
        let release = format!("{name}_release");
        let release_location = class
            .destructor_location
            .clone()
            .unwrap_or_else(|| class.location.clone());
        exports.push(ClassExport {
            name: release.clone(),
            member: None,
            location: release_location.clone(),
        });
        let function = Function {
            name: release.clone(),
            zeo_alias: None,
            result: ValueType::Void,
            parameters: Vec::new(),
            parameter_names: Vec::new(),
            static_method: false,
            const_method: false,
            may_throw: false,
            overload: None,
            usr: None,
            location: release_location,
        };
        let symbol = make_binding(
            function,
            ClassOperation::Release(context.cxx_name.to_owned()),
            "release",
        );
        let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
        if emitted_raw.insert(raw.clone()) {
            let _ = writeln!(source, "extern C fn {raw}(self: RawPointer) -> void;");
        }
        let _ = writeln!(
            source,
            "pub fn {release}(self: {name}) -> void {{ unsafe {{ const raw = self.raw; intrinsic.ownership.assume_released(move self); {raw}(raw); }} }}"
        );
        symbols.insert(raw, symbol);
        unsafe_wrappers.insert(release);
    }
    for (field, alias) in &class.fields {
        let rendered = render_field(
            field,
            context,
            alias.as_deref().unwrap_or(&field.name),
            emitted_raw,
        )?;
        source.push_str(&rendered.source);
        symbols.extend(rendered.symbols);
        unsafe_wrappers.extend(rendered.unsafe_wrappers);
        bindings.extend(rendered.bindings);
        exports.extend(rendered.exports);
    }
    for (member, constant) in &class.constants {
        let ty = zeo_type(&constant.ty)?;
        let constant_name = member.alias.as_deref().unwrap_or(&member.name);
        let name = format!("{name}_{constant_name}");
        exports.push(ClassExport {
            name: name.clone(),
            member: Some((member.name.clone(), member.alias.clone())),
            location: constant.location.clone(),
        });
        let _ = writeln!(source, "pub const {name}: {ty} = {};", constant.value);
    }
    Ok(ClassRendered {
        source,
        symbols,
        unsafe_wrappers,
        bindings,
        exports,
        needs_error,
    })
}

pub fn render_field(
    field: &Field,
    context: &ClassContext<'_>,
    name: &str,
    emitted_raw: &mut BTreeSet<String>,
) -> Result<ClassRendered, String> {
    let mut source = String::new();
    let mut symbols = BTreeMap::new();
    let mut unsafe_wrappers = BTreeSet::new();
    let mut bindings = Vec::new();
    let mut exports = Vec::new();
    for setter in [false, true] {
        if setter && field.readonly {
            continue;
        }
        let tag = if setter { "set" } else { "get" };
        let zeo_name = if setter {
            format!("{}_set_{name}", context.zeo_name)
        } else {
            format!("{}_{name}", context.zeo_name)
        };
        exports.push(ClassExport {
            name: zeo_name.clone(),
            member: Some((
                field.name.clone(),
                (name != field.name).then(|| name.to_owned()),
            )),
            location: field.location.clone(),
        });
        let function = Function {
            name: zeo_name.clone(),
            zeo_alias: None,
            result: if setter {
                ValueType::Void
            } else {
                field.ty.clone()
            },
            parameters: if setter {
                vec![field.ty.clone()]
            } else {
                Vec::new()
            },
            parameter_names: if setter {
                vec!["value".into()]
            } else {
                Vec::new()
            },
            static_method: false,
            const_method: !setter,
            may_throw: false,
            overload: None,
            usr: None,
            location: field.location.clone(),
        };
        let signature = signature(context, &function, &format!("field:{}:{tag}", field.name));
        let symbol = format!(
            "zcpp_{}",
            &crate::fingerprint::bytes(signature.as_bytes())[..24]
        );
        let raw = render_callable(
            &mut source,
            &zeo_name,
            &symbol,
            &function,
            Some((context.zeo_name, !setter)),
            None,
            emitted_raw,
        )?;
        symbols.insert(raw, symbol.clone());
        unsafe_wrappers.insert(zeo_name);
        bindings.push(Binding {
            header: context.header.to_owned(),
            cxx_name: format!("{}::{}", field.class, field.name),
            link_name: symbol,
            function,
            include_dirs: context.include_dirs.clone(),
            standard: context.standard.to_owned(),
            defines: context.defines.clone(),
            operation: Some(if setter {
                ClassOperation::FieldSet {
                    class: field.class.clone(),
                    name: field.name.clone(),
                }
            } else {
                ClassOperation::FieldGet {
                    class: field.class.clone(),
                    name: field.name.clone(),
                }
            }),
            import_digest: context.import_digest.to_owned(),
        });
    }
    Ok(ClassRendered {
        source,
        symbols,
        unsafe_wrappers,
        bindings,
        exports,
        needs_error: false,
    })
}

#[must_use]
pub fn zeo_parameter_names(function: &Function, has_self: bool) -> Vec<String> {
    let mut used = BTreeSet::from(["outcome".to_owned()]);
    if has_self {
        used.insert("self".to_owned());
    }
    let mut names = function
        .parameter_names
        .iter()
        .take(function.parameters.len())
        .map(|name| {
            if crate::syntax::is_identifier(name) && used.insert(name.clone()) {
                name.clone()
            } else {
                String::new()
            }
        })
        .collect::<Vec<_>>();
    names.resize(function.parameters.len(), String::new());
    for (index, name) in names.iter_mut().enumerate() {
        if name.is_empty() {
            let mut fallback = format!("p{index}");
            while !used.insert(fallback.clone()) {
                fallback.push('_');
            }
            *name = fallback;
        }
    }
    names
}

fn signature(context: &ClassContext<'_>, function: &Function, tag: &str) -> String {
    fn key(ty: &ValueType) -> String {
        match ty {
            ValueType::ValueStruct {
                definition,
                by_const_ref,
            } => {
                format!("value:{}:{by_const_ref}", definition.cpp_type)
            }
            ValueType::ClassHandle { cpp_type, mode, .. } => format!("handle:{cpp_type}:{mode:?}"),
            _ => format!("{ty:?}"),
        }
    }
    let parameters = function.parameters.iter().map(key).collect::<Vec<_>>();
    let result = key(&function.result);
    format!(
        "{}\0{}\0{tag}\0{parameters:?}\0{result}\0{:?}\0{}:{}:{}:{}",
        context.header.display(),
        context.cxx_name,
        function
            .overload
            .as_ref()
            .map(|overload| &overload.canonical_params),
        function.parameters.len(),
        function.static_method,
        function.const_method,
        function.may_throw,
    )
}

pub fn render_value_struct(record: &ValueStructDef, source: &mut String) -> Result<(), String> {
    let _ = writeln!(source, "pub repr(C) struct {} {{", record.zeo_name);
    for field in &record.fields {
        if !crate::syntax::is_identifier(&field.name) {
            return Err(format!(
                "C++ value field '{}' is not a Zeo identifier",
                field.name
            ));
        }
        let ty = zeo_type(&field.ty)?;
        let _ = writeln!(source, "    pub {}: {ty},", field.name);
    }
    source.push_str("}\n");
    Ok(())
}

pub fn render_function(
    function: Function,
    context: &ClassContext<'_>,
    emitted_raw: &mut BTreeSet<String>,
) -> Result<ClassRendered, String> {
    let signature = signature(context, &function, "function");
    let symbol = format!(
        "zcpp_{}",
        &crate::fingerprint::bytes(signature.as_bytes())[..24]
    );
    let mut source = String::new();
    let raw = render_callable(
        &mut source,
        context.zeo_name,
        &symbol,
        &function,
        None,
        None,
        emitted_raw,
    )?;
    let needs_error = function.may_throw;
    let binding = Binding {
        header: context.header.to_owned(),
        cxx_name: context.cxx_name.to_owned(),
        link_name: symbol.clone(),
        function,
        include_dirs: context.include_dirs.clone(),
        standard: context.standard.to_owned(),
        defines: context.defines.clone(),
        operation: None,
        import_digest: context.import_digest.to_owned(),
    };
    Ok(ClassRendered {
        source,
        symbols: BTreeMap::from([(raw, symbol)]),
        unsafe_wrappers: BTreeSet::from([context.zeo_name.to_owned()]),
        bindings: vec![binding],
        exports: Vec::new(),
        needs_error,
    })
}

fn render_callable(
    source: &mut String,
    name: &str,
    symbol: &str,
    function: &Function,
    receiver: Option<(&str, bool)>,
    constructor: Option<&str>,
    emitted_raw: &mut BTreeSet<String>,
) -> Result<String, String> {
    let names = zeo_parameter_names(function, receiver.is_some());
    let suffix = symbol.trim_start_matches("zcpp_");
    let raw = format!("raw_{suffix}");
    let mut params = Vec::new();
    let mut raw_params = Vec::new();
    let mut args = Vec::new();
    if let Some((class, is_const)) = receiver {
        let qualifier = if is_const { "" } else { "mut " };
        params.push(format!("self: &{qualifier}{class}"));
        raw_params.push("self: RawPointer".into());
        args.push("(*self).raw".into());
    }
    for (index, (ty, name)) in function.parameters.iter().zip(&names).enumerate() {
        let p = format!("p{index}");
        match ty {
            ValueType::StringView { .. } => {
                params.push(format!("{name}: Text"));
                raw_params.extend([format!("{p}_data: RawPointer"), format!("{p}_len: usize")]);
                args.extend([
                    format!("intrinsic.mem.raw_slice(intrinsic.text.bytes({name}))"),
                    format!("intrinsic.text.len({name})"),
                ]);
            }
            ValueType::ClassHandle { zeo_name, mode, .. } => {
                let qualifier = if *mode == HandleMode::MutRefParam {
                    "mut "
                } else {
                    ""
                };
                params.push(format!("{name}: &{qualifier}{zeo_name}"));
                raw_params.push(format!("{p}: RawPointer"));
                args.push(format!("(*{name}).raw"));
            }
            _ => {
                let ty = zeo_type(ty)?;
                params.push(format!("{name}: {ty}"));
                raw_params.push(format!("{p}: {ty}"));
                args.push(name.clone());
            }
        }
    }
    let class = constructor.or(match &function.result {
        ValueType::ClassHandle { zeo_name, .. } => Some(zeo_name.as_str()),
        _ => None,
    });
    let result = if let Some(class) = class {
        class
    } else {
        zeo_type(&function.result)?
    };
    let raw_result = if class.is_some() {
        "RawPointer"
    } else {
        result
    };
    let convert = |value: &str| {
        class.map_or_else(
            || value.to_owned(),
            |class| format!("{class} {{ raw: {value} }}"),
        )
    };
    let params = params.join(", ");
    let raw_params = raw_params.join(", ");
    let args = args.join(", ");
    if function.may_throw || constructor.is_some() {
        let outcome = format!("CppOutcome_{suffix}");
        let (field, success) = if result == "void" {
            (String::new(), "Result.Ok".into())
        } else {
            (
                format!(", pub value: {raw_result}"),
                format!("Result.Ok({})", convert("outcome.value")),
            )
        };
        if emitted_raw.insert(raw.clone()) {
            let _ = writeln!(
                source,
                "repr(C) struct {outcome} {{ pub error: i32{field} }}\nextern C fn {raw}({raw_params}) -> {outcome};"
            );
        }
        let _ = writeln!(
            source,
            "pub fn {name}({params}) -> Result<{result}, CppError> {{ unsafe {{ const outcome = {raw}({args}); if outcome.error == 0 {{ return {success}; }} if outcome.error == 1 {{ return Result.Err(CppError.AllocationFailure); }} if outcome.error == 2 {{ return Result.Err(CppError.StandardException); }} return Result.Err(CppError.UnknownException); }} }}"
        );
    } else {
        if emitted_raw.insert(raw.clone()) {
            let _ = writeln!(source, "extern C fn {raw}({raw_params}) -> {raw_result};");
        }
        let body = if result == "void" {
            format!("{raw}({args});")
        } else {
            format!("return {};", convert(&format!("{raw}({args})")))
        };
        let _ = writeln!(
            source,
            "pub fn {name}({params}) -> {result} {{ unsafe {{ {body} }} }}"
        );
    }
    Ok(raw)
}

use super::{
    Binding, Class, ClassContext, ClassExport, ClassOperation, ClassRendered, Field, Function,
    ValueType, zeo_type,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub fn render_class(
    class: &Class,
    context: &ClassContext<'_>,
    emitted_raw: &mut BTreeSet<String>,
) -> Result<ClassRendered, String> {
    if class.constructors.len() > 1 {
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
            &crate::fingerprint::bytes(
                format!("{}\0{}\0{tag}", context.header.display(), context.cxx_name).as_bytes()
            )[..24]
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
    if class.owned {
        let constructor = class
            .constructors
            .first()
            .cloned()
            .unwrap_or_else(|| super::select::default_constructor(class, None));
        let names = zeo_parameter_names(&constructor, false);
        let parameters = zeo_parameters(&constructor.parameters, &names)?;
        let ctor = format!(
            "{name}_{}",
            constructor.zeo_alias.as_deref().unwrap_or("new")
        );
        exports.push(ClassExport {
            name: ctor.clone(),
            member: Some("new".into()),
            location: constructor.location.clone(),
        });
        let tag = format!("new:{:?}", constructor.parameters);
        let symbol = make_binding(
            constructor,
            ClassOperation::Constructor(context.cxx_name.to_owned()),
            &tag,
        );
        let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
        let outcome = format!("CppOutcome_{}", symbol.trim_start_matches("zcpp_"));
        if emitted_raw.insert(raw.clone()) {
            let _ = writeln!(
                source,
                "repr(C) struct {outcome} {{ pub error: i32, pub value: RawPointer }}\nextern C fn {raw}({}) -> {outcome};",
                parameters.join(", ")
            );
        }
        let arguments = names.join(", ");
        let _ = writeln!(
            source,
            "pub fn {ctor}({}) -> Result<{name}, CppError> {{ unsafe {{ const outcome = {raw}({arguments}); if outcome.error == 0 {{ return Result.Ok({name} {{ raw: outcome.value }}); }} if outcome.error == 1 {{ return Result.Err(CppError.AllocationFailure); }} if outcome.error == 2 {{ return Result.Err(CppError.StandardException); }} return Result.Err(CppError.UnknownException); }} }}",
            parameters.join(", ")
        );
        symbols.insert(raw, symbol);
        unsafe_wrappers.insert(ctor);
    }
    let mut seen = BTreeSet::new();
    for method in &class.methods {
        if !seen.insert(&method.name) {
            return Err(format!(
                "C++ method '{}' is overloaded; select an overload explicitly",
                method.name
            ));
        }
        let method_name = method.name.rsplit("::").next().unwrap_or(&method.name);
        let short_name = method.zeo_alias.as_deref().unwrap_or(method_name);
        let zeo_name = format!("{name}_{short_name}");
        exports.push(ClassExport {
            name: zeo_name.clone(),
            member: Some(method_name.to_owned()),
            location: method.location.clone(),
        });
        let mut zeo_params = if method.static_method {
            Vec::new()
        } else if method.const_method {
            vec![format!("self: &{name}")]
        } else {
            vec![format!("self: &mut {name}")]
        };
        let names = zeo_parameter_names(method, !method.static_method);
        zeo_params.extend(zeo_parameters(&method.parameters, &names)?);
        let symbol = make_binding(
            method.clone(),
            ClassOperation::Method {
                class: context.cxx_name.to_owned(),
                name: method_name.to_owned(),
            },
            &format!("method:{method_name}"),
        );
        let suffix = symbol.trim_start_matches("zcpp_");
        let raw = format!("raw_{suffix}");
        let result = zeo_type(&method.result)?;
        let mut raw_params = if method.static_method {
            Vec::new()
        } else {
            vec!["self: RawPointer".to_owned()]
        };
        let raw_names = (0..method.parameters.len())
            .map(|i| format!("p{i}"))
            .collect::<Vec<_>>();
        raw_params.extend(zeo_parameters(&method.parameters, &raw_names)?);
        let arguments = names.join(", ");
        let arguments = if method.static_method {
            arguments
        } else if arguments.is_empty() {
            "(*self).raw".to_owned()
        } else {
            format!("(*self).raw, {arguments}")
        };
        if method.may_throw {
            needs_error = true;
            let outcome = format!("CppOutcome_{suffix}");
            let field = if result == "void" {
                String::new()
            } else {
                format!(", pub value: {result}")
            };
            if emitted_raw.insert(raw.clone()) {
                let _ = writeln!(
                    source,
                    "repr(C) struct {outcome} {{ pub error: i32{field} }}\nextern C fn {raw}({}) -> {outcome};",
                    raw_params.join(", ")
                );
            }
            let success = if result == "void" {
                "Result.Ok".to_owned()
            } else {
                "Result.Ok(outcome.value)".to_owned()
            };
            let _ = writeln!(
                source,
                "pub fn {zeo_name}({}) -> Result<{result}, CppError> {{ unsafe {{ const outcome = {raw}({arguments}); if outcome.error == 0 {{ return {success}; }} if outcome.error == 1 {{ return Result.Err(CppError.AllocationFailure); }} if outcome.error == 2 {{ return Result.Err(CppError.StandardException); }} return Result.Err(CppError.UnknownException); }} }}",
                zeo_params.join(", ")
            );
        } else {
            if emitted_raw.insert(raw.clone()) {
                let _ = writeln!(
                    source,
                    "extern C fn {raw}({}) -> {result};",
                    raw_params.join(", ")
                );
            }
            let _ = writeln!(
                source,
                "pub fn {zeo_name}({}) -> {result} {{ unsafe {{ return {raw}({arguments}); }} }}",
                zeo_params.join(", ")
            );
        }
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
            member: Some(member.name.clone()),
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
    let ty = zeo_type(&field.ty)?;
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
        let symbol = format!(
            "zcpp_{}",
            &crate::fingerprint::bytes(
                format!(
                    "{}\0{}\0{}\0{tag}",
                    context.header.display(),
                    field.class,
                    field.name
                )
                .as_bytes()
            )[..24]
        );
        let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
        let zeo_name = if setter {
            format!("{}_set_{name}", context.zeo_name)
        } else {
            format!("{}_{name}", context.zeo_name)
        };
        exports.push(ClassExport {
            name: zeo_name.clone(),
            member: Some(field.name.clone()),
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
            location: field.location.clone(),
        };
        if setter {
            if emitted_raw.insert(raw.clone()) {
                let _ = writeln!(
                    source,
                    "extern C fn {raw}(self: RawPointer, value: {ty}) -> void;"
                );
            }
            let _ = writeln!(
                source,
                "pub fn {zeo_name}(self: &mut {}, value: {ty}) -> void {{ unsafe {{ {raw}((*self).raw, value); }} }}",
                context.zeo_name
            );
        } else {
            if emitted_raw.insert(raw.clone()) {
                let _ = writeln!(source, "extern C fn {raw}(self: RawPointer) -> {ty};");
            }
            let _ = writeln!(
                source,
                "pub fn {zeo_name}(self: &{}) -> {ty} {{ unsafe {{ return {raw}((*self).raw); }} }}",
                context.zeo_name
            );
        }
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

fn zeo_parameters(parameters: &[ValueType], names: &[String]) -> Result<Vec<String>, String> {
    parameters
        .iter()
        .zip(names)
        .map(|(ty, name)| zeo_type(ty).map(|ty| format!("{name}: {ty}")))
        .collect()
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

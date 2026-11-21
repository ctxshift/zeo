use super::{
    Binding, Class, ClassContext, ClassOperation, ClassRendered, Field, Function, ValueType,
    zeo_type,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub fn render_class(class: &Class, context: &ClassContext<'_>) -> Result<ClassRendered, String> {
    if class.constructors.len() > 1 {
        return Err(format!(
            "C++ class '{}' has multiple constructors; select an overload explicitly",
            context.cxx_name
        ));
    }
    let name = context.zeo_name;
    let mut source = format!("use intrinsic;\npub resource struct {name} {{ raw: RawPointer }}\n");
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
    let constructor = class
        .constructors
        .first()
        .cloned()
        .unwrap_or_else(|| Function {
            name: format!("{}::{}", context.cxx_name, class.name),
            result: ValueType::Void,
            parameters: Vec::new(),
            parameter_names: Vec::new(),
            static_method: false,
            const_method: false,
            may_throw: true,
            location: class.location.clone(),
        });
    let names = zeo_parameter_names(&constructor, false);
    let parameters = zeo_parameters(&constructor.parameters, &names)?;
    let ctor = format!("{name}_new");
    let symbol = make_binding(
        constructor,
        ClassOperation::Constructor(context.cxx_name.to_owned()),
        "new",
    );
    let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
    let outcome = format!("CppOutcome_{}", symbol.trim_start_matches("zcpp_"));
    let _ = writeln!(
        source,
        "repr(C) struct {outcome} {{ pub error: i32, pub value: RawPointer }}\nextern C fn {raw}({}) -> {outcome};",
        parameters.join(", ")
    );
    let arguments = names.join(", ");
    let _ = writeln!(
        source,
        "pub fn {ctor}({}) -> Result<{name}, CppError> {{ unsafe {{ const outcome = {raw}({arguments}); if outcome.error == 0 {{ return Result.Ok({name} {{ raw: outcome.value }}); }} if outcome.error == 1 {{ return Result.Err(CppError.AllocationFailure); }} if outcome.error == 2 {{ return Result.Err(CppError.StandardException); }} return Result.Err(CppError.UnknownException); }} }}",
        parameters.join(", ")
    );
    symbols.insert(raw, symbol);
    unsafe_wrappers.insert(ctor);
    let mut seen = BTreeSet::new();
    for method in &class.methods {
        if !seen.insert(&method.name) {
            return Err(format!(
                "C++ method '{}' is overloaded; select an overload explicitly",
                method.name
            ));
        }
        let method_name = method.name.rsplit("::").next().unwrap_or(&method.name);
        let zeo_name = format!("{name}_{method_name}");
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
            let outcome = format!("CppOutcome_{suffix}");
            let field = if result == "void" {
                String::new()
            } else {
                format!(", pub value: {result}")
            };
            let _ = writeln!(
                source,
                "repr(C) struct {outcome} {{ pub error: i32{field} }}\nextern C fn {raw}({}) -> {outcome};",
                raw_params.join(", ")
            );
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
            let _ = writeln!(
                source,
                "extern C fn {raw}({}) -> {result};\npub fn {zeo_name}({}) -> {result} {{ unsafe {{ return {raw}({arguments}); }} }}",
                raw_params.join(", "),
                zeo_params.join(", ")
            );
        }
        symbols.insert(raw, symbol);
        unsafe_wrappers.insert(zeo_name);
    }
    let release = format!("{name}_release");
    let function = Function {
        name: release.clone(),
        result: ValueType::Void,
        parameters: Vec::new(),
        parameter_names: Vec::new(),
        static_method: false,
        const_method: false,
        may_throw: false,
        location: class.location.clone(),
    };
    let symbol = make_binding(
        function,
        ClassOperation::Release(context.cxx_name.to_owned()),
        "release",
    );
    let raw = format!("raw_{}", symbol.trim_start_matches("zcpp_"));
    let _ = writeln!(
        source,
        "extern C fn {raw}(self: RawPointer) -> void;\npub fn {release}(self: {name}) -> void {{ unsafe {{ const raw = self.raw; intrinsic.ownership.assume_released(move self); {raw}(raw); }} }}"
    );
    symbols.insert(raw, symbol);
    unsafe_wrappers.insert(release);
    Ok(ClassRendered {
        source,
        symbols,
        unsafe_wrappers,
        bindings,
        needs_error: true,
    })
}

pub fn render_field(
    field: &Field,
    context: &ClassContext<'_>,
    name: &str,
) -> Result<ClassRendered, String> {
    let ty = zeo_type(&field.ty)?;
    let mut source = String::new();
    let mut symbols = BTreeMap::new();
    let mut unsafe_wrappers = BTreeSet::new();
    let mut bindings = Vec::new();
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
        let function = Function {
            name: zeo_name.clone(),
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
            let _ = writeln!(
                source,
                "extern C fn {raw}(self: RawPointer, value: {ty}) -> void;\npub fn {zeo_name}(self: &mut {}, value: {ty}) -> void {{ unsafe {{ {raw}((*self).raw, value); }} }}",
                context.zeo_name
            );
        } else {
            let _ = writeln!(
                source,
                "extern C fn {raw}(self: RawPointer) -> {ty};\npub fn {zeo_name}(self: &{}) -> {ty} {{ unsafe {{ return {raw}((*self).raw); }} }}",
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

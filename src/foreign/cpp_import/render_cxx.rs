use super::{
    Binding, ClassOperation, EXCEPTION_MESSAGE_CAPACITY, ExceptionMessage, HandleMode, RecordUse,
    ValueStructDef, ValueType,
};
use std::collections::BTreeSet;
use std::fmt::Write as _;

pub fn adapter(binding: &Binding) -> Result<String, String> {
    adapter_unit(&[binding])
}

/// Render wrappers for a single header into one C++ translation unit.
pub fn adapter_unit(bindings: &[&Binding]) -> Result<String, String> {
    let header = super::canonical_key(
        &bindings
            .first()
            .ok_or("C++ adapter unit requires a binding")?
            .header,
    )?;
    for binding in &bindings[1..] {
        if super::canonical_key(&binding.header)? != header {
            return Err("C++ adapter unit requires bindings from the same header".into());
        }
    }
    let header = header.display().to_string().replace('\\', "/");
    if header.contains('"') {
        return Err("C++ header path cannot contain a quote".into());
    }

    let mut source = String::from("#include <cstdint>\n#include <cstddef>\n");
    let results = bindings.iter().map(|binding| &binding.function.result);
    let types = || {
        results.clone().chain(
            bindings
                .iter()
                .flat_map(|binding| &binding.function.parameters),
        )
    };
    let has_values = types().any(|ty| matches!(ty, ValueType::ValueStruct { .. }));
    let has_view = types().any(|ty| matches!(ty, ValueType::StringView { .. }));
    if bindings.iter().any(|binding| {
        binding.function.may_throw
            || matches!(binding.operation, Some(ClassOperation::Constructor(_)))
    }) {
        source.push_str("#include <exception>\n#include <new>\n");
    }
    if has_values
        || bindings.iter().any(|binding| {
            !binding.exceptions.mappings.is_empty()
                || matches!(binding.operation, Some(ClassOperation::Release(_)))
        })
    {
        source.push_str("#include <type_traits>\n");
    }
    if has_values {
        source.push_str("#include <cstring>\n");
    }
    if has_view {
        source.push_str("#include <string_view>\n");
    }
    // A const std::string& result also uses the view ABI. Its declaration may
    // only forward-declare std::string, so the adapter supplies the definition.
    if types().any(|ty| matches!(ty, ValueType::String(_)))
        || results
            .clone()
            .any(|ty| matches!(ty, ValueType::StringView { by_const_ref: true }))
    {
        source.push_str("#include <string>\n");
    }
    if results.clone().any(|ty| {
        matches!(
            ty,
            ValueType::Pointer { is_ref: true, .. }
                | ValueType::ClassHandle {
                    mode: HandleMode::NonOwningRefReturn,
                    ..
                }
        )
    }) {
        source.push_str("#include <memory>\n");
    }
    let _ = writeln!(source, "#include \"{header}\"");
    if types().any(uses_pointer_sized_integer) {
        source.push_str("static_assert(sizeof(size_t) == sizeof(uintptr_t) && sizeof(ptrdiff_t) == sizeof(intptr_t));\n");
    }
    if has_values {
        // The compiler intrinsic can produce a trivially copyable type even when
        // it has no accessible default constructor.
        source.push_str(concat!(
            "template<class To, class From> static To zcpp_bit_cast(const From& value) noexcept {\n",
            "    return __builtin_bit_cast(To, value);\n",
            "}\n",
        ));
        let mut emitted = BTreeSet::new();
        for ty in types() {
            if let ValueType::ValueStruct { definition, .. } = ty {
                value_layout(&mut source, definition, &mut emitted)?;
            }
        }
    }
    if results
        .clone()
        .any(|ty| matches!(ty, ValueType::StringView { .. }))
    {
        source.push_str("struct zcpp_string_view { const void* data; size_t len; };\n");
    }
    for binding in bindings {
        source.push_str(&wrapper(binding)?);
    }
    Ok(source)
}

fn uses_pointer_sized_integer(ty: &ValueType) -> bool {
    match ty {
        ValueType::USize | ValueType::ISize => true,
        ValueType::ValueStruct { definition, .. } => definition
            .fields
            .iter()
            .any(|field| uses_pointer_sized_integer(&field.ty)),
        _ => false,
    }
}

fn value_name(record: &ValueStructDef) -> String {
    format!(
        "zcpp_val_{}",
        &crate::fingerprint::bytes(record.key.as_bytes())[..24]
    )
}

pub(super) fn value_layout(
    source: &mut String,
    record: &ValueStructDef,
    emitted: &mut BTreeSet<String>,
) -> Result<(), String> {
    let native = value_name(record);
    if !emitted.insert(native.clone()) {
        return Ok(());
    }
    for field in &record.fields {
        if let ValueType::ValueStruct { definition, .. } = &field.ty {
            value_layout(source, definition, emitted)?;
        }
    }
    let original = format!("{native}_cpp");
    let _ = writeln!(source, "using {original} = {};", record.cpp_type);
    let _ = writeln!(source, "struct {native} {{");
    for (index, field) in record.fields.iter().enumerate() {
        let ty = cpp_type(&field.ty)?;
        let _ = writeln!(source, "    {ty} f{index};");
    }
    let _ = writeln!(source, "}};");
    let _ = writeln!(
        source,
        "static_assert(std::is_trivially_copyable_v<{original}> && std::is_standard_layout_v<{original}>);"
    );
    let _ = writeln!(
        source,
        "static_assert(sizeof({native}) == sizeof({original}));"
    );
    let _ = writeln!(
        source,
        "static_assert(alignof({native}) == alignof({original}));"
    );
    for (index, field) in record.fields.iter().enumerate() {
        let _ = writeln!(
            source,
            "static_assert(offsetof({native}, f{index}) == offsetof({original}, {}));",
            field.name
        );
    }
    Ok(())
}

pub(super) fn overload_call(
    function: &super::Function,
    name: &str,
    class: Option<&str>,
    constructor: bool,
    arguments: &str,
) -> String {
    if constructor {
        return format!("new {}({arguments})", class.expect("constructor class"));
    }
    let instance = class.filter(|_| !function.static_method);
    let target = if class.is_none() && !name.starts_with("::") {
        format!("::{name}")
    } else {
        name.to_owned()
    };
    let overload = function.overload.as_ref().expect("selected overload");
    if overload.canonical_params.len() == function.parameters.len() {
        let result = &overload.return_type;
        let params = overload.canonical_params.join(", ");
        if let Some(class) = instance {
            let qualifier = match (function.const_method, overload.lvalue_ref) {
                (true, true) => " const &",
                (true, false) => " const",
                (false, true) => " &",
                (false, false) => "",
            };
            return format!(
                "(zcpp_self->*static_cast<{result} ({class}::*)({params}){qualifier}>(&{target}))({arguments})"
            );
        }
        return format!("static_cast<{result} (*)({params})>(&{target})({arguments})");
    }
    match instance {
        Some(class) => {
            let member = name
                .strip_prefix(class)
                .and_then(|name| name.strip_prefix("::"))
                .expect("qualified member name");
            format!("zcpp_self->{member}({arguments})")
        }
        None => format!("{target}({arguments})"),
    }
}

fn wrapper(binding: &Binding) -> Result<String, String> {
    let function = &binding.function;
    let symbol = &binding.link_name;
    let mut parameters = Vec::new();
    let mut arguments = Vec::new();
    let mut setup = String::new();
    for (index, ty) in function.parameters.iter().enumerate() {
        let p = format!("zcpp_p{index}");
        let exact_argument = |argument: String| match &function.overload {
            Some(overload) => format!(
                "static_cast<{}>({argument})",
                overload.canonical_params[index]
            ),
            None => argument,
        };
        if matches!(ty, ValueType::StringView { .. } | ValueType::String(_)) {
            parameters.push(format!("void* {p}_data"));
            parameters.push(format!("size_t {p}_len"));
            let (class, keep_local) = match ty {
                ValueType::String(kind) => ("::std::string", *kind == RecordUse::ConstRef),
                _ => ("::std::string_view", true),
            };
            let mut argument = format!(
                "({p}_len == 0 ? {class}() : {class}(static_cast<const char*>({p}_data), {p}_len))"
            );
            if keep_local {
                let _ = write!(setup, "const auto {p}_text = {argument}; ");
                argument = format!("{p}_text");
            }
            arguments.push(exact_argument(argument));
            continue;
        }
        parameters.push(format!("{} {p}", cpp_type(ty)?));
        let argument = match ty {
            ValueType::Pointer {
                cpp_type,
                is_ref: true,
                ..
            } => format!("*reinterpret_cast<{cpp_type}*>({p})"),
            ValueType::Pointer { cpp_type, .. } => {
                let cast = if matches!(cpp_type.as_str(), "void *" | "const void *") {
                    "static_cast"
                } else {
                    "reinterpret_cast"
                };
                format!("{cast}<{cpp_type}>({p})")
            }
            ValueType::Enum { cpp_type, .. } => format!("static_cast<{cpp_type}>({p})"),
            ValueType::ValueStruct {
                definition,
                by_const_ref,
            } => {
                let cast = format!("zcpp_bit_cast<{}>({p})", definition.cpp_type);
                if *by_const_ref {
                    let _ = write!(setup, "const auto {p}_value = {cast}; ");
                    format!("{p}_value")
                } else {
                    cast
                }
            }
            ValueType::ClassHandle { cpp_type, mode, .. } => {
                let qualifier = if *mode == HandleMode::ConstRefParam {
                    "const "
                } else {
                    ""
                };
                format!("*static_cast<{qualifier}{cpp_type}*>({p})")
            }
            _ => p,
        };
        arguments.push(exact_argument(argument));
    }
    let arguments = arguments.join(", ");
    let result = cpp_type(&function.result)?;
    let constructor = matches!(&binding.operation, Some(ClassOperation::Constructor(_)));
    let call = if function.overload.is_some() {
        let class = match &binding.operation {
            Some(ClassOperation::Constructor(class)) => Some(class.as_str()),
            Some(ClassOperation::Method { class, .. }) => {
                if !function.static_method {
                    parameters.insert(0, "void* zcpp_raw_self".into());
                    let qualifier = if function.const_method { "const " } else { "" };
                    let _ = write!(
                        setup,
                        "auto* zcpp_self = static_cast<{qualifier}{class}*>(zcpp_raw_self); "
                    );
                }
                Some(class.as_str())
            }
            _ => None,
        };
        overload_call(function, &function.name, class, constructor, &arguments)
    } else {
        match &binding.operation {
            None => format!(
                "::{}({arguments})",
                binding.cxx_name.trim_start_matches("::")
            ),
            Some(ClassOperation::Constructor(class)) => {
                format!("new {class}({arguments})")
            }
            Some(ClassOperation::Method { class, name }) if function.static_method => {
                format!("{class}::{name}({arguments})")
            }
            Some(ClassOperation::Method { class, name }) => {
                parameters.insert(0, "void* zcpp_self".into());
                let qualifier = if function.const_method { "const " } else { "" };
                format!("static_cast<{qualifier}{class}*>(zcpp_self)->{name}({arguments})")
            }
            Some(ClassOperation::Release(class)) => {
                return Ok(format!(
                    "static_assert(std::is_nothrow_destructible_v<{class}>);\nextern \"C\" void {symbol}(void* zcpp_self) noexcept {{ delete static_cast<{class}*>(zcpp_self); }}\n"
                ));
            }
            Some(ClassOperation::FieldGet { class, name }) => {
                parameters.insert(0, "void* zcpp_self".into());
                format!("static_cast<const {class}*>(zcpp_self)->{name}")
            }
            Some(ClassOperation::FieldSet { class, name }) => {
                parameters.insert(0, "void* zcpp_self".into());
                format!("static_cast<{class}*>(zcpp_self)->{name} = {arguments}")
            }
        }
    };
    let (result, value) = if constructor {
        ("void*".into(), call)
    } else {
        let value = match &function.result {
            ValueType::Pointer { is_ref: true, .. }
            | ValueType::ClassHandle {
                mode: HandleMode::NonOwningRefReturn,
                ..
            } => {
                format!("const_cast<void*>(static_cast<const void*>(std::addressof({call})))")
            }
            ValueType::Pointer { .. } => {
                format!("const_cast<void*>(static_cast<const void*>({call}))")
            }
            ValueType::Enum { .. } => format!("static_cast<{result}>({call})"),
            ValueType::ValueStruct { .. } => format!("zcpp_bit_cast<{result}>({call})"),
            ValueType::ClassHandle {
                cpp_type,
                mode: HandleMode::OwnedValueReturn,
                ..
            } => format!("new {cpp_type}({call})"),
            ValueType::String(_) => format!("new ::std::string({call})"),
            ValueType::StringView { .. } => {
                let _ = write!(setup, "const auto& zcpp_view = {call}; ");
                "zcpp_string_view{zcpp_view.data(), zcpp_view.size()}".into()
            }
            _ => call,
        };
        (result, value)
    };
    let is_void = result == "void";
    if function.may_throw || constructor {
        if binding.exceptions.message == ExceptionMessage::Capture {
            parameters.push("uint8_t* zcpp_message_bytes".into());
        }
        Ok(throwing_wrapper(
            binding,
            &parameters.join(", "),
            &setup,
            &result,
            &value,
        ))
    } else {
        let parameters = parameters.join(", ");
        let body = if is_void {
            format!("{value};")
        } else {
            format!("return {value};")
        };
        Ok(format!(
            "extern \"C\" {result} {symbol}({parameters}) noexcept {{ {setup}{body} }}\n"
        ))
    }
}

fn throwing_wrapper(
    binding: &Binding,
    parameters: &str,
    setup: &str,
    result: &str,
    value: &str,
) -> String {
    let symbol = &binding.link_name;
    let outcome = format!("zcpp_outcome_{symbol}");
    let policy = &binding.exceptions;
    let capture = policy.message == ExceptionMessage::Capture;
    let message_field = if capture {
        " size_t message_len; bool message_truncated;"
    } else {
        ""
    };
    let empty_message = if capture { ", 0, false" } else { "" };
    let (field, success, empty_value) = if result == "void" {
        (
            String::new(),
            format!("{value}; return {{0{empty_message}}};"),
            "",
        )
    } else {
        (
            format!(" {result} value;"),
            format!("return {{0, {value}{empty_message}}};"),
            ", {}",
        )
    };
    let mut source = format!(
        "struct {outcome} {{ int32_t error;{field}{message_field} }};\nextern \"C\" {outcome} {symbol}({parameters}) noexcept {{ "
    );
    if capture {
        // A local callable keeps both ordinary lookup and ADL out of the header.
        let _ = write!(
            source,
            r"
    const auto zcpp_copy_what = [zcpp_message_bytes](const ::std::exception& error) noexcept {{
        struct Snapshot {{ size_t len; bool truncated; }};
        size_t len = 0;
        const char* text = error.what();
        if (!text) return Snapshot{{}};
        while (len < {EXCEPTION_MESSAGE_CAPACITY} && text[len] != '\0') {{
            zcpp_message_bytes[len] = static_cast<uint8_t>(text[len]);
            ++len;
        }}
        return Snapshot{{len, text[len] != '\0'}};
    }};
    "
        );
    }
    let _ = write!(source, "try {{ {setup}{success} }}");
    for handler in policy.handlers() {
        let (name, snapshot, message) = if policy.captures_message(&handler) {
            (
                " zcpp_error",
                "const auto zcpp_message = zcpp_copy_what(zcpp_error); ",
                ", zcpp_message.len, zcpp_message.truncated",
            )
        } else {
            ("", "", empty_message)
        };
        let catch = match handler.cpp_type {
            Some(ty) if handler.is_mapped() => format!("const ::std::remove_cv_t<{ty}>&{name}"),
            Some(ty) => format!("const {ty}&{name}"),
            None => "...".to_owned(),
        };
        let _ = write!(
            source,
            " catch ({catch}) {{ {snapshot}return {{{}{empty_value}{message}}}; }}",
            handler.code
        );
    }
    source.push_str(" }\n");
    source
}

fn cpp_type(value: &ValueType) -> Result<String, String> {
    if let Some(integer) = value.enum_integer() {
        return cpp_type(&integer);
    }
    let name = match value {
        ValueType::Void => "void",
        ValueType::Bool => "bool",
        ValueType::USize => "size_t",
        ValueType::ISize => "ptrdiff_t",
        ValueType::Signed(8) => "int8_t",
        ValueType::Signed(16) => "int16_t",
        ValueType::Signed(32) => "int32_t",
        ValueType::Signed(64) => "int64_t",
        ValueType::Unsigned(8) => "uint8_t",
        ValueType::Unsigned(16) => "uint16_t",
        ValueType::Unsigned(32) => "uint32_t",
        ValueType::Unsigned(64) => "uint64_t",
        ValueType::Float(32) => "float",
        ValueType::Float(64) => "double",
        ValueType::Pointer { .. } | ValueType::ClassHandle { .. } | ValueType::String(_) => "void*",
        ValueType::ValueStruct { definition, .. } => return Ok(value_name(definition)),
        ValueType::StringView { .. } => "zcpp_string_view",
        _ => return Err(format!("unsupported C++ ABI type: {value:?}")),
    };
    Ok(name.into())
}

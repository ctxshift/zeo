pub(crate) const FFI_OPERATIONS: &[&str] = &["callback", "callback_null"];

pub(crate) const TEXT_OPERATIONS: &[&str] = &[
    "validate",
    "bytes",
    "len",
    "copy",
    "c_string",
    "copy_heap",
    "c_string_heap",
    "c_string_into",
    "c_string_small",
    "view",
    "c_bytes",
    "c_ptr",
    "release",
    "equals",
    "is_ascii",
    "starts_with",
    "ends_with",
    "find",
    "find_byte",
    "parse_i64",
    "parse_u64",
];

const FMT_OPERATIONS: &[&str] = &[
    "format_i64",
    "format_u64",
    "format_usize",
    "format_hex_u64",
    "format_f64",
    "format_bool",
    "write_text",
    "parse_i64_slice",
];

pub(crate) const NAMESPACES: &[&str] = &[
    "mem",
    "num",
    "arena",
    "region",
    "storage",
    "map",
    "text",
    "fmt",
    "atomic",
    "cell",
    "sync",
    "env",
    "io",
    "fs",
    "os",
    "time",
    "net",
    "poll",
    "cpu",
    "thread",
    "cancel",
    "task",
    "view",
    "ffi",
    "ownership",
    "closure",
    "comptime",
    "test",
];

pub(crate) fn is_namespace(name: &str) -> bool {
    NAMESPACES.contains(&name)
}

pub(crate) fn is_library(package_name: &str) -> bool {
    matches!(package_name, "zeo-core" | "zeo-std")
}

pub(crate) fn is_builtin_path(path: &str) -> bool {
    let Some((namespace, operation)) = path.split_once('.') else {
        return false;
    };
    match namespace {
        "text" => TEXT_OPERATIONS.contains(&operation),
        "fmt" => FMT_OPERATIONS.contains(&operation),
        "ffi" => FFI_OPERATIONS.contains(&operation),
        _ => is_namespace(namespace),
    }
}

pub(crate) fn qualified<'a>(
    name: &'a str,
    imports: &std::collections::BTreeMap<String, String>,
) -> std::borrow::Cow<'a, str> {
    let Some((prefix, operation)) = name.split_once('.') else {
        return name.into();
    };
    let Some(module) = imports.get(prefix) else {
        return name.into();
    };
    if module == "builtin:intrinsic"
        || (module.ends_with(':')
            && module
                .split_once('@')
                .is_some_and(|(package, _)| is_library(package)))
    {
        return if is_builtin_path(operation) {
            operation.into()
        } else {
            name.into()
        };
    }
    if let Some(namespace) = module.strip_prefix("builtin:") {
        return format!("{namespace}.{operation}").into();
    }
    name.into()
}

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

pub(crate) const NAMESPACES: &[&str] = &[
    "mem",
    "num",
    "arena",
    "region",
    "storage",
    "map",
    "text",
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
        "ffi" => FFI_OPERATIONS.contains(&operation),
        _ => is_namespace(namespace),
    }
}

pub(crate) fn qualified<'a>(
    name: &'a str,
    imports: &std::collections::BTreeMap<String, String>,
) -> std::borrow::Cow<'a, str> {
    imported_operation(name, imports).unwrap_or_else(|| name.into())
}

pub(crate) fn imported_operation<'a>(
    name: &'a str,
    imports: &std::collections::BTreeMap<String, String>,
) -> Option<std::borrow::Cow<'a, str>> {
    let (prefix, operation) = name.split_once('.')?;
    let module = imports.get(prefix)?;
    if module == "builtin:intrinsic"
        || (module.ends_with(':')
            && module
                .split_once('@')
                .is_some_and(|(package, _)| is_library(package)))
    {
        return is_builtin_path(operation).then(|| operation.into());
    }
    let namespace = module.strip_prefix("builtin:")?;
    Some(format!("{namespace}.{operation}").into())
}

pub(crate) fn first_argument_is_type(
    callee: &crate::syntax::Expression,
    arity: usize,
    imports: &std::collections::BTreeMap<String, String>,
    value_receiver: impl FnOnce(&str) -> bool,
) -> bool {
    if !matches!(callee.kind, crate::syntax::ExpressionKind::Name) {
        return false;
    }
    let operation = imported_operation(&callee.token.text, imports);
    // FFI constructors go through ordinary function lookup after receiver methods.
    if operation.as_deref() == Some("ffi.callback_null") {
        return !value_receiver(callee.token.text.split('.').next().unwrap());
    }
    matches!(
        operation.as_deref(),
        Some(
            "mem.raw_to_callback"
                | "mem.size_of"
                | "mem.align_of"
                | "mem.raw_ptr_from_addr"
                | "mem.raw_ptr_null"
                | "mem.raw_ptr_cast"
                | "mem.raw_ptr_from_raw"
                | "mem.slice_as_raw_ptr"
                | "mem.slice_mut_as_raw_ptr"
        )
    ) || (operation.as_deref() == Some("storage.heap") && arity == 3)
}

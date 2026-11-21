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

pub(crate) fn is_builtin_path(path: &str) -> bool {
    let Some((namespace, operation)) = path.split_once('.') else {
        return false;
    };
    if namespace == "text" {
        return matches!(
            operation,
            "validate"
                | "bytes"
                | "len"
                | "copy"
                | "c_string"
                | "view"
                | "c_bytes"
                | "c_ptr"
                | "release"
                | "equals"
                | "is_ascii"
                | "starts_with"
                | "ends_with"
                | "find"
                | "find_byte"
                | "parse_i64"
                | "parse_u64"
        );
    }
    is_namespace(namespace)
}

pub(crate) fn qualified<'a>(
    name: &'a str,
    imports: &std::collections::BTreeMap<String, String>,
) -> std::borrow::Cow<'a, str> {
    let Some((prefix, operation)) = name.split_once('.') else {
        return name.into();
    };
    if matches!(prefix, "core" | "std")
        && imports.get(prefix).is_some_and(|module| {
            (prefix == "std" && module == "builtin:std")
                || (prefix == "core" && module.starts_with("zeo-core@"))
                || (prefix == "std" && module.starts_with("zeo-std@"))
        })
        && is_builtin_path(operation)
    {
        return operation.into();
    }
    if let Some(namespace) = imports
        .get(prefix)
        .and_then(|module| module.strip_prefix("builtin:"))
    {
        return format!("{namespace}.{operation}").into();
    }
    name.into()
}

pub(crate) fn is_namespace(name: &str) -> bool {
    matches!(
        name,
        "mem"
            | "num"
            | "arena"
            | "region"
            | "storage"
            | "text"
            | "atomic"
            | "cell"
            | "cpu"
            | "thread"
            | "cancel"
            | "task"
            | "view"
            | "ffi"
            | "ownership"
            | "closure"
            | "comptime"
            | "test"
    )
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
        );
    }
    is_namespace(namespace)
}

pub(crate) fn qualified<'a>(
    name: &'a str,
    imports: &std::collections::BTreeMap<String, String>,
) -> Option<&'a str> {
    let (package, operation) = name.split_once('.')?;
    if !matches!(package, "core" | "std") || !imports.contains_key(package) {
        return None;
    }
    is_builtin_path(operation).then_some(operation)
}

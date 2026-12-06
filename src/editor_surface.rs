//! Compiler vocabulary shared with editor parity checks.

#[must_use]
pub fn reserved_keywords() -> &'static [&'static str] {
    crate::syntax::RESERVED_KEYWORDS
}

#[must_use]
pub fn multi_char_operators() -> &'static [&'static str] {
    crate::syntax::MULTI_CHAR_OPERATORS
}

#[must_use]
pub fn intrinsic_namespaces() -> &'static [&'static str] {
    crate::intrinsics::NAMESPACES
}

#[must_use]
pub fn mem_operations() -> &'static [&'static str] {
    crate::check::MEM_OPERATIONS
}

#[must_use]
pub fn ffi_operations() -> &'static [&'static str] {
    crate::intrinsics::FFI_OPERATIONS
}

#[must_use]
pub fn text_operations() -> &'static [&'static str] {
    crate::intrinsics::TEXT_OPERATIONS
}

#[must_use]
pub fn comptime_properties() -> &'static [&'static str] {
    crate::constants::COMPTIME_PROPERTIES
}

#[must_use]
pub fn is_primitive_type_name(name: &str) -> bool {
    crate::check::Type::parse(
        &crate::syntax::Token {
            text: name.to_owned(),
            offset: 0,
            end: name.len(),
        },
        64,
    )
    .is_ok()
}

#[must_use]
pub fn builtin_type_names() -> &'static [&'static str] {
    crate::aggregate::BUILTIN_TYPE_NAMES
}

#[must_use]
pub fn language_surface_id() -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for source in [
        include_bytes!("frontend/syntax/lexer.rs").as_slice(),
        include_bytes!("frontend/syntax/parser.rs").as_slice(),
        include_bytes!("frontend/syntax/expr.rs").as_slice(),
        include_bytes!("frontend/intrinsics.rs").as_slice(),
        include_bytes!("tools/lsp/std_namespace.rs").as_slice(),
        include_bytes!("../assets/std-ffi.zeo").as_slice(),
        include_bytes!("../assets/std-mem.zeo").as_slice(),
        include_bytes!("../assets/std-text.zeo").as_slice(),
        include_bytes!("frontend/constants.rs").as_slice(),
        include_bytes!("semantic/check/memory.rs").as_slice(),
        include_bytes!("semantic/check/text.rs").as_slice(),
        include_bytes!("semantic/aggregate/resolve.rs").as_slice(),
    ] {
        digest.update((source.len() as u64).to_le_bytes());
        digest.update(source);
    }
    crate::fingerprint::hex(&digest.finalize())[..12].to_owned()
}

#[must_use]
pub fn comptime_entries() -> &'static [(&'static str, &'static str)] {
    crate::lsp::std_namespace::COMPTIME_ENTRIES
}

#[must_use]
pub fn namespace_description(name: &str) -> Option<&'static str> {
    crate::lsp::std_namespace::namespace_description(name)
}

fn split_overloads(rest: &str) -> Option<Vec<&str>> {
    let mut overloads = Vec::new();
    let mut depth = 1usize;
    let mut start = 0usize;
    let mut chars = rest.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            ' ' if depth == 0 && rest[index..].starts_with(" | (") => {
                overloads.push(&rest[start..index]);
                let skip = index + " | (".len();
                start = skip;
                depth = 1;
                while chars.peek().is_some_and(|&(next, _)| next < skip) {
                    chars.next();
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    overloads.push(&rest[start..]);
    Some(overloads)
}

/// Validates the reference signature notation using the compiler's declaration parser.
///
/// The reference documents use alternatives to describe parameter overloads and
/// ` | (` to pair distinct parameter/return-type overloads on one line.
#[must_use]
pub fn parse_reference_api(source: &str) -> Option<Vec<String>> {
    use std::fmt::Write as _;
    let mut declarations = String::new();
    let mut operation_indices = Vec::new();
    let mut count = 0;
    for line in source.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let declaration = line
            .strip_prefix("unsafe ")
            .unwrap_or(line)
            .strip_suffix(';')?;
        let (prefix, rest) = declaration.split_once('(')?;
        if !prefix.starts_with("fn ") {
            return None;
        }
        let overloads = split_overloads(rest)?;
        operation_indices.push(count);
        for overload in overloads {
            let mut parts = overload.split(" | ");
            write!(declarations, "extern C {prefix}({}", parts.next()?).ok()?;
            for (index, alternative) in parts.enumerate() {
                write!(declarations, ", alternative{index}: {alternative}").ok()?;
            }
            declarations.push_str(";\n");
            count += 1;
        }
    }
    let (unit, diagnostics) = crate::syntax::parse_recover(&declarations);
    (diagnostics.is_empty() && unit.functions.len() == count).then(|| {
        operation_indices
            .into_iter()
            .map(|index| unit.functions[index].name.text.clone())
            .collect()
    })
}

use serde_json::Value;
use std::collections::BTreeSet;
use zeo::editor_surface as surface;

fn assert_api(source: &str, compiler: &[&str]) {
    let names = surface::parse_reference_api(source).expect("valid Zeo reference declarations");
    assert_eq!(
        names.len(),
        compiler.len(),
        "exactly one declaration per operation"
    );
    assert_eq!(
        names.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        compiler.iter().copied().collect()
    );
}

#[test]
fn intrinsic_reference_assets_match_the_compiler() {
    let memory = include_str!("../../assets/std-mem.zeo");
    assert!(!memory.contains("AllocationError"));
    assert!(memory.contains(
        "unsafe fn slice_from_raw(lease: Lease<'a>, data: RawPointer, len: usize) -> Slice<'a> | (lease: Lease<'a>, data: RawPtr<T>, len: usize) -> Slice<'a, T>;"
    ));
    assert!(memory.contains(
        "unsafe fn slice_mut_from_raw(lease: LeaseMut<'a>, data: RawPointer, len: usize) -> SliceMut<'a> | (lease: LeaseMut<'a>, data: RawPtr<T>, len: usize) -> SliceMut<'a, T>;"
    ));
    assert!(memory.contains(
        "unsafe fn borrow_slice_raw(data: RawPointer, len: usize) -> Slice | (data: RawPtr<T>, len: usize) -> Slice<T>;"
    ));
    assert!(memory.contains(
        "unsafe fn borrow_slice_raw_mut(data: RawPointer, len: usize) -> SliceMut | (data: RawPtr<T>, len: usize) -> SliceMut<T>;"
    ));
    assert_api(memory, surface::mem_operations());
    assert_api(
        include_str!("../../assets/std-ffi.zeo"),
        surface::ffi_operations(),
    );
    assert_api(
        include_str!("../../assets/std-text.zeo"),
        surface::text_operations(),
    );

    let expected = surface::comptime_properties()
        .iter()
        .copied()
        .chain(["eval"])
        .collect::<BTreeSet<_>>();
    let entries = surface::comptime_entries();
    assert_eq!(entries.len(), expected.len());
    assert_eq!(
        entries
            .iter()
            .map(|(name, _)| *name)
            .collect::<BTreeSet<_>>(),
        expected
    );
    for namespace in surface::intrinsic_namespaces() {
        assert!(
            surface::namespace_description(namespace).is_some(),
            "{namespace}"
        );
    }
}

fn grammar() -> Value {
    serde_json::from_str(include_str!(
        "../../editors/vscode/syntaxes/zeo.tmLanguage.json"
    ))
    .unwrap()
}

fn rule<'a>(patterns: &'a [Value], scope: &str) -> &'a str {
    let mut matching = patterns.iter().filter(|rule| rule["name"] == scope);
    let pattern = matching.next().unwrap()["match"].as_str().unwrap();
    assert!(
        matching.next().is_none(),
        "duplicate grammar rule for {scope}"
    );
    pattern
}

fn alternatives<'a>(pattern: &'a str, suffix: &str) -> impl Iterator<Item = &'a str> {
    pattern
        .strip_prefix(r"\b(?:")
        .unwrap()
        .strip_suffix(suffix)
        .unwrap()
        .split('|')
}

#[test]
fn textmate_matches_the_compiler_vocabulary_exactly() {
    let grammar = grammar();
    let patterns = grammar["patterns"].as_array().unwrap();
    let reserved = [
        "keyword.control.zeo",
        "storage.modifier.zeo",
        "storage.type.zeo",
        "constant.language.zeo",
    ]
    .into_iter()
    .flat_map(|scope| alternatives(rule(patterns, scope), r")\b"))
    .collect::<BTreeSet<_>>();
    // The grammar also highlights contextual syntax and built-in value constructors.
    let contextual = [
        "None",
        "Some",
        "Ok",
        "Err",
        "OutOfMemory",
        "schema",
        "portable",
        "inline",
        "local",
        "export",
        "repr",
        "transparent",
        "derive",
        "own",
        "c",
    ];
    assert_eq!(
        reserved,
        surface::reserved_keywords()
            .iter()
            .copied()
            .chain(contextual)
            .collect()
    );

    let types = alternatives(rule(patterns, "support.type.zeo"), r")\b").collect::<BTreeSet<_>>();
    assert_eq!(
        types,
        surface::builtin_type_names().iter().copied().collect()
    );

    let namespaces = alternatives(rule(patterns, "support.other.namespace.zeo"), r")(?=\s*\.)")
        .collect::<BTreeSet<_>>();
    assert_eq!(
        namespaces,
        surface::intrinsic_namespaces()
            .iter()
            .copied()
            .chain(["intrinsic", "std", "core", "reflect"])
            .collect()
    );

    let operator_index = patterns
        .iter()
        .position(|rule| rule["name"] == "keyword.operator.zeo")
        .unwrap();
    let punctuation_index = patterns
        .iter()
        .position(|rule| rule["name"] == "punctuation.separator.zeo")
        .unwrap();
    assert!(operator_index < punctuation_index);
    let regex = rule(patterns, "keyword.operator.zeo")
        .strip_suffix("|[=+*/%~&|^!<>-]")
        .unwrap();
    let mut operators = Vec::new();
    let mut operator = String::new();
    let mut chars = regex.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => operator.push(chars.next().unwrap()),
            '|' => operators.push(std::mem::take(&mut operator)),
            '.' | '*' | '+' | '^' => panic!("operator character {ch} must be escaped"),
            _ => operator.push(ch),
        }
    }
    operators.push(operator);
    assert_eq!(operators.len(), surface::multi_char_operators().len());
    assert_eq!(
        operators
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        surface::multi_char_operators().iter().copied().collect()
    );
    for operator in surface::multi_char_operators() {
        let matched = operators
            .iter()
            .find(|candidate| operator.starts_with(candidate.as_str()));
        assert_eq!(matched.map(String::as_str), Some(*operator));
    }
}

#[test]
fn textmate_primitive_pattern_covers_the_compiler_widths_and_scalar_names() {
    let grammar = grammar();
    let patterns = grammar["patterns"].as_array().unwrap();
    // Verify the exact bounded regex here. The editor suite exercises it in Oniguruma.
    assert_eq!(
        rule(patterns, "support.type.primitive.zeo"),
        r"\b(?:[iu](?:[1-9]|[1-9][0-9]|1[01][0-9]|12[0-8])|[iu]size|f32|f64|bool|void)\b"
    );
    for name in ["f32", "f64", "bool", "void", "isize", "usize"] {
        assert!(surface::is_primitive_type_name(name), "{name}");
    }
    for prefix in ['i', 'u'] {
        for width in 0..=256 {
            let name = format!("{prefix}{width}");
            assert_eq!(
                surface::is_primitive_type_name(&name),
                (1..=128).contains(&width),
                "{name}"
            );
        }
    }
    for name in ["i01", "f128", "b32", "usize_suffix"] {
        assert!(!surface::is_primitive_type_name(name), "{name}");
    }
}

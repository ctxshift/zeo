//! Optional inspection of selected C declarations. Ordinary builds never load libclang.

use crate::syntax::CppSelection;
use clang::{
    CallingConvention, Clang, Entity, EntityKind, EvaluationResult, Index, Linkage, Type, TypeKind,
    Unsaved,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static CLANG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub struct Declaration {
    pub name: String,
    pub kind: DeclarationKind,
    pub location: crate::cpp_import::Location,
}

#[derive(Debug)]
pub enum DeclarationKind {
    Function {
        symbol: String,
        result: String,
        parameters: Vec<(String, String)>,
    },
    Constant {
        ty: String,
        value: String,
    },
    PointerSentinel {
        ty: String,
        address: u64,
    },
    ValueStruct(Vec<(String, String)>),
}

pub struct Candidate {
    pub name: String,
    pub modifier: &'static str,
    pub function: bool,
    pub detail: String,
}

impl Candidate {
    fn from_declaration(declaration: Declaration, modifier: &'static str) -> Self {
        let name = declaration.name;
        let function = matches!(declaration.kind, DeclarationKind::Function { .. });
        let detail = match declaration.kind {
            DeclarationKind::Function {
                parameters, result, ..
            } => {
                let parameters = parameters
                    .iter()
                    .map(|(name, ty)| format!("{name}: {ty}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("fn {name}({parameters}) -> {result}")
            }
            DeclarationKind::Constant { ty, value } => format!("const {name}: {ty} = {value}"),
            DeclarationKind::PointerSentinel { ty, address } => {
                format!("const {name}: {ty} = {address}")
            }
            DeclarationKind::ValueStruct(_) => format!("repr(C) struct {name}"),
        };
        Self {
            name,
            modifier,
            function,
            detail,
        }
    }
}

/// Discovers C declarations and constant macro candidates from `header`.
///
/// # Errors
/// Returns an error if `libclang` cannot be initialized or the header fails to parse.
pub fn candidates(
    header: &Path,
    arguments: &[String],
    selected_values: &[(&str, &str)],
) -> Result<Vec<Candidate>, String> {
    let _guard = CLANG_LOCK.lock().map_err(|error| error.to_string())?;
    let clang = Clang::new().map_err(|error| format!("C import requires libclang: {error}"))?;
    let index = Index::new(&clang, false, false);
    let mut args = vec![
        "-x".to_owned(),
        "c-header".to_owned(),
        "-std=c11".to_owned(),
    ];
    args.extend_from_slice(arguments);
    let unit = index
        .parser(header)
        .arguments(&args)
        .detailed_preprocessing_record(true)
        .parse()
        .map_err(|error| error.to_string())?;
    let entities = unit.get_entity().get_children();
    let definitions = macro_definitions(&entities);
    let occupied = probe_identifiers(&entities);
    let mut records = Records::default();
    for &(name, alias) in selected_values {
        if let Ok(entity) = resolve_record(&entities, name) {
            records.selected.push((entity, alias.into()));
        }
    }
    let mut record_candidates = BTreeMap::new();
    let mut found = BTreeMap::new();
    for entity in &entities {
        let entity = *entity;
        let kind = entity.get_kind();
        if kind == EntityKind::FunctionDecl
            && let Some(name) = entity.get_name()
            && let Ok(declaration) = inspect_entity(entity, &name, &records)
        {
            found.insert((name, ""), Candidate::from_declaration(declaration, ""));
        }
        if matches!(kind, EntityKind::StructDecl | EntityKind::TypedefDecl)
            && let Some(name) = entity.get_name().filter(|name| !name.is_empty())
        {
            record_candidates
                .entry(name)
                .or_insert_with(Vec::new)
                .push(entity);
        }
        if kind == EntityKind::EnumDecl {
            for member in entity.get_children() {
                if member.get_kind() == EntityKind::EnumConstantDecl
                    && let Some(name) = member.get_name()
                    && let Ok(declaration) = inspect_entity(member, &name, &records)
                {
                    found.insert((name, ""), Candidate::from_declaration(declaration, ""));
                }
            }
        }
        if kind == EntityKind::MacroDefinition
            && !entity.is_function_like_macro()
            && entity.get_location().is_some_and(|location| {
                location
                    .get_file_location()
                    .file
                    .is_some_and(|file| file.get_path() == header)
            })
            && let Some(name) = entity.get_name()
            && let Ok(declaration) =
                inspect_macro(&index, &definitions, &occupied, header, &name, &args)
        {
            found
                .entry((name, "macro"))
                .or_insert(Candidate::from_declaration(declaration, "macro"));
        }
    }
    for (name, declarations) in record_candidates {
        if let Ok(record) = resolve_record(&declarations, &name) {
            let mut records = Records::default();
            records.names.insert(name.clone());
            records.selected.push((record, name.clone()));
            if let Ok(declaration) = records.inspect_record(record, &name) {
                found.insert(
                    (name, "value"),
                    Candidate::from_declaration(declaration, "value"),
                );
            }
        }
    }
    Ok(found.into_values().collect())
}

/// Resolves a quoted C `header` path relative to `source` and configured include directories.
///
/// # Errors
/// Returns an error if no matching header file exists or path canonicalization fails.
pub fn resolve_header(
    package_root: &Path,
    source: &Path,
    header: &str,
    include_dirs: &[PathBuf],
) -> Result<PathBuf, String> {
    crate::cpp_import::resolve_header(package_root, source, header, include_dirs).map_err(|error| {
        error
            .replace("C++ header", "C header")
            .replace("cpp.include-dirs", "c.include-dirs")
    })
}

/// Inspects the selected C functions, enums, and macro constants in `header`.
///
/// # Errors
/// Returns an error if `libclang` fails to parse `header` or any selected item is unsupported.
pub fn inspect(
    header: &Path,
    selections: &[CppSelection],
    arguments: &[String],
) -> Result<Vec<Declaration>, String> {
    let _guard = CLANG_LOCK.lock().map_err(|error| error.to_string())?;
    let clang = Clang::new().map_err(|error| {
        format!("C import requires libclang: {error}. Install LLVM/Clang or set LIBCLANG_PATH")
    })?;
    let index = Index::new(&clang, false, false);
    let mut args = vec![
        "-x".to_owned(),
        "c-header".to_owned(),
        "-std=c11".to_owned(),
    ];
    args.extend_from_slice(arguments);
    let unit = index
        .parser(header)
        .arguments(&args)
        .detailed_preprocessing_record(true)
        .parse()
        .map_err(|error| format!("cannot parse C header '{}': {error}", header.display()))?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|error| {
        matches!(
            error.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!("{}: {}", header.display(), error.get_text()));
    }
    let entities = unit.get_entity().get_children();
    let has_macros = selections.iter().any(|selection| selection.macro_constant);
    let definitions = if has_macros {
        macro_definitions(&entities)
    } else {
        BTreeMap::new()
    };
    let occupied = if has_macros {
        probe_identifiers(&entities)
    } else {
        BTreeSet::new()
    };
    let mut records = Records::default();
    for selection in selections {
        let name = &selection.name.text;
        let alias = selection.alias.as_ref().map_or(name, |alias| &alias.text);
        if !records.names.insert(alias.clone()) {
            return Err(format!(
                "selection '{name}': duplicate C import name '{alias}'"
            ));
        }
        if selection.value_struct {
            let record = resolve_record(&entities, name)
                .map_err(|error| format!("selection '{name}': {error}"))?;
            records.selected.push((record, alias.clone()));
        }
    }

    let mut declarations = Vec::new();
    for selection in selections {
        let name = &selection.name.text;
        let alias = selection.alias.as_ref().map_or(name, |alias| &alias.text);
        let result = if selection.value_struct {
            records
                .selected
                .iter()
                .find(|(_, selected)| selected == alias)
                .map(|(record, _)| *record)
                .ok_or_else(|| "C value selection does not have a definition".into())
                .and_then(|record| records.inspect_record(record, alias))
        } else if selection.macro_constant {
            inspect_macro(&index, &definitions, &occupied, header, name, &args)
        } else {
            inspect_named(&entities, name, &records)
        };
        let mut declaration = result.map_err(|error| format!("selection '{name}': {error}"))?;
        declaration.name.clone_from(alias);
        declarations.push(declaration);
    }
    declarations.extend(
        records
            .implicit
            .into_iter()
            .map(|(_, declaration)| declaration),
    );
    Ok(declarations)
}

fn inspect_named(
    entities: &[Entity<'_>],
    name: &str,
    records: &Records<'_>,
) -> Result<Declaration, String> {
    let mut matches = Vec::new();
    for &entity in entities {
        if entity.get_name().as_deref() == Some(name)
            && entity.get_kind() == EntityKind::FunctionDecl
        {
            matches.push(entity);
        }
        if entity.get_kind() == EntityKind::EnumDecl {
            matches.extend(entity.get_children().into_iter().filter(|member| {
                member.get_kind() == EntityKind::EnumConstantDecl
                    && member.get_name().as_deref() == Some(name)
            }));
        }
    }
    let entity = match matches.as_slice() {
        [] => return Err("declaration not found in C header".into()),
        [entity] => *entity,
        _ => return Err("ambiguous C declarations".into()),
    };
    inspect_entity(entity, name, records)
}

fn inspect_entity(
    entity: Entity<'_>,
    name: &str,
    records: &Records<'_>,
) -> Result<Declaration, String> {
    let location = location(entity)?;
    let kind = if entity.get_kind() == EntityKind::EnumConstantDecl {
        let (signed, unsigned) = entity
            .get_enum_constant_value()
            .ok_or("enum constant has no value")?;
        let (ty, is_signed) = enum_integer(entity.get_semantic_parent())?;
        let value = if is_signed {
            signed.to_string()
        } else {
            unsigned.to_string()
        };
        DeclarationKind::Constant { ty, value }
    } else {
        if entity.get_linkage() != Some(Linkage::External) {
            return Err("C function has no external linkage; import a wrapper instead".into());
        }
        let function_type = entity.get_type().ok_or("function has no type")?;
        if function_type.is_variadic() {
            return Err("variadic C functions require a handwritten binding".into());
        }
        if function_type.get_calling_convention() != Some(CallingConvention::Cdecl) {
            return Err("non-default C calling conventions require a wrapper".into());
        }
        let result = records.signature_type(
            entity
                .get_result_type()
                .ok_or("function has no result type")?,
        )?;
        let arguments = entity.get_arguments().unwrap_or_default();
        let names = arguments.iter().map(Entity::get_name).collect::<Vec<_>>();
        let parameters = arguments
            .into_iter()
            .zip(&names)
            .enumerate()
            .map(|(index, (argument, name))| {
                let name = name
                    .as_ref()
                    .filter(|name| crate::syntax::is_identifier(name))
                    .cloned()
                    .unwrap_or_else(|| {
                        let mut fallback = format!("arg{index}");
                        while names.iter().flatten().any(|name| *name == fallback) {
                            fallback.push('_');
                        }
                        fallback
                    });
                let ty =
                    records.signature_type(argument.get_type().ok_or("parameter has no type")?)?;
                Ok((name, ty))
            })
            .collect::<Result<Vec<_>, String>>()?;
        DeclarationKind::Function {
            symbol: name.into(),
            result,
            parameters,
        }
    };
    Ok(Declaration {
        name: name.into(),
        kind,
        location,
    })
}

fn macro_definitions<'tu>(entities: &[Entity<'tu>]) -> BTreeMap<String, Vec<Entity<'tu>>> {
    let mut definitions = BTreeMap::<_, Vec<_>>::new();
    for &entity in entities {
        if entity.get_kind() == EntityKind::MacroDefinition
            && let Some(name) = entity.get_name()
        {
            definitions.entry(name).or_default().push(entity);
        }
    }
    definitions
}

fn macro_dependencies(
    definitions: &BTreeMap<String, Vec<Entity<'_>>>,
    name: &str,
) -> BTreeSet<String> {
    let mut queried = BTreeSet::new();
    let mut pending = vec![name.to_owned()];
    while let Some(name) = pending.pop() {
        if let Some(history) = definitions.get(&name)
            && queried.insert(name)
        {
            pending.extend(history.iter().flat_map(|entity| macro_parts(*entity).1));
        }
    }
    queried
}

const CONTEXT_MACROS: &[&str] = &[
    "__LINE__",
    "__FILE__",
    "__FILE_NAME__",
    "__COUNTER__",
    "__DATE__",
    "__TIME__",
    "__TIMESTAMP__",
    "__BASE_FILE__",
    "__INCLUDE_LEVEL__",
];
const EXPANSION_CONTEXT: &str = "macro depends on its expansion context";

fn probe_identifiers(entities: &[Entity<'_>]) -> BTreeSet<String> {
    fn record(entity: Entity<'_>, names: &mut BTreeSet<String>) {
        if let Some(name) = entity.get_name()
            && name.starts_with("__zeo_c_macro_probe_")
        {
            names.insert(name);
        }
        if matches!(
            entity.get_kind(),
            EntityKind::EnumDecl | EntityKind::StructDecl | EntityKind::UnionDecl
        ) {
            for child in entity.get_children() {
                record(child, names);
            }
        }
    }
    let mut names = BTreeSet::new();
    for &entity in entities {
        record(entity, &mut names);
    }
    names
}

fn inspect_macro(
    index: &Index<'_>,
    definitions: &BTreeMap<String, Vec<Entity<'_>>>,
    occupied: &BTreeSet<String>,
    header: &Path,
    name: &str,
    args: &[String],
) -> Result<Declaration, String> {
    if !definitions.contains_key(name) {
        return Err("macro not found in C header".into());
    }

    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-c-probe.c");
    let parse = |queried: &BTreeSet<String>, stem: &str, paste_overrides: &str| {
        let mut source = format!("#include \"{file_name}\"\n");
        // Clang records the active definition referenced by each #ifdef.
        for macro_name in queried {
            let _ = write!(source, "#ifdef {macro_name}\n#endif\n");
        }
        // Two-stage stringification captures the tokens that reach the
        // expression after Clang expands the selection.
        let _ = write!(
            source,
            "#define {stem}quote(...) #__VA_ARGS__\n\
             #define {stem}expand(...) {stem}quote(__VA_ARGS__)\n\
             static const int {stem}wide_keywords = !__is_identifier(L__FUNCTION__);\n\
             static const char *{stem}original = {stem}expand({name});\n\
             static const __auto_type {stem}type = ({name});\n\
             static const __UINTPTR_TYPE__ {stem}address = (__UINTPTR_TYPE__)({name});\n\
             #line 32767 \"zeo-macro-context.c\"\n"
        );
        for builtin in CONTEXT_MACROS {
            let _ = write!(
                source,
                "#undef {builtin}\n#define {builtin} {stem}context_{builtin}\n"
            );
        }
        source.push_str(paste_overrides);
        let _ = writeln!(
            source,
            "static const char *{stem}shifted =\n    {stem}expand({name});"
        );
        index
            .parser(&probe)
            .arguments(args)
            .unsaved(&[Unsaved::new(&probe, source)])
            .detailed_preprocessing_record(true)
            .parse()
            .map_err(|error| error.to_string())
    };
    let mut queried = macro_dependencies(definitions, name);
    let mut occupied = occupied.clone();
    let (unit, stem) = loop {
        let stem = (0..=occupied.len())
            .map(|id| format!("__zeo_c_macro_probe_{id}_"))
            .find(|stem| !occupied.iter().any(|name| name.starts_with(stem)))
            .expect("a finite header cannot occupy all probe names");
        let unit = parse(&queried, &stem, "")?;
        let entities = unit.get_entity().get_children();
        // Inclusion can expose declarations hidden when parsing the header as
        // the main file. Check these names and dependencies before proceeding.
        let included = entities
            .iter()
            .copied()
            .filter(|entity| {
                entity.get_location().is_some_and(|at| {
                    at.get_file_location()
                        .file
                        .is_some_and(|file| file.get_path() != probe)
                })
            })
            .collect::<Vec<_>>();
        occupied.extend(probe_identifiers(&included));
        let original_queries = queried.len();
        queried.extend(macro_dependencies(&macro_definitions(&included), name));
        if queried.len() == original_queries && !occupied.iter().any(|name| name.starts_with(&stem))
        {
            break (unit, stem);
        }
    };
    let last_query_line = 1 + 2 * queried.len();
    let entities = unit.get_entity().get_children();
    let active: BTreeMap<_, _> = entities
        .iter()
        .filter(|entity| entity.get_kind() == EntityKind::MacroExpansion)
        .filter_map(|entity| {
            let at = entity.get_location()?.get_file_location();
            if at.line as usize > last_query_line || at.file?.get_path() != probe {
                return None;
            }
            Some((entity.get_name()?, entity.get_reference()?))
        })
        .collect();
    let definition = *active
        .get(name)
        .ok_or("macro is not defined after including the C header")?;
    if definition.is_function_like_macro() {
        return Err("function-like macros cannot be imported as constants".into());
    }
    let original = macro_expansion(&entities, &stem, "original");
    if let Some(original) = &original {
        // Clang reserves the wide forms in Microsoft mode.
        let wide_keywords =
            macro_probe(&entities, &format!("{stem}wide_keywords")).is_ok_and(|probe| {
                matches!(probe.evaluate(), Some(EvaluationResult::SignedInteger(1)))
            });
        if macro_expansion(&entities, &stem, "shifted").as_ref() != Some(original)
            || contains_context_builtin(original.as_bytes(), wide_keywords)
        {
            return Err(EXPANSION_CONTEXT.into());
        }
        let overrides = paste_macro_overrides(&active, name, &stem);
        if !overrides.is_empty() {
            let altered = parse(&queried, &stem, &overrides)?;
            let altered = altered.get_entity().get_children();
            if macro_expansion(&altered, &stem, "shifted").as_ref() != Some(original) {
                return Err(EXPANSION_CONTEXT.into());
            }
        }
    }
    if let Some(error) = unit.get_diagnostics().into_iter().find(|error| {
        matches!(
            error.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "macro is not a supported constant: {}",
            error.get_text()
        ));
    }
    if original.is_none() {
        return Err("macro expansion could not be inspected".into());
    }
    let probe = macro_probe(&entities, &format!("{stem}type"))?;
    let ty = probe.get_type().ok_or("macro expression has no C type")?;
    let canonical = ty.get_canonical_type();
    let kind = if canonical.get_kind() == TypeKind::Pointer {
        let pointee = canonical
            .get_pointee_type()
            .ok_or("macro pointer has no pointee type")?;
        let ty = if matches!(
            pointee.get_kind(),
            TypeKind::FunctionPrototype | TypeKind::FunctionNoPrototype
        ) {
            callback_type(typedef_target(ty).get_pointee_type().unwrap_or(pointee))
                .ok_or("macro uses an unsupported C function pointer type")?
        } else {
            "RawPointer".into()
        };
        let Some(EvaluationResult::UnsignedInteger(address)) =
            macro_probe(&entities, &format!("{stem}address"))?.evaluate()
        else {
            return Err(
                "macro must be a numeric pointer sentinel; C object and function addresses are unsupported"
                    .into(),
            );
        };
        DeclarationKind::PointerSentinel { ty, address }
    } else {
        let value = match probe.evaluate() {
            Some(EvaluationResult::SignedInteger(value)) => value,
            Some(EvaluationResult::UnsignedInteger(value)) => value.cast_signed(),
            _ => return Err("macro is not an integer constant or numeric pointer sentinel".into()),
        };
        DeclarationKind::Constant {
            ty: "i64".into(),
            value: value.to_string(),
        }
    };
    Ok(Declaration {
        name: name.into(),
        kind,
        location: location(definition)?,
    })
}

fn macro_expansion(entities: &[Entity<'_>], stem: &str, suffix: &str) -> Option<std::ffi::CString> {
    match macro_probe(entities, &format!("{stem}{suffix}"))
        .ok()?
        .evaluate()?
    {
        EvaluationResult::String(value) => Some(value),
        _ => None,
    }
}

fn contains_context_builtin(mut tokens: &[u8], wide_keywords: bool) -> bool {
    let identifier_byte =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | 0x80..=0xff);
    while let Some((&first, rest)) = tokens.split_first() {
        if matches!(first, b'"' | b'\'') {
            tokens = rest;
            while let Some((&byte, rest)) = tokens.split_first() {
                tokens = rest;
                if byte == first {
                    break;
                }
                if byte == b'\\' && !tokens.is_empty() {
                    tokens = &tokens[1..];
                }
            }
        } else if identifier_byte(first) {
            let end = tokens
                .iter()
                .position(|&byte| !identifier_byte(byte))
                .unwrap_or(tokens.len());
            let (word, rest) = tokens.split_at(end);
            let predefined = matches!(
                word,
                b"__func__"
                    | b"__FUNCTION__"
                    | b"__PRETTY_FUNCTION__"
                    | b"__FUNCSIG__"
                    | b"__FUNCDNAME__"
            );
            let wide_predefined =
                wide_keywords && matches!(word, b"L__FUNCTION__" | b"L__FUNCSIG__");
            let location_call = matches!(
                word,
                b"__builtin_LINE"
                    | b"__builtin_COLUMN"
                    | b"__builtin_FILE"
                    | b"__builtin_FUNCTION"
                    | b"__builtin_FILE_NAME"
                    | b"__builtin_FUNCSIG"
                    | b"__builtin_source_location"
            ) && rest.trim_ascii_start().starts_with(b"(");
            if predefined || wide_predefined || location_call {
                return true;
            }
            tokens = rest;
        } else {
            tokens = rest;
        }
    }
    false
}

fn paste_macro_overrides(active: &BTreeMap<String, Entity<'_>>, name: &str, stem: &str) -> String {
    let mut overrides = String::new();
    let mut visited = BTreeSet::new();
    let mut pending = vec![name.to_owned()];
    while let Some(name) = pending.pop() {
        if let Some(&definition) = active.get(&name)
            && visited.insert(name.clone())
        {
            let (signature, replacement) = macro_parts(definition);
            if replacement
                .iter()
                .any(|token| matches!(token.as_str(), "##" | "%:%:"))
            {
                let _ = write!(
                    overrides,
                    "#undef {name}\n#define {name}{signature} {stem}paste\n"
                );
            }
            pending.extend(replacement);
        }
    }
    overrides
}

fn macro_parts(definition: Entity<'_>) -> (String, Vec<String>) {
    let Some(range) = definition.get_range() else {
        return (String::new(), Vec::new());
    };
    let tokens = range.tokenize();
    let mut tokens = tokens.iter().skip(1).map(clang::token::Token::get_spelling);
    let signature = if definition.is_function_like_macro() {
        let mut signature = tokens
            .by_ref()
            .take_while(|token| token != ")")
            .collect::<Vec<_>>()
            .join(" ");
        signature.push(')');
        signature
    } else {
        String::new()
    };
    (signature, tokens.collect())
}

fn macro_probe<'tu>(entities: &[Entity<'tu>], name: &str) -> Result<Entity<'tu>, String> {
    entities
        .iter()
        .copied()
        .rfind(|entity| {
            entity.get_kind() == EntityKind::VarDecl && entity.get_name().as_deref() == Some(name)
        })
        .ok_or_else(|| "macro expression could not be inspected".into())
}

fn struct_entity(entity: Entity<'_>) -> Option<Entity<'_>> {
    match entity.get_kind() {
        EntityKind::StructDecl | EntityKind::UnionDecl => Some(entity),
        EntityKind::TypedefDecl => entity
            .get_typedef_underlying_type()?
            .get_canonical_type()
            .get_declaration()
            .filter(|decl| {
                matches!(
                    decl.get_kind(),
                    EntityKind::StructDecl | EntityKind::UnionDecl
                )
            }),
        _ => None,
    }
}

fn record_definition(entity: Entity<'_>) -> Option<Entity<'_>> {
    let entity = struct_entity(entity)?;
    (entity.get_kind() == EntityKind::StructDecl)
        .then(|| entity.get_definition())
        .flatten()
}

fn resolve_record<'tu>(entities: &[Entity<'tu>], name: &str) -> Result<Entity<'tu>, String> {
    let mut definition = None;
    for entity in entities
        .iter()
        .copied()
        .filter(|entity| entity.get_name().as_deref() == Some(name))
    {
        let Some(record) = struct_entity(entity) else {
            continue;
        };
        if record.get_kind() == EntityKind::UnionDecl {
            return Err("C unions cannot be imported as value structs".into());
        }
        if entity.get_kind() == EntityKind::TypedefDecl
            && let Some(ty) = entity.get_type()
        {
            check_typedef_layout(ty)?;
        }
        if let Some(record) = record.get_definition()
            && definition
                .replace(record)
                .is_some_and(|previous| previous != record)
        {
            return Err("ambiguous C struct name".into());
        }
    }
    definition.ok_or_else(|| "value selection requires a complete C struct definition".into())
}

#[derive(Default)]
struct Records<'tu> {
    selected: Vec<(Entity<'tu>, String)>,
    implicit: Vec<(Entity<'tu>, Declaration)>,
    active: Vec<Entity<'tu>>,
    names: BTreeSet<String>,
}

impl<'tu> Records<'tu> {
    fn signature_type(&self, ty: Type<'tu>) -> Result<String, String> {
        let canonical = ty.get_canonical_type();
        if canonical.get_kind() != TypeKind::Record {
            return zeo_type(ty, true);
        }
        check_typedef_layout(ty)?;
        let entity = canonical
            .get_declaration()
            .ok_or("C record has no declaration")?;
        let definition = record_definition(entity)
            .ok_or("by-value C parameters and results require complete structs")?;
        self.selected
            .iter()
            .find(|(record, _)| *record == definition)
            .map(|(_, name)| name.clone())
            .ok_or_else(|| {
                let name = unqualified(&ty.get_display_name())
                    .trim_start_matches("struct ")
                    .to_owned();
                format!(
                    "C struct '{name}' needs an explicit 'value {name};' selection for use by value"
                )
            })
    }

    fn inspect_record(&mut self, entity: Entity<'tu>, name: &str) -> Result<Declaration, String> {
        if self.active.contains(&entity) {
            return Err(format!("recursive C value struct '{name}'"));
        }
        self.active.push(entity);
        let result = self.record_fields(entity);
        self.active.pop();
        let fields = result.map_err(|error| format!("C struct '{name}': {error}"))?;
        Ok(Declaration {
            name: name.into(),
            kind: DeclarationKind::ValueStruct(fields),
            location: location(entity)?,
        })
    }

    fn record_fields(&mut self, entity: Entity<'tu>) -> Result<Vec<(String, String)>, String> {
        let ty = entity.get_type().ok_or("struct has no type")?;
        let children = entity.get_children();
        let mut fields = Vec::new();
        let mut size = 0_usize;
        let mut alignment = 1;
        for field in children {
            if field.is_anonymous_record_decl() {
                return Err("anonymous fields are unsupported".into());
            }
            if matches!(
                field.get_kind(),
                EntityKind::PackedAttr | EntityKind::AlignedAttr
            ) {
                return Err(layout_error());
            }
            if field.get_kind() != EntityKind::FieldDecl {
                continue;
            }
            let name = field
                .get_name()
                .filter(|name| !name.is_empty())
                .ok_or("unnamed fields are unsupported")?;
            if !crate::syntax::is_identifier(&name) {
                return Err(format!("field '{name}' is not a Zeo identifier"));
            }
            if field.is_bit_field() {
                return Err(format!("bitfield '{name}' is unsupported"));
            }
            let field_type = field.get_type().ok_or("field has no type")?;
            let mapped = self
                .field_type(field_type)
                .map_err(|error| format!("field '{name}': {error}"))?;
            let natural = field_type.get_canonical_type();
            let field_size = natural.get_sizeof().map_err(|_| layout_error())?;
            let field_alignment = natural.get_alignof().map_err(|_| layout_error())?;
            size = size.next_multiple_of(field_alignment);
            if ty.get_offsetof(&name).ok() != size.checked_mul(8) {
                return Err(format!("field '{name}': {}", layout_error()));
            }
            size += field_size;
            alignment = alignment.max(field_alignment);
            fields.push((name, mapped));
        }
        if fields.is_empty() {
            return Err("value structs require at least one named field".into());
        }
        if ty.get_alignof().ok() != Some(alignment)
            || ty.get_sizeof().ok() != Some(size.next_multiple_of(alignment))
        {
            return Err(layout_error());
        }
        Ok(fields)
    }

    fn field_type(&mut self, ty: Type<'tu>) -> Result<String, String> {
        check_typedef_layout(ty)?;
        let canonical = ty.get_canonical_type();
        match canonical.get_kind() {
            TypeKind::ConstantArray => {
                let length = canonical
                    .get_size()
                    .filter(|length| *length != 0)
                    .ok_or("array must have positive length")?;
                let element = typedef_target(ty)
                    .get_element_type()
                    .or_else(|| canonical.get_element_type())
                    .ok_or("array has no element type")?;
                let element = self.field_type(element)?;
                Ok(format!("[{element}; {length}]"))
            }
            TypeKind::IncompleteArray => Err("flexible array members are unsupported".into()),
            TypeKind::Record => {
                let entity = canonical
                    .get_declaration()
                    .ok_or("record has no declaration")?;
                let record = record_definition(entity)
                    .ok_or("nested fields require complete C structs; unions are unsupported")?;
                if self.active.contains(&record) {
                    return Err("recursive C value structs are unsupported".into());
                }
                if let Some((_, name)) = self.selected.iter().find(|(entity, _)| *entity == record)
                {
                    return Ok(name.clone());
                }
                if let Some((_, declaration)) =
                    self.implicit.iter().find(|(entity, _)| *entity == record)
                {
                    return Ok(declaration.name.clone());
                }
                let name = ty.get_display_name();
                let name = unqualified(&name).trim_start_matches("struct ");
                if !crate::syntax::is_identifier(name) || !self.names.insert(name.into()) {
                    return Err(format!(
                        "nested C struct '{name}' needs an explicit 'value' selection with a unique name"
                    ));
                }
                let declaration = self.inspect_record(record, name)?;
                self.implicit.push((record, declaration));
                Ok(name.into())
            }
            _ => zeo_type(ty, true),
        }
    }
}

fn check_typedef_layout(ty: Type<'_>) -> Result<(), String> {
    let canonical = ty.get_canonical_type();
    if ty.get_sizeof().ok() != canonical.get_sizeof().ok()
        || ty.get_alignof().ok() != canonical.get_alignof().ok()
    {
        return Err(layout_error());
    }
    Ok(())
}

fn layout_error() -> String {
    "non-natural C layout (packed, explicitly aligned, or incompatible size, alignment, or field offset)".into()
}

fn unqualified(mut spelling: &str) -> &str {
    while let Some(rest) = spelling
        .strip_prefix("const ")
        .or_else(|| spelling.strip_prefix("volatile "))
    {
        spelling = rest;
    }
    spelling
}

fn enum_integer(declaration: Option<Entity<'_>>) -> Result<(String, bool), String> {
    let underlying = declaration
        .and_then(|decl| decl.get_enum_underlying_type())
        .ok_or("C enum has no underlying integer type")?;
    integer_type(underlying.get_canonical_type())
        .ok_or_else(|| "unsupported C enum integer type".into())
}

fn integer_type(ty: Type<'_>) -> Option<(String, bool)> {
    let signed = match ty.get_kind() {
        TypeKind::CharS
        | TypeKind::SChar
        | TypeKind::Short
        | TypeKind::Int
        | TypeKind::Long
        | TypeKind::LongLong => true,
        TypeKind::CharU
        | TypeKind::UChar
        | TypeKind::UShort
        | TypeKind::UInt
        | TypeKind::ULong
        | TypeKind::ULongLong => false,
        _ => return None,
    };
    let bits = ty.get_sizeof().ok()? * 8;
    matches!(bits, 8 | 16 | 32 | 64)
        .then(|| (format!("{}{bits}", if signed { 'i' } else { 'u' }), signed))
}

fn zeo_type(value: Type<'_>, callbacks: bool) -> Result<String, String> {
    use crate::interop::PointerSizedInteger;
    if let Some(ty) = crate::interop::pointer_sized_typedef(value, None) {
        return Ok(match ty {
            PointerSizedInteger::Signed => "isize",
            PointerSizedInteger::Unsigned => "usize",
        }
        .into());
    }
    let spelling = value.get_display_name();
    let canonical = value.get_canonical_type();
    let ty = match canonical.get_kind() {
        TypeKind::Void => "void".into(),
        TypeKind::Bool => "bool".into(),
        TypeKind::Pointer => {
            if canonical.get_pointee_type().is_some_and(|pointee| {
                matches!(
                    pointee.get_kind(),
                    TypeKind::FunctionPrototype | TypeKind::FunctionNoPrototype
                )
            }) {
                if !callbacks {
                    return Err("nested C function pointers are unsupported in callbacks".into());
                }
                if let Some(callback) = typedef_target(value)
                    .get_pointee_type()
                    .or_else(|| canonical.get_pointee_type())
                    .and_then(callback_type)
                {
                    return Ok(callback);
                }
            }
            "RawPointer".into()
        }
        TypeKind::Float => "f32".into(),
        TypeKind::Double => "f64".into(),
        TypeKind::Enum => enum_integer(canonical.get_declaration())?.0,
        _ => integer_type(canonical)
            .map(|(ty, _)| ty)
            .ok_or_else(|| format!("unsupported C type '{spelling}'; use a handwritten binding"))?,
    };
    Ok(ty)
}

fn typedef_target(mut ty: Type<'_>) -> Type<'_> {
    while let Some(target) = ty
        .get_declaration()
        .and_then(|declaration| declaration.get_typedef_underlying_type())
    {
        ty = target;
    }
    ty
}

fn callback_type(function: Type<'_>) -> Option<String> {
    let function = typedef_target(function);
    if function.get_canonical_type().get_kind() != TypeKind::FunctionPrototype
        || function.is_variadic()
        || function.get_calling_convention() != Some(CallingConvention::Cdecl)
    {
        return None;
    }
    let types = function
        .get_argument_types()?
        .into_iter()
        .chain([function.get_result_type()?])
        .map(|ty| zeo_type(ty, false))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(format!("Callback<{}>", types.join(", ")))
}

fn location(entity: Entity<'_>) -> Result<crate::cpp_import::Location, String> {
    let origin = entity
        .get_location()
        .ok_or("declaration has no source location")?
        .get_file_location();
    Ok(crate::cpp_import::Location {
        path: origin
            .file
            .ok_or("declaration has no source file")?
            .get_path(),
        line: origin.line,
        column: origin.column,
    })
}

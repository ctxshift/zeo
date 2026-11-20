use super::select::{
    function, location, scalar_constant_value, select, split_top_level, template_id, value_type,
};
use super::{CachedDeclarations, Class, Constant, Declaration, Function, ValueType};
use clang::{Accessibility, Clang, Entity, EntityKind, EvaluationResult, Index, Unsaved};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static CLANG_LOCK: Mutex<()> = Mutex::new(());
static IMPORT_CACHE_LOCK: Mutex<()> = Mutex::new(());
static CLANG_LOAD_FAILURE: OnceLock<String> = OnceLock::new();

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CachedInspection {
    pub(super) schema: u32,
    pub(super) digest: String,
    pub(super) payload: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InspectionPayload {
    pub(super) dependencies: BTreeMap<PathBuf, String>,
    pub(super) importer: PathBuf,
    pub(super) importer_digest: String,
    pub(super) declarations: Vec<Declaration>,
    #[serde(default)]
    pub(super) names: Vec<String>,
}

type Inspection = (Vec<Declaration>, Vec<String>, BTreeSet<PathBuf>, PathBuf);

/// Inspects selected, fully qualified declarations in a C++ header.
/// The caller owns include paths, macros and target arguments passed to Clang.
pub fn inspect(
    header: &Path,
    selections: &[String],
    arguments: &[String],
) -> Result<Vec<Declaration>, String> {
    inspect_dependencies(header, selections, arguments, false)
        .map(|(declarations, _, _, _)| declarations)
}

pub fn inspect_cached(
    header: &Path,
    selections: &[String],
    arguments: &[String],
    cache_root: &Path,
) -> Result<CachedDeclarations, String> {
    inspect_cached_inner(header, selections, arguments, cache_root, false)
}

pub fn inspect_inferred(
    header: &Path,
    usages: &[String],
    arguments: &[String],
) -> Result<CachedDeclarations, String> {
    let (declarations, names, _, _) = inspect_dependencies(header, usages, arguments, true)?;
    Ok(CachedDeclarations {
        declarations,
        names,
        identity: String::new(),
    })
}

pub fn inspect_inferred_cached(
    header: &Path,
    usages: &[String],
    arguments: &[String],
    cache_root: &Path,
) -> Result<CachedDeclarations, String> {
    inspect_cached_inner(header, usages, arguments, cache_root, true)
}

fn inspect_cached_inner(
    header: &Path,
    selections: &[String],
    arguments: &[String],
    cache_root: &Path,
    inferred: bool,
) -> Result<CachedDeclarations, String> {
    let _guard = IMPORT_CACHE_LOCK
        .lock()
        .map_err(|error| error.to_string())?;
    let key = crate::fingerprint::bytes(
        &serde_json::to_vec(&(
            header,
            selections,
            arguments,
            inferred,
            std::env::var_os("LIBCLANG_PATH").map(|path| path.to_string_lossy().into_owned()),
        ))
        .map_err(|error| error.to_string())?,
    );
    let path = cache_root.join(format!("{key}.json"));
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(cached) = serde_json::from_slice::<CachedInspection>(&bytes)
        && cached.schema == 5
        && crate::fingerprint::bytes(cached.payload.as_bytes()) == cached.digest
        && let Ok(payload) = serde_json::from_str::<InspectionPayload>(&cached.payload)
        && crate::fingerprint::file(&payload.importer).ok().as_deref()
            == Some(payload.importer_digest.as_str())
        && payload
            .dependencies
            .iter()
            .all(|(path, digest)| crate::fingerprint::file(path).ok().as_deref() == Some(digest))
    {
        crate::metrics::count("cpp_import_cache_hits", 1);
        return Ok(CachedDeclarations {
            declarations: payload.declarations,
            names: payload.names,
            identity: cached.digest,
        });
    }
    crate::metrics::count("cpp_import_cache_misses", 1);
    let (declarations, names, dependencies, importer) =
        inspect_dependencies(header, selections, arguments, inferred)?;
    let dependencies = dependencies
        .into_iter()
        .map(|path| crate::fingerprint::file(&path).map(|digest| (path, digest)))
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let payload = serde_json::to_string(&InspectionPayload {
        dependencies,
        importer_digest: crate::fingerprint::file(&importer)?,
        importer,
        declarations: declarations.clone(),
        names: names.clone(),
    })
    .map_err(|error| error.to_string())?;
    let saved = CachedInspection {
        schema: 5,
        digest: crate::fingerprint::bytes(payload.as_bytes()),
        payload,
    };
    crate::cache::publish(
        &path,
        &serde_json::to_vec(&saved).map_err(|error| error.to_string())?,
    )?;
    Ok(CachedDeclarations {
        declarations,
        names,
        identity: saved.digest,
    })
}

fn inspect_dependencies(
    header: &Path,
    selections: &[String],
    arguments: &[String],
    inferred: bool,
) -> Result<Inspection, String> {
    let _guard = CLANG_LOCK.lock().map_err(|error| error.to_string())?;
    if let Some(error) = CLANG_LOAD_FAILURE.get() {
        return Err(error.clone());
    }
    let clang = Clang::new().map_err(|error| {
        let setting = std::env::var_os("LIBCLANG_PATH").map(|value| {
            let path = Path::new(&value);
            format!(
                " LIBCLANG_PATH='{}' {}. Unset it to use libclang discovery, or set it to an installed libclang file or its directory.",
                path.display(),
                if path.exists() { "could not be loaded" } else { "does not exist" }
            )
        });
        let message = format!(
            "C++ import requires libclang: {error}.{setting} Install LLVM/Clang or set LIBCLANG_PATH to its library directory",
            setting = setting.as_deref().unwrap_or("")
        );
        let _ = CLANG_LOAD_FAILURE.set(message.clone());
        message
    })?;
    let importer = clang_sys::get_library()
        .ok_or("libclang has no loaded library")?
        .path()
        .to_owned();
    let index = Index::new(&clang, false, false);
    let mut parser = index.parser(header);
    let mut args = vec![
        "-x".to_owned(),
        "c++-header".to_owned(),
        "-std=c++17".to_owned(),
    ];
    args.extend_from_slice(arguments);
    let unit = parser
        .arguments(&args)
        .detailed_preprocessing_record(true)
        .parse()
        .map_err(|error| format!("cannot parse C++ header '{}': {error}", header.display()))?;
    let errors = unit
        .get_diagnostics()
        .into_iter()
        .filter(|diagnostic| {
            matches!(
                diagnostic.get_severity(),
                clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
            )
        })
        .map(|diagnostic| {
            let location = diagnostic.get_location().get_file_location();
            format!(
                "{}:{}:{}: {}",
                location
                    .file
                    .map_or_else(|| header.to_owned(), |file| file.get_path())
                    .display(),
                location.line,
                location.column,
                diagnostic.get_text()
            )
        })
        .collect::<Vec<_>>();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let mut dependencies = BTreeSet::from([header.to_owned()]);
    let mut pending = vec![unit.get_entity()];
    while let Some(entity) = pending.pop() {
        if entity.get_kind() == EntityKind::InclusionDirective
            && let Some(file) = entity.get_file()
        {
            dependencies.insert(file.get_path());
        }
        pending.extend(entity.get_children());
    }
    let names = if inferred {
        let mut resolved = BTreeSet::new();
        for usage in selections {
            let candidate = usage
                .strip_suffix("_new")
                .or_else(|| usage.strip_suffix("_release"))
                .unwrap_or(usage);
            if let Some(name) = infer_selection(unit.get_entity(), candidate)? {
                resolved.insert(name);
            } else if macro_constant(unit.get_entity(), &index, &args, header, candidate).is_ok() {
                resolved.insert(format!("macro {candidate}"));
            }
        }
        resolved.into_iter().collect::<Vec<_>>()
    } else {
        selections.to_vec()
    };
    let declarations = names
        .iter()
        .map(|selection| {
            let resolve = || {
                if let Some(name) = selection.strip_prefix("macro ") {
                    return macro_constant(unit.get_entity(), &index, &args, header, name)
                        .map(Declaration::Constant);
                }
                let found = select(unit.get_entity(), selection);
                if matches!(found, Ok(Declaration::Constant(_))) {
                    validate_constant(&index, &args, header, selection)?;
                }
                if found.is_ok() || !selection.contains('<') {
                    return found;
                }
                if let Some(template) = primary_class_template(unit.get_entity(), selection)? {
                    return implicit_class(&index, &args, header, selection, template)
                        .map(Declaration::Class);
                }
                let Some(file_name) = header.file_name().and_then(|name| name.to_str()) else {
                    return found;
                };
                if file_name.contains('"') {
                    return found;
                }
                let probe = header.with_extension("zeo-cpp-probe.cpp");
                let contents =
                    format!("#include \"{file_name}\"\nauto zeo_cpp_probe = &{selection};\n");
                let unsaved = [Unsaved::new(&probe, contents)];
                let mut parser = index.parser(&probe);
                if let Ok(instantiated) = parser.arguments(&args).unsaved(&unsaved).parse()
                    && !instantiated.get_diagnostics().iter().any(|diagnostic| {
                        matches!(
                            diagnostic.get_severity(),
                            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
                        )
                    })
                    && let Some(reference) = probe_reference(instantiated.get_entity())
                {
                    return function(reference, selection)
                        .map(|function| Declaration::Functions(vec![function]));
                }
                found
            };
            resolve().map_err(|error| format!("selection '{selection}': {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((declarations, names, dependencies, importer))
}

fn infer_selection(root: Entity<'_>, name: &str) -> Result<Option<String>, String> {
    let mut pending = vec![(root, String::new())];
    let mut names = BTreeSet::new();
    while let Some((parent, prefix)) = pending.pop() {
        for child in parent.get_children() {
            let Some(child_name) = child.get_name() else {
                continue;
            };
            if child.get_kind() == EntityKind::Namespace {
                pending.push((child, format!("{prefix}{child_name}::")));
            } else if child_name == name
                && matches!(
                    child.get_kind(),
                    EntityKind::ClassDecl
                        | EntityKind::StructDecl
                        | EntityKind::FunctionDecl
                        | EntityKind::VarDecl
                        | EntityKind::EnumConstantDecl
                )
            {
                names.insert(format!("{prefix}{name}"));
            }
        }
    }
    if names.len() > 1 {
        return Err(format!(
            "C++ name '{name}' is ambiguous; use an explicit selection block"
        ));
    }
    Ok(names.into_iter().next())
}

fn probe_reference(root: Entity<'_>) -> Option<Entity<'_>> {
    let mut pending = root
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))?
        .get_children();
    while let Some(entity) = pending.pop() {
        if entity.get_kind() == EntityKind::DeclRefExpr
            && let Some(reference) = entity.get_reference()
            && reference.get_kind() == EntityKind::FunctionDecl
        {
            return Some(reference);
        }
        pending.extend(entity.get_children());
    }
    None
}

fn validate_constant(
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    selection: &str,
) -> Result<(), String> {
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-constant-probe.cpp");
    let contents =
        format!("#include \"{file_name}\"\nconstexpr auto zeo_cpp_probe = {selection};\n");
    let unsaved = [Unsaved::new(&probe, contents)];
    let unit = index
        .parser(&probe)
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ constant '{selection}' is not a usable compile-time value: {}",
            error.get_text()
        ));
    }
    Ok(())
}

fn macro_constant(
    root: Entity<'_>,
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    name: &str,
) -> Result<Constant, String> {
    if name.is_empty()
        || !name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        || !name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
    {
        return Err(format!("C++ macro '{name}' must be a single identifier"));
    }
    let definition = root
        .get_children()
        .into_iter()
        .filter(|entity| {
            entity.get_kind() == EntityKind::MacroDefinition
                && entity.get_name().as_deref() == Some(name)
        })
        .next_back()
        .ok_or_else(|| format!("C++ macro '{name}' was not found"))?;
    if definition.is_function_like_macro() {
        return Err(format!(
            "C++ macro '{name}' is function-like; select an object-like constant"
        ));
    }
    if context_dependent_macro(root, definition, &mut BTreeSet::new()) {
        return Err(format!(
            "C++ macro '{name}' depends on the expansion context"
        ));
    }
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-macro-probe.cpp");
    let contents = format!(
        "#include \"{file_name}\"\nconstexpr auto zeo_cpp_probe = {name};\nconstexpr auto zeo_cpp_probe_size = sizeof({name});\n"
    );
    let unsaved = [Unsaved::new(&probe, contents)];
    let unit = index
        .parser(&probe)
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ macro '{name}' is not a supported compile-time value: {}",
            error.get_text()
        ));
    }
    let probe = unit
        .get_entity()
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))
        .ok_or_else(|| format!("C++ macro '{name}' could not be evaluated"))?;
    let evaluated = probe
        .evaluate()
        .or_else(|| {
            probe
                .get_children()
                .into_iter()
                .find_map(|child| child.evaluate())
        })
        .ok_or_else(|| format!("C++ macro '{name}' could not be evaluated"))?;
    let (ty, value) = match evaluated {
        EvaluationResult::String(text) => {
            std::str::from_utf8(text.as_bytes())
                .map_err(|_| format!("C++ macro '{name}' string is not UTF-8"))?;
            let size = unit
                .get_entity()
                .get_children()
                .into_iter()
                .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe_size"))
                .and_then(|entity| entity.evaluate())
                .ok_or_else(|| format!("C++ macro '{name}' string size could not be evaluated"))?;
            let size = match size {
                EvaluationResult::SignedInteger(value) => u64::try_from(value)
                    .map_err(|_| format!("C++ macro '{name}' string size is unsupported"))?,
                EvaluationResult::UnsignedInteger(value) => value,
                _ => return Err(format!("C++ macro '{name}' string size is unsupported")),
            };
            if size != text.as_bytes().len() as u64 + 1 {
                return Err(format!(
                    "C++ macro '{name}' string contains an embedded NUL or is not a UTF-8 literal"
                ));
            }
            let mut literal = String::from("\"");
            for byte in text.as_bytes() {
                match byte {
                    b' '..=b'~' if *byte != b'\\' && *byte != b'"' => {
                        literal.push(char::from(*byte));
                    }
                    _ => {
                        let _ = write!(literal, "\\x{byte:02X}");
                    }
                }
            }
            literal.push('"');
            (ValueType::Text, literal)
        }
        evaluated => {
            let ty = value_type(
                probe
                    .get_type()
                    .ok_or_else(|| format!("C++ macro '{name}' has no type"))?,
            )?;
            let value = scalar_constant_value(evaluated, &ty, name)?;
            (ty, value)
        }
    };
    Ok(Constant {
        ty,
        value,
        location: location(definition)?,
    })
}

fn context_dependent_macro(
    root: Entity<'_>,
    definition: Entity<'_>,
    seen: &mut BTreeSet<String>,
) -> bool {
    let Some(range) = definition.get_range() else {
        return true;
    };
    for token in range.tokenize() {
        let spelling = token.get_spelling();
        if matches!(
            spelling.as_str(),
            "__LINE__"
                | "__FILE__"
                | "__COUNTER__"
                | "__DATE__"
                | "__TIME__"
                | "__TIMESTAMP__"
                | "__BASE_FILE__"
                | "__INCLUDE_LEVEL__"
                | "##"
        ) {
            return true;
        }
        if seen.insert(spelling.clone())
            && let Some(nested) = root
                .get_children()
                .into_iter()
                .filter(|entity| {
                    entity.get_kind() == EntityKind::MacroDefinition
                        && entity.get_name().as_deref() == Some(spelling.as_str())
                })
                .next_back()
            && nested != definition
            && context_dependent_macro(root, nested, seen)
        {
            return true;
        }
    }
    false
}

fn primary_class_template<'tu>(
    root: Entity<'tu>,
    selection: &str,
) -> Result<Option<Entity<'tu>>, String> {
    let segments = split_top_level(selection, "::")?;
    let Some((last, namespaces)) = segments.split_last() else {
        return Ok(None);
    };
    let (name, args) = template_id(last)?;
    if args.is_none() {
        return Ok(None);
    }
    let mut parent = root;
    for namespace in namespaces {
        let Some(found) = parent.get_children().into_iter().find(|child| {
            child.get_kind() == EntityKind::Namespace
                && child.get_name().as_deref() == Some(*namespace)
        }) else {
            return Ok(None);
        };
        parent = found;
    }
    Ok(parent.get_children().into_iter().find(|child| {
        child.get_kind() == EntityKind::ClassTemplate && child.get_name().as_deref() == Some(name)
    }))
}

fn implicit_class(
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    selection: &str,
    template: Entity<'_>,
) -> Result<Class, String> {
    let segments = split_top_level(selection, "::")?;
    let (_, concrete) = template_id(segments.last().unwrap())?;
    let concrete = concrete.unwrap();
    let parameters = template
        .get_children()
        .into_iter()
        .filter(|child| child.get_kind() == EntityKind::TemplateTypeParameter)
        .filter_map(|child| child.get_name())
        .collect::<Vec<_>>();
    if concrete.len() != parameters.len() {
        return Err(format!(
            "C++ class '{selection}' has unsupported template arguments"
        ));
    }
    let replacements = parameters.iter().zip(&concrete).collect::<BTreeMap<_, _>>();
    let mut constructors = Vec::new();
    let mut methods = Vec::new();
    let mut destructor = false;
    for member in template.get_children() {
        if member.get_accessibility() != Some(Accessibility::Public) {
            continue;
        }
        match member.get_kind() {
            EntityKind::Constructor => {
                let types = member
                    .get_arguments()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|arg| {
                        let name = arg
                            .get_type()
                            .ok_or("unknown C++ constructor parameter type")?
                            .get_display_name();
                        Ok(replacements
                            .get(&name)
                            .map_or(name.as_str(), |value| **value)
                            .to_owned())
                    })
                    .collect::<Result<Vec<String>, String>>()?;
                let declarations = types
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| format!("{ty} arg{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let arguments = (0..types.len())
                    .map(|i| format!("arg{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let body = format!(
                    "{selection} zeo_cpp_probe({declarations}) {{ return {selection}({arguments}); }}"
                );
                constructors.push(probe_class_member(
                    index,
                    args,
                    header,
                    selection,
                    &body,
                    EntityKind::Constructor,
                )?);
            }
            EntityKind::Method if !member.is_virtual_method() => {
                let name = member.get_name().ok_or("unnamed C++ method")?;
                let body = format!("auto zeo_cpp_probe = &{selection}::{name};");
                methods.push(probe_class_member(
                    index,
                    args,
                    header,
                    &format!("{selection}::{name}"),
                    &body,
                    EntityKind::Method,
                )?);
            }
            EntityKind::Destructor => destructor = true,
            _ => {}
        }
    }
    Ok(Class {
        name: selection.into(),
        constructors,
        methods,
        destructor,
        location: location(template)?,
    })
}

fn probe_class_member(
    index: &Index<'_>,
    args: &[String],
    header: &Path,
    name: &str,
    body: &str,
    kind: EntityKind,
) -> Result<Function, String> {
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("C++ header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("C++ header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-cpp-class-probe.cpp");
    let contents = format!("#include \"{file_name}\"\n{body}\n");
    let unsaved = [Unsaved::new(&probe, contents)];
    let mut parser = index.parser(&probe);
    let unit = parser
        .arguments(args)
        .unsaved(&unsaved)
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|diagnostic| {
        matches!(
            diagnostic.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "C++ class member '{name}' is unsupported or ambiguous: {}",
            error.get_text()
        ));
    }
    let Some(entity) = unit
        .get_entity()
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_cpp_probe"))
    else {
        return Err(format!("C++ class member '{name}' probe failed"));
    };
    let mut pending = entity.get_children();
    while let Some(child) = pending.pop() {
        if let Some(reference) = child.get_reference()
            && reference.get_kind() == kind
        {
            return function(reference, name);
        }
        pending.extend(child.get_children());
    }
    Err(format!("C++ class member '{name}' could not be resolved"))
}

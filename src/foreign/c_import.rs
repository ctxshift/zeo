//! Optional inspection of selected C declarations. Ordinary builds never load libclang.

use clang::{Clang, Entity, EntityKind, EvaluationResult, Index, Linkage, Type, TypeKind, Unsaved};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static CLANG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub struct Declaration {
    pub name: String,
    pub zeo_type: String,
    pub parameters: Option<Vec<(String, String)>>,
    pub location: crate::cpp_import::Location,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub name: String,
    pub macro_constant: bool,
    pub function: bool,
    pub detail: String,
}

impl Candidate {
    fn from_declaration(declaration: Declaration, macro_constant: bool) -> Self {
        let function = declaration.parameters.is_some();
        let detail = if let Some(parameters) = &declaration.parameters {
            let parameters = parameters
                .iter()
                .map(|(name, ty)| format!("{name}: {ty}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "fn {}({parameters}) -> {}",
                declaration.name, declaration.zeo_type
            )
        } else {
            format!("const {}: {}", declaration.name, declaration.zeo_type)
        };
        Self {
            name: declaration.name,
            macro_constant,
            function,
            detail,
        }
    }
}

/// Discovers C declarations and integer macro candidates from `header`.
///
/// # Errors
/// Returns an error if `libclang` cannot be initialized or the header fails to parse.
pub fn candidates(header: &Path, arguments: &[String]) -> Result<Vec<Candidate>, String> {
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
    let mut found = std::collections::BTreeMap::new();
    for entity in unit.get_entity().get_children() {
        let kind = entity.get_kind();
        if kind == EntityKind::FunctionDecl
            && let Some(name) = entity.get_name()
            && let Ok(declaration) = inspect_entity(entity, &name)
        {
            found.insert(name, Candidate::from_declaration(declaration, false));
        }
        if kind == EntityKind::EnumDecl {
            for member in entity.get_children() {
                if member.get_kind() == EntityKind::EnumConstantDecl
                    && member
                        .get_enum_constant_value()
                        .is_some_and(|(value, _)| i32::try_from(value).is_ok())
                    && let Some(name) = member.get_name()
                    && let Ok(declaration) = inspect_entity(member, &name)
                {
                    found.insert(name, Candidate::from_declaration(declaration, false));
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
            && let Ok(declaration) = inspect_macro(&index, unit.get_entity(), header, &name, &args)
        {
            found
                .entry(name)
                .or_insert(Candidate::from_declaration(declaration, true));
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
    selections: &[(String, bool)],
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
    selections
        .iter()
        .map(|(name, macro_constant)| {
            let result = if *macro_constant {
                inspect_macro(&index, unit.get_entity(), header, name, &args)
            } else {
                inspect_named(unit.get_entity(), name)
            };
            result.map_err(|error| format!("selection '{name}': {error}"))
        })
        .collect()
}

fn inspect_named(root: Entity<'_>, name: &str) -> Result<Declaration, String> {
    let mut matches = Vec::new();
    for entity in root.get_children() {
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
    inspect_entity(entity, name)
}

fn inspect_entity(entity: Entity<'_>, name: &str) -> Result<Declaration, String> {
    let location = location(entity)?;
    if entity.get_kind() == EntityKind::EnumConstantDecl {
        let (signed, _) = entity
            .get_enum_constant_value()
            .ok_or("enum constant has no value")?;
        return Ok(Declaration {
            name: name.into(),
            zeo_type: format!("i32 = {signed}"),
            parameters: None,
            location,
        });
    }
    if entity.get_linkage() != Some(Linkage::External) {
        return Err("C function has no external linkage; import a wrapper instead".into());
    }
    let function_type = entity.get_type().ok_or("function has no type")?;
    if function_type.is_variadic() {
        return Err("variadic C functions require a handwritten binding".into());
    }
    let result = zeo_type(
        entity
            .get_result_type()
            .ok_or("function has no result type")?,
    )?;
    let parameters = entity
        .get_arguments()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, argument)| {
            let name = argument
                .get_name()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("arg{index}"));
            let ty = zeo_type(argument.get_type().ok_or("parameter has no type")?)?;
            Ok((name, ty))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Declaration {
        name: name.into(),
        zeo_type: result,
        parameters: Some(parameters),
        location,
    })
}

fn inspect_macro(
    index: &Index<'_>,
    root: Entity<'_>,
    header: &Path,
    name: &str,
    args: &[String],
) -> Result<Declaration, String> {
    let definition = root
        .get_children()
        .into_iter()
        .filter(|entity| {
            entity.get_kind() == EntityKind::MacroDefinition
                && entity.get_name().as_deref() == Some(name)
        })
        .next_back()
        .ok_or("macro not found in C header")?;
    if definition.is_function_like_macro() {
        return Err("function-like macros cannot be imported as constants".into());
    }
    if definition.get_range().is_some_and(|range| {
        range.tokenize().iter().any(|token| {
            matches!(
                token.get_spelling().as_str(),
                "__LINE__"
                    | "__FILE__"
                    | "__COUNTER__"
                    | "__DATE__"
                    | "__TIME__"
                    | "__TIMESTAMP__"
                    | "__BASE_FILE__"
                    | "__INCLUDE_LEVEL__"
                    | "##"
            )
        })
    }) {
        return Err("macro depends on its expansion context".into());
    }
    let file_name = header
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("header name must be UTF-8")?;
    if file_name.contains('"') {
        return Err("header name contains a quote".into());
    }
    let probe = header.with_extension("zeo-c-probe.c");
    let source =
        format!("#include \"{file_name}\"\nstatic const long long zeo_c_probe = ({name});\n");
    let unit = index
        .parser(&probe)
        .arguments(args)
        .unsaved(&[Unsaved::new(&probe, source)])
        .parse()
        .map_err(|error| error.to_string())?;
    if let Some(error) = unit.get_diagnostics().into_iter().find(|error| {
        matches!(
            error.get_severity(),
            clang::diagnostic::Severity::Error | clang::diagnostic::Severity::Fatal
        )
    }) {
        return Err(format!(
            "macro is not a supported integer constant: {}",
            error.get_text()
        ));
    }
    let value = unit
        .get_entity()
        .get_children()
        .into_iter()
        .find(|entity| entity.get_name().as_deref() == Some("zeo_c_probe"))
        .and_then(|entity| {
            entity.evaluate().or_else(|| {
                entity
                    .get_children()
                    .into_iter()
                    .find_map(|child| child.evaluate())
            })
        })
        .ok_or("macro could not be evaluated as an integer constant")?;
    let value = match value {
        EvaluationResult::SignedInteger(value) => value.to_string(),
        EvaluationResult::UnsignedInteger(value) => value.to_string(),
        _ => return Err("macro is not an integer constant".into()),
    };
    Ok(Declaration {
        name: name.into(),
        zeo_type: format!("i64 = {value}"),
        parameters: None,
        location: location(definition)?,
    })
}

fn zeo_type(value: Type<'_>) -> Result<String, String> {
    let spelling = value.get_display_name();
    if spelling == "size_t" {
        return Ok("usize".into());
    }
    if spelling == "ptrdiff_t" {
        return Ok("isize".into());
    }
    let canonical = value.get_canonical_type();
    let kind = canonical.get_kind();
    let bits = canonical
        .get_sizeof()
        .ok()
        .and_then(|size| u8::try_from(size * 8).ok());
    let ty = match kind {
        TypeKind::Void => "void".into(),
        TypeKind::Bool => "bool".into(),
        TypeKind::Pointer => "RawPointer".into(),
        TypeKind::Float => "f32".into(),
        TypeKind::Double => "f64".into(),
        TypeKind::CharS
        | TypeKind::SChar
        | TypeKind::Short
        | TypeKind::Int
        | TypeKind::Long
        | TypeKind::LongLong => {
            format!("i{}", bits.ok_or("unknown C integer width")?)
        }
        TypeKind::CharU
        | TypeKind::UChar
        | TypeKind::UShort
        | TypeKind::UInt
        | TypeKind::ULong
        | TypeKind::ULongLong => format!("u{}", bits.ok_or("unknown C integer width")?),
        _ => {
            return Err(format!(
                "unsupported C type '{spelling}'; use a handwritten binding"
            ));
        }
    };
    Ok(ty)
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

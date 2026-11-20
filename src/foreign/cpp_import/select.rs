use super::{Class, Constant, Declaration, Field, Function, Location, ValueType};
use clang::{
    Accessibility, Entity, EntityKind, EvaluationResult, ExceptionSpecification, TemplateArgument,
    Type, TypeKind,
};

pub(super) fn select(root: Entity<'_>, selection: &str) -> Result<Declaration, String> {
    let mut parents = vec![root];
    let segments = split_top_level(selection, "::")?;
    for (index, segment) in segments.iter().enumerate() {
        let (base, arguments) = template_id(segment)?;
        let matches = parents
            .into_iter()
            .flat_map(|parent| parent.get_children())
            .filter(|child| child.get_name().as_deref() == Some(base))
            .flat_map(|child| {
                if let Some(arguments) = &arguments {
                    std::iter::once(child)
                        .chain(child.get_children())
                        .filter(|entity| template_matches(*entity, arguments))
                        .collect::<Vec<_>>()
                } else {
                    vec![child]
                }
            })
            .collect::<Vec<_>>();
        if index + 1 == segments.len() {
            return selected(matches, selection);
        }
        parents = matches
            .into_iter()
            .filter(|entity| {
                matches!(
                    entity.get_kind(),
                    EntityKind::Namespace
                        | EntityKind::ClassDecl
                        | EntityKind::StructDecl
                        | EntityKind::EnumDecl
                )
            })
            .collect();
    }
    Err("C++ selection must not be empty".into())
}

pub(super) fn split_top_level<'a>(text: &'a str, separator: &str) -> Result<Vec<&'a str>, String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    let mut index = 0;
    while index < text.len() {
        match text.as_bytes()[index] {
            b'<' => depth += 1,
            b'>' if depth == 0 => return Err(format!("unbalanced C++ template name '{text}'")),
            b'>' => depth -= 1,
            _ => {}
        }
        if depth == 0 && text.as_bytes()[index..].starts_with(separator.as_bytes()) {
            parts.push(&text[start..index]);
            index += separator.len();
            start = index;
            continue;
        }
        index += 1;
    }
    if depth != 0 {
        return Err(format!("unbalanced C++ template name '{text}'"));
    }
    parts.push(&text[start..]);
    if parts.iter().any(|part| part.is_empty()) {
        return Err(format!("invalid C++ qualified name '{text}'"));
    }
    Ok(parts)
}

pub(super) fn template_id(segment: &str) -> Result<(&str, Option<Vec<&str>>), String> {
    let Some(start) = segment.find('<') else {
        return Ok((segment, None));
    };
    if !segment.ends_with('>') || start == 0 {
        return Err(format!(
            "invalid concrete C++ template selection '{segment}'"
        ));
    }
    let arguments = split_top_level(&segment[start + 1..segment.len() - 1], ",")?
        .into_iter()
        .map(str::trim)
        .collect::<Vec<_>>();
    if arguments.iter().any(|argument| argument.is_empty()) {
        return Err(format!(
            "invalid concrete C++ template selection '{segment}'"
        ));
    }
    Ok((&segment[..start], Some(arguments)))
}

fn template_matches(entity: Entity<'_>, expected: &[&str]) -> bool {
    let Some(actual) = entity.get_template_arguments() else {
        let display = entity.get_display_name().unwrap_or_default();
        let name = entity.get_name().unwrap_or_default();
        return display.replace(' ', "")
            == format!("{}<{}>", name, expected.join(",")).replace(' ', "");
    };
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            let name = match actual {
                TemplateArgument::Type(ty) => ty.get_display_name(),
                TemplateArgument::Integral(signed, _) => signed.to_string(),
                _ => return false,
            };
            name.replace(' ', "") == expected.replace(' ', "")
        })
}

fn selected(matches: Vec<Entity<'_>>, name: &str) -> Result<Declaration, String> {
    let kinds = matches
        .iter()
        .map(clang::Entity::get_kind)
        .collect::<Vec<_>>();
    if kinds.iter().any(|kind| {
        !matches!(
            kind,
            EntityKind::ClassDecl
                | EntityKind::StructDecl
                | EntityKind::FunctionDecl
                | EntityKind::EnumConstantDecl
                | EntityKind::VarDecl
                | EntityKind::FieldDecl
        )
    }) || (kinds.contains(&EntityKind::FunctionDecl)
        && kinds.iter().any(|kind| *kind != EntityKind::FunctionDecl))
    {
        return Err(format!(
            "C++ declaration '{name}' is ambiguous or unsupported"
        ));
    }
    let classes = matches
        .iter()
        .filter(|entity| {
            matches!(
                entity.get_kind(),
                EntityKind::ClassDecl | EntityKind::StructDecl
            ) && entity.is_definition()
        })
        .collect::<Vec<_>>();
    if classes.len() == 1
        && matches.iter().all(|entity| {
            matches!(
                entity.get_kind(),
                EntityKind::ClassDecl | EntityKind::StructDecl
            )
        })
    {
        return class(*classes[0], name).map(Declaration::Class);
    }
    if classes.len() > 1 {
        return Err(format!("C++ declaration '{name}' is ambiguous"));
    }
    if matches.len() == 1
        && matches!(
            matches[0].get_kind(),
            EntityKind::EnumConstantDecl | EntityKind::VarDecl
        )
    {
        return constant(matches[0], name).map(Declaration::Constant);
    }
    if matches.len() == 1 && matches[0].get_kind() == EntityKind::FieldDecl {
        return field(matches[0], name).map(Declaration::Field);
    }
    let mut seen = std::collections::BTreeSet::new();
    let functions = matches
        .into_iter()
        .filter(|entity| entity.get_kind() == EntityKind::FunctionDecl)
        .filter(|entity| entity.get_usr().is_none_or(|usr| seen.insert(usr)))
        .collect::<Vec<_>>();
    if !functions.is_empty() {
        return functions
            .into_iter()
            .map(|entity| function(entity, name))
            .collect::<Result<Vec<_>, _>>()
            .map(Declaration::Functions);
    }
    Err(format!(
        "C++ declaration '{name}' was not found or is unsupported"
    ))
}

fn field(entity: Entity<'_>, name: &str) -> Result<Field, String> {
    if entity.get_accessibility() != Some(Accessibility::Public) {
        return Err(format!("C++ field '{name}' is not public"));
    }
    if entity.get_bit_field_width().is_some() {
        return Err(format!(
            "C++ field '{name}' is a bitfield; only scalar fields are supported"
        ));
    }
    let parent = entity
        .get_semantic_parent()
        .ok_or_else(|| format!("C++ field '{name}' has no class"))?;
    let ty = entity
        .get_type()
        .ok_or_else(|| format!("C++ field '{name}' has no type"))?;
    let readonly = ty.is_const_qualified();
    let value_ty = value_type(ty).map_err(|error| format!("C++ field '{name}': {error}"))?;
    if value_ty == ValueType::Void {
        return Err(format!("C++ field '{name}' cannot be void"));
    }
    Ok(Field {
        class: name.rsplit_once("::").map_or_else(
            || parent.get_name().unwrap_or_default(),
            |(class, _)| class.to_owned(),
        ),
        name: entity.get_name().unwrap_or_default(),
        ty: value_ty,
        readonly,
        location: location(entity)?,
    })
}

fn constant(entity: Entity<'_>, name: &str) -> Result<Constant, String> {
    if matches!(
        entity.get_accessibility(),
        Some(Accessibility::Private | Accessibility::Protected)
    ) {
        return Err(format!("C++ constant '{name}' is not public"));
    }
    let ty = if entity.get_kind() == EntityKind::EnumConstantDecl {
        entity
            .get_semantic_parent()
            .and_then(|parent| parent.get_enum_underlying_type())
    } else {
        entity.get_type()
    }
    .ok_or_else(|| format!("C++ constant '{name}' has no supported type"))?;
    let ty = value_type(ty)?;
    if ty == ValueType::Void {
        return Err(format!("C++ constant '{name}' cannot be void"));
    }
    let evaluated = if entity.get_kind() == EntityKind::EnumConstantDecl {
        let (signed, unsigned) = entity
            .get_enum_constant_value()
            .ok_or_else(|| format!("C++ enum constant '{name}' has no value"))?;
        if matches!(ty, ValueType::Unsigned(_)) {
            EvaluationResult::UnsignedInteger(unsigned)
        } else {
            EvaluationResult::SignedInteger(signed)
        }
    } else {
        entity
            .evaluate()
            .ok_or_else(|| format!("C++ constant '{name}' could not be evaluated"))?
    };
    let value = scalar_constant_value(evaluated, &ty, name)?;
    Ok(Constant {
        ty,
        value,
        location: location(entity)?,
    })
}

pub(super) fn scalar_constant_value(
    evaluated: EvaluationResult,
    ty: &ValueType,
    name: &str,
) -> Result<String, String> {
    let value = match (evaluated, ty) {
        (EvaluationResult::SignedInteger(value), ValueType::Bool) => (value != 0).to_string(),
        (EvaluationResult::UnsignedInteger(value), ValueType::Bool) => (value != 0).to_string(),
        (EvaluationResult::SignedInteger(value), ValueType::Signed(_)) => value.to_string(),
        (EvaluationResult::UnsignedInteger(value), ValueType::Unsigned(_)) => value.to_string(),
        (EvaluationResult::SignedInteger(value), ValueType::Unsigned(_)) if value >= 0 => {
            value.to_string()
        }
        (EvaluationResult::UnsignedInteger(value), ValueType::Signed(_))
            if i64::try_from(value).is_ok() =>
        {
            value.to_string()
        }
        (EvaluationResult::Float(value), ValueType::Float(_)) if value.is_finite() => {
            format!("{value:?}")
        }
        _ => return Err(format!("C++ constant '{name}' has an unsupported value")),
    };
    Ok(value)
}

fn class(entity: Entity<'_>, name: &str) -> Result<Class, String> {
    let mut constructors = Vec::new();
    let mut methods = Vec::new();
    let mut destructor = false;
    for member in entity.get_children() {
        if member.get_accessibility() != Some(Accessibility::Public) {
            continue;
        }
        match member.get_kind() {
            EntityKind::Constructor => constructors.push(function(member, name)?),
            EntityKind::Destructor => destructor = true,
            EntityKind::Method if !member.is_virtual_method() => {
                methods.push(function(
                    member,
                    &format!("{name}::{}", member.get_name().unwrap_or_default()),
                )?);
            }
            _ => {}
        }
    }
    Ok(Class {
        name: name.into(),
        constructors,
        methods,
        destructor,
        location: location(entity)?,
    })
}

pub(super) fn function(entity: Entity<'_>, name: &str) -> Result<Function, String> {
    let origin = location(entity)?;
    let at_origin = |error: String| {
        format!(
            "{}:{}:{}: {error}",
            origin.path.display(),
            origin.line,
            origin.column
        )
    };
    let result = if entity.get_kind() == EntityKind::Constructor {
        ValueType::Void
    } else {
        value_type(
            entity
                .get_result_type()
                .ok_or_else(|| format!("C++ function '{name}' has no result type"))?,
        )
        .map_err(&at_origin)?
    };
    let arguments = entity.get_arguments().unwrap_or_default();
    let parameters =
        arguments
            .iter()
            .map(|argument| {
                value_type(argument.get_type().ok_or_else(|| {
                    format!("C++ function '{name}' has an unknown parameter type")
                })?)
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(&at_origin)?;
    let parameter_names = arguments
        .iter()
        .map(|argument| argument.get_name().unwrap_or_default())
        .collect();
    let may_throw = !matches!(
        entity.get_exception_specification(),
        Some(ExceptionSpecification::BasicNoexcept | ExceptionSpecification::DynamicNone)
    );
    Ok(Function {
        name: name.into(),
        result,
        parameters,
        parameter_names,
        static_method: entity.is_static_method(),
        const_method: entity.is_const_method(),
        may_throw,
        location: origin,
    })
}

pub(super) fn value_type(value: Type<'_>) -> Result<ValueType, String> {
    let canonical = value.get_canonical_type();
    let kind = canonical.get_kind();
    let bits = canonical
        .get_sizeof()
        .ok()
        .and_then(|size| u8::try_from(size * 8).ok());
    match kind {
        TypeKind::Void => Ok(ValueType::Void),
        TypeKind::Bool => Ok(ValueType::Bool),
        TypeKind::Float => Ok(ValueType::Float(32)),
        TypeKind::Double => Ok(ValueType::Float(64)),
        TypeKind::SChar | TypeKind::Short | TypeKind::Int | TypeKind::Long | TypeKind::LongLong => {
            bits.map(ValueType::Signed)
                .ok_or_else(|| format!("unknown C++ width for {}", value.get_display_name()))
        }
        TypeKind::UChar
        | TypeKind::UShort
        | TypeKind::UInt
        | TypeKind::ULong
        | TypeKind::ULongLong => bits
            .map(ValueType::Unsigned)
            .ok_or_else(|| format!("unknown C++ width for {}", value.get_display_name())),
        _ => Err(format!(
            "unsupported C++ type '{}'; first imports accept scalars only",
            value.get_display_name()
        )),
    }
}

pub(super) fn location(entity: Entity<'_>) -> Result<Location, String> {
    let origin = entity
        .get_location()
        .ok_or("C++ declaration has no source location")?
        .get_file_location();
    Ok(Location {
        path: origin
            .file
            .ok_or("C++ declaration has no source file")?
            .get_path(),
        line: origin.line,
        column: origin.column,
    })
}

use super::inspect::ClassProbe;
use super::{
    Class, Constant, Declaration, Field, Function, Location, MemberRequest, Overload, RecordUse,
    ValueType,
};
use crate::syntax::CppSignature;
use clang::{
    Accessibility, Availability, Entity, EntityKind, EvaluationResult, ExceptionSpecification,
    RefQualifier, TemplateArgument, Type, TypeKind,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn select<'tu>(
    root: Entity<'tu>,
    selection: &str,
    explicit: Option<(&ClassProbe<'_, '_>, &CppSignature)>,
    resolve_class: impl FnOnce(Entity<'tu>) -> Result<Class, String>,
) -> Result<Declaration, String> {
    let mut parents = vec![root];
    let segments = split_top_level(selection, "::")?;
    for (index, segment) in segments.iter().enumerate() {
        let (base, arguments) = template_id(segment)?;
        let matches = parents
            .into_iter()
            .flat_map(lookup_children)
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
            if let Some((probe, signature)) = explicit {
                let candidates = matches
                    .into_iter()
                    .filter(|entity| entity.get_kind() == EntityKind::FunctionDecl)
                    .collect::<Vec<_>>();
                return select_overload(probe, &candidates, selection, None, signature)
                    .map(|function| Declaration::Functions(vec![function]));
            }
            return selected(matches, selection, resolve_class);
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

pub(super) fn lookup_children(parent: Entity<'_>) -> Vec<Entity<'_>> {
    let mut children = parent.get_children();
    let mut index = 0;
    while index < children.len() {
        let child = children[index];
        if child.get_kind() == EntityKind::Namespace && child.is_inline_namespace() {
            children.extend(child.get_children());
        }
        index += 1;
    }
    children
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
    let contents = segment[start + 1..segment.len() - 1].trim();
    if contents.is_empty() {
        return Ok((&segment[..start], Some(Vec::new())));
    }
    let arguments = split_top_level(contents, ",")
        .map_err(|_| format!("invalid concrete C++ template selection '{segment}'"))?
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

fn selected<'tu>(
    matches: Vec<Entity<'tu>>,
    name: &str,
    resolve_class: impl FnOnce(Entity<'tu>) -> Result<Class, String>,
) -> Result<Declaration, String> {
    if let Some(class) = matches.iter().find_map(|entity| {
        if !matches!(
            entity.get_kind(),
            EntityKind::TypedefDecl | EntityKind::TypeAliasDecl
        ) {
            return None;
        }
        let declaration = entity.get_type()?.get_canonical_type().get_declaration()?;
        let class = declaration.get_definition().unwrap_or(declaration);
        (matches!(
            class.get_kind(),
            EntityKind::ClassDecl | EntityKind::StructDecl
        ) && matches.iter().all(|other| {
            other == entity || other.get_canonical_entity() == class.get_canonical_entity()
        }))
        .then_some(class)
    }) {
        return resolve_class(class).map(Declaration::Class);
    }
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
        return resolve_class(*classes[0]).map(Declaration::Class);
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
    let mut seen = BTreeSet::new();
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

pub(super) fn field(entity: Entity<'_>, name: &str) -> Result<Field, String> {
    if entity.get_accessibility() != Some(Accessibility::Public) {
        return Err(format!("C++ field '{name}' is not public"));
    }
    if entity.is_bit_field() {
        return Err(format!(
            "C++ field '{name}' is a bitfield; bitfields are unsupported"
        ));
    }
    let parent = entity
        .get_semantic_parent()
        .ok_or_else(|| format!("C++ field '{name}' has no class"))?;
    let ty = entity
        .get_type()
        .ok_or_else(|| format!("C++ field '{name}' has no type"))?;
    let readonly = ty.get_canonical_type().is_const_qualified();
    let value_ty =
        value_type(ty, entity).map_err(|error| format!("C++ field '{name}': {error}"))?;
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

pub(super) fn constant(entity: Entity<'_>, name: &str) -> Result<Constant, String> {
    if matches!(
        entity.get_accessibility(),
        Some(Accessibility::Private | Accessibility::Protected)
    ) {
        return Err(format!("C++ constant '{name}' is not public"));
    }
    let ty = entity
        .get_type()
        .ok_or_else(|| format!("C++ constant '{name}' has no supported type"))?;
    let ty = value_type(ty, entity)?;
    if ty == ValueType::Void {
        return Err(format!("C++ constant '{name}' cannot be void"));
    }
    let evaluated = if entity.get_kind() == EntityKind::EnumConstantDecl {
        let (signed, unsigned) = entity
            .get_enum_constant_value()
            .ok_or_else(|| format!("C++ enum constant '{name}' has no value"))?;
        if matches!(ty.enum_integer(), Some(ValueType::Unsigned(_))) {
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
    let integer = ty.enum_integer();
    let ty = integer.as_ref().unwrap_or(ty);
    let value = match (evaluated, ty) {
        (EvaluationResult::SignedInteger(value), ValueType::Bool) => (value != 0).to_string(),
        (EvaluationResult::UnsignedInteger(value), ValueType::Bool) => (value != 0).to_string(),
        (EvaluationResult::SignedInteger(value), ValueType::Signed(_) | ValueType::ISize) => {
            value.to_string()
        }
        (EvaluationResult::UnsignedInteger(value), ValueType::Unsigned(_) | ValueType::USize) => {
            value.to_string()
        }
        (EvaluationResult::SignedInteger(value), ValueType::Unsigned(_) | ValueType::USize)
            if value >= 0 =>
        {
            value.to_string()
        }
        (EvaluationResult::UnsignedInteger(value), ValueType::Signed(_) | ValueType::ISize)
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

#[derive(Clone, Copy)]
pub(super) enum ClassSelection<'a> {
    Bare,
    Explicit(&'a [MemberRequest]),
    Inferred {
        required: &'a [MemberRequest],
        short_calls: &'a [MemberRequest],
    },
}

pub(super) enum ClassMember {
    Function(Function),
    Field(Field),
    Constant(Constant),
}

pub(super) fn parameter_types(ty: Type<'_>) -> Vec<Type<'_>> {
    ty.get_canonical_type()
        .get_argument_types()
        .unwrap_or_default()
}

fn bracket_spans(tokens: &[clang::token::Token<'_>]) -> Vec<(u32, u32)> {
    let mut spans = Vec::new();
    let mut angle_stack = Vec::new();
    let mut square_stack = Vec::new();
    for token in tokens {
        let offset = token.get_location().get_expansion_location().offset;
        let end = token.get_range().get_end().get_expansion_location().offset;
        match token.get_spelling().as_str() {
            "<" => angle_stack.push(offset),
            ">" => {
                if let Some(start) = angle_stack.pop() {
                    spans.push((start, end));
                }
            }
            ">>" => {
                if let Some(start) = angle_stack.pop() {
                    spans.push((start, end));
                }
                if let Some(start) = angle_stack.pop() {
                    spans.push((start, end));
                }
            }
            "[" => square_stack.push(offset),
            "]" => {
                if let Some(start) = square_stack.pop() {
                    spans.push((start, end));
                }
            }
            _ => {}
        }
    }
    spans
}

fn has_default_argument(parameter: Entity<'_>) -> bool {
    if has_keyword(parameter, "=") {
        return true;
    }
    let Some(range) = parameter.get_range() else {
        return false;
    };
    let spans = bracket_spans(&range.tokenize());
    parameter.get_children().into_iter().any(|child| {
        if !child.is_expression() {
            return false;
        }
        let Some(loc) = child.get_location() else {
            return false;
        };
        let offset = loc.get_expansion_location().offset;
        !spans
            .iter()
            .any(|(start, end)| offset >= *start && offset <= *end)
    })
}

pub(super) fn min_arity(entity: Entity<'_>, redeclarations: &[Entity<'_>], arity: usize) -> usize {
    let canonical = entity.get_canonical_entity();
    let mut defaulted = vec![false; arity];
    for declaration in redeclarations
        .iter()
        .copied()
        .filter(|member| member.get_canonical_entity() == canonical)
        .chain([canonical])
        .chain(entity.get_definition())
    {
        for (flag, parameter) in defaulted
            .iter_mut()
            .zip(declaration.get_arguments().unwrap_or_default())
        {
            *flag |= has_default_argument(parameter);
        }
    }
    defaulted
        .iter()
        .rposition(|default| !default)
        .map_or(0, |i| i + 1)
}

pub(super) fn select_overload(
    probe: &ClassProbe<'_, '_>,
    declarations: &[Entity<'_>],
    name: &str,
    class: Option<&str>,
    signature: &CppSignature,
) -> Result<Function, String> {
    let params = probe.signature_types(signature)?;
    let arity = params.len();
    let mut seen = BTreeSet::new();
    let mut matches = declarations
        .iter()
        .copied()
        .filter(|entity| {
            matches!(
                entity.get_kind(),
                EntityKind::FunctionDecl
                    | EntityKind::Constructor
                    | EntityKind::Method
                    | EntityKind::ConversionFunction
            ) && entity.get_usr().is_none_or(|usr| seen.insert(usr))
                && (!signature.const_method
                    || (entity.is_const_method() && !entity.is_static_method()))
                && entity.get_type().and_then(|ty| ty.get_ref_qualifier())
                    != Some(RefQualifier::RValue)
        })
        .filter_map(|entity| {
            let types = parameter_types(entity.get_type()?);
            let canonical = types.iter().map(Type::get_display_name).collect::<Vec<_>>();
            (canonical.starts_with(&params)
                && (arity == canonical.len()
                    || arity >= min_arity(entity, declarations, canonical.len())))
            .then_some((entity, types, canonical))
        })
        .collect::<Vec<_>>();
    if !signature.const_method
        && matches
            .iter()
            .any(|(entity, _, _)| !entity.is_const_method())
    {
        matches.retain(|(entity, _, _)| !entity.is_const_method());
    }
    if matches.iter().any(|(entity, _, _)| !entity.is_variadic()) {
        matches.retain(|(entity, _, _)| !entity.is_variadic());
    }
    // A full signature identifies a declaration exactly. Its call can use a typed
    // pointer even when another declaration could be called using default arguments.
    if matches.iter().any(|(_, _, params)| params.len() == arity) {
        matches.retain(|(_, _, params)| params.len() == arity);
    }
    let (entity, types, canonical) = match matches.as_slice() {
        [] => return Err(format!("no C++ overload matches '{name}{signature}'")),
        [matched] => matched,
        _ => return Err(format!("C++ call '{name}{signature}' is ambiguous")),
    };
    let entity = *entity;
    if class.is_some() && !public(entity) {
        return Err(format!("C++ overload '{name}{signature}' must be public"));
    }
    let lvalue_ref =
        entity.get_type().and_then(|ty| ty.get_ref_qualifier()) == Some(RefQualifier::LValue);
    let mut function = function_prefix(entity, name, Some(&types[..arity]))?;
    let declaration = entity
        .get_usr()
        .ok_or("C++ overload has no declaration identity")?
        .0;
    function.overload = Some(Overload {
        declaration,
        canonical_params: canonical.clone(),
        return_type: entity.get_result_type().map_or_else(
            || "void".into(),
            |ty| ty.get_canonical_type().get_display_name(),
        ),
        lvalue_ref,
    });
    function.may_throw |= arity < canonical.len();
    probe.overload_call(
        &function,
        class,
        entity.get_kind() == EntityKind::Constructor,
    )?;
    Ok(function)
}

pub(super) fn class(
    probe: &ClassProbe<'_, '_>,
    entity: Entity<'_>,
    record: Entity<'_>,
    name: &str,
    selection: ClassSelection<'_>,
    mut inspect: impl FnMut(Entity<'_>, &str) -> Result<ClassMember, String>,
    mut resolve_overload: impl FnMut(&[Entity<'_>], &str, &CppSignature) -> Result<Function, String>,
) -> Result<Class, String> {
    let children = entity.get_children();
    let has_user_constructor = children.iter().any(|member| {
        member.get_kind() == EntityKind::Constructor
            || (member.get_kind() == EntityKind::FunctionTemplate
                && member.get_name() == entity.get_name())
    });
    let abstract_class = (clang_sys::clang_CXXRecord_isAbstract::is_loaded()
        && record.is_abstract_record())
        || children.iter().any(Entity::is_pure_virtual_method);
    let construction = if abstract_class {
        Construction::Abstract
    } else if has_user_constructor {
        Construction::Declared
    } else {
        Construction::ImplicitDefault
    };
    let implicit_default_ctor = matches!(selection, ClassSelection::Bare)
        && construction == Construction::ImplicitDefault
        && probe.default_constructor(name).is_ok();
    let destructor = children
        .iter()
        .copied()
        .find(|member| member.get_kind() == EntityKind::Destructor && usable(*member));
    let mut class = Class {
        name: name.into(),
        type_key: entity
            .get_type()
            .map_or_else(|| name.to_owned(), |ty| record_key(ty.get_canonical_type())),
        constructors: Vec::new(),
        methods: Vec::new(),
        fields: Vec::new(),
        constants: Vec::new(),
        unavailable_methods: BTreeMap::new(),
        lazy_members: BTreeSet::new(),
        implicit_default_ctor,
        owned: false,
        destructor: destructor.is_some(),
        destructor_location: destructor.and_then(|member| location(member).ok()),
        location: location(entity)?,
    };
    match selection {
        ClassSelection::Bare => {
            let mut methods = BTreeSet::new();
            for member in children
                .iter()
                .copied()
                .filter(|member| member.get_kind() == EntityKind::Method && usable_method(*member))
            {
                let member_name = member.get_name().unwrap_or_default();
                if member_name != "operator=" && !methods.insert(member_name.clone()) {
                    return Err(format!(
                        "C++ method '{name}::{member_name}' is unsupported or ambiguous"
                    ));
                }
            }
            for member in children.iter().copied() {
                if !abstract_class && is_constructor(member) && usable(member) {
                    if member.get_arguments().is_some_and(|args| args.is_empty()) {
                        probe.default_constructor(name)?;
                    }
                    add_member(&mut class, member, "new", None, &mut inspect)?;
                } else if member.get_kind() == EntityKind::Method {
                    let member_name = member.get_name().unwrap_or_default();
                    if member_name == "operator=" || !usable(member) {
                        continue;
                    }
                    if member_name.starts_with("operator")
                        && !crate::syntax::is_identifier(&member_name)
                    {
                        return Err(format!(
                            "C++ method '{name}::{member_name}' requires an explicit selection with an alias"
                        ));
                    }
                    add_member(&mut class, member, &member_name, None, &mut inspect)?;
                }
            }
        }
        ClassSelection::Explicit(requests) => {
            let mut seen = BTreeSet::new();
            for request in requests {
                select_member(
                    probe,
                    &mut class,
                    &children,
                    request,
                    construction,
                    true,
                    &mut inspect,
                    &mut resolve_overload,
                )
                .map_err(|error| format!("member '{}': {error}", request.display_name()))?;
                let function = if request.name == "new" {
                    class.constructors.last()
                } else {
                    class
                        .methods
                        .last()
                        .filter(|method| method.name == format!("{name}::{}", request.name))
                };
                if let Some(function) = function
                    && !seen.insert(function.selection_identity())
                {
                    return Err(format!(
                        "member '{}': duplicate C++ overload selection",
                        request.display_name()
                    ));
                }
            }
        }
        ClassSelection::Inferred {
            required,
            short_calls,
        } => {
            for request in required {
                select_member(
                    probe,
                    &mut class,
                    &children,
                    request,
                    construction,
                    false,
                    &mut inspect,
                    &mut resolve_overload,
                )?;
            }
            for request in short_calls {
                if let Err(error) = select_member(
                    probe,
                    &mut class,
                    &children,
                    request,
                    if abstract_class {
                        Construction::Abstract
                    } else {
                        Construction::Declared
                    },
                    false,
                    &mut inspect,
                    &mut resolve_overload,
                ) {
                    class
                        .unavailable_methods
                        .insert(request.name.clone(), error);
                } else {
                    class.lazy_members.insert(request.name.clone());
                }
            }
            for (field, _) in &mut class.fields {
                let setter = format!("set_{}", field.name);
                field.readonly |= has_usable_method(&children, &setter);
            }
        }
    }
    class.owned = !class.constructors.is_empty() || class.implicit_default_ctor;
    if class.owned {
        probe.destructor(name)?;
    }
    Ok(class)
}

fn add_member(
    class: &mut Class,
    member: Entity<'_>,
    name: &str,
    alias: Option<&str>,
    inspect: &mut impl FnMut(Entity<'_>, &str) -> Result<ClassMember, String>,
) -> Result<(), String> {
    let qualified = format!("{}::{name}", class.name);
    match inspect(member, &qualified)
        .map_err(|error| format!("C++ class member '{qualified}': {error}"))?
    {
        ClassMember::Function(mut function) => {
            function.zeo_alias = alias.map(str::to_owned);
            if member.get_kind() == EntityKind::Constructor {
                class.constructors.push(function);
            } else {
                class.methods.push(function);
            }
        }
        ClassMember::Field(field) => class.fields.push((field, alias.map(str::to_owned))),
        ClassMember::Constant(constant) => class.constants.push((
            MemberRequest {
                name: name.to_owned(),
                alias: alias.map(str::to_owned),
                signature: None,
            },
            constant,
        )),
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Construction {
    Abstract,
    ImplicitDefault,
    Declared,
}

#[expect(
    clippy::too_many_arguments,
    reason = "keeps explicit and inferred member dispatch unified"
)]
fn select_member(
    probe: &ClassProbe<'_, '_>,
    class: &mut Class,
    children: &[Entity<'_>],
    request: &MemberRequest,
    construction: Construction,
    allow_default_overload: bool,
    inspect: &mut impl FnMut(Entity<'_>, &str) -> Result<ClassMember, String>,
    resolve_overload: &mut impl FnMut(&[Entity<'_>], &str, &CppSignature) -> Result<Function, String>,
) -> Result<(), String> {
    let name = request.name.as_str();
    let qualified = format!("{}::{name}", class.name);
    if let Some((base, _)) = name.split_once('<')
        && base != "operator"
        && let Some(signature) = &request.signature
    {
        let candidates = children
            .iter()
            .copied()
            .filter(|child| {
                child.get_kind() == EntityKind::FunctionTemplate
                    && child.get_name().as_deref() == Some(base)
            })
            .collect::<Vec<_>>();
        let mut function = probe.callable_template_overload(
            &qualified,
            Some(&class.name),
            signature,
            &candidates,
        )?;
        function.zeo_alias.clone_from(&request.alias);
        class.methods.push(function);
        return Ok(());
    }
    if name == "new" && construction == Construction::Abstract {
        return Err(format!(
            "C++ class member '{qualified}' cannot construct an abstract class"
        ));
    }
    let allow_copy = name == "new" && request.signature.is_some();
    let mut candidates = children
        .iter()
        .copied()
        .filter(|member| {
            if name == "new" {
                if allow_copy {
                    member.get_kind() == EntityKind::Constructor && !member.is_move_constructor()
                } else {
                    is_constructor(*member)
                }
            } else {
                member.get_name().as_deref() == Some(name)
            }
        })
        .collect::<Vec<_>>();
    if name == "new"
        && construction == Construction::ImplicitDefault
        && request
            .signature
            .as_ref()
            .is_none_or(|sig| sig.params.is_empty())
    {
        probe.default_constructor(&class.name)?;
        class
            .constructors
            .push(default_constructor(class, request.alias.clone()));
        return Ok(());
    }
    if let Some(signature) = &request.signature {
        let mut function = resolve_overload(&candidates, &qualified, signature)?;
        function.zeo_alias.clone_from(&request.alias);
        if name == "new" {
            class.constructors.push(function);
        } else {
            class.methods.push(function);
        }
        return Ok(());
    }
    if candidates.is_empty() {
        return Err(format!(
            "C++ class member '{qualified}' was not found or is unsupported"
        ));
    }
    let overloaded = candidates.len() > 1;
    candidates.retain(|member| public(*member));
    if candidates.is_empty() {
        return Err(format!("C++ class member '{qualified}' is not public"));
    }
    candidates.retain(|member| !unavailable(*member));
    let overload_error = || format!("C++ class member '{qualified}' is overloaded");
    let zero_arguments =
        |member: Entity<'_>| member.get_arguments().is_some_and(|args| args.is_empty());
    let member = match candidates.as_slice() {
        [] => {
            return Err(format!(
                "C++ class member '{qualified}' is deleted or unavailable"
            ));
        }
        [member] => *member,
        _ if allow_default_overload && matches!(name, "new" | "operator()") => {
            let mut defaults = candidates.iter().copied().filter(|member| {
                if name == "new" {
                    member.is_default_constructor()
                } else {
                    zero_arguments(*member)
                }
            });
            let default = defaults.next().ok_or_else(&overload_error)?;
            if defaults.next().is_some() {
                return Err(overload_error());
            }
            if name == "new" {
                probe.default_constructor(&class.name)?;
                class
                    .constructors
                    .push(default_constructor(class, request.alias.clone()));
                return Ok(());
            }
            default
        }
        _ => return Err(overload_error()),
    };
    if name == "new" && zero_arguments(member) {
        probe.default_constructor(&class.name)?;
    }
    if name == "operator()" && allow_default_overload && overloaded && zero_arguments(member) {
        probe
            .default_call(&class.name, name, member.is_const_method())
            .map_err(|_| overload_error())?;
    }
    add_member(class, member, name, request.alias.as_deref(), inspect)
}

pub(super) fn default_constructor(class: &Class, zeo_alias: Option<String>) -> Function {
    Function {
        name: format!("{}::new", class.name),
        zeo_alias,
        result: ValueType::Void,
        parameters: Vec::new(),
        parameter_names: Vec::new(),
        static_method: false,
        const_method: false,
        may_throw: true,
        overload: None,
        usr: None,
        location: class.location.clone(),
    }
}

pub(super) fn public(member: Entity<'_>) -> bool {
    member.get_accessibility() == Some(Accessibility::Public)
}

fn usable(member: Entity<'_>) -> bool {
    public(member) && !unavailable(member)
}

pub(super) fn has_usable_method(children: &[Entity<'_>], name: &str) -> bool {
    children
        .iter()
        .any(|member| member.get_name().as_deref() == Some(name) && usable_method(*member))
}

fn usable_method(member: Entity<'_>) -> bool {
    matches!(
        member.get_kind(),
        EntityKind::Method | EntityKind::FunctionTemplate
    ) && usable(member)
}

fn is_constructor(member: Entity<'_>) -> bool {
    member.get_kind() == EntityKind::Constructor
        && !member.is_copy_constructor()
        && !member.is_move_constructor()
}

pub(super) fn has_keyword(entity: Entity<'_>, keyword: &str) -> bool {
    entity.get_range().is_some_and(|range| {
        range
            .tokenize()
            .iter()
            .any(|token| token.get_spelling() == keyword)
    })
}

pub(super) fn unavailable(entity: Entity<'_>) -> bool {
    if matches!(
        entity.get_availability(),
        Availability::Unavailable | Availability::Inaccessible
    ) {
        return true;
    }
    // Older libclang versions do not report deleted functions as unavailable.
    entity.get_range().is_some_and(|range| {
        let tokens = range.tokenize();
        tokens
            .windows(2)
            .any(|pair| pair[0].get_spelling() == "=" && pair[1].get_spelling() == "delete")
    })
}

pub(super) fn direct_member(entity: Entity<'_>, name: &str) -> Result<ClassMember, String> {
    match entity.get_kind() {
        EntityKind::Constructor | EntityKind::Method | EntityKind::ConversionFunction => {
            function(entity, name).map(ClassMember::Function)
        }
        EntityKind::FieldDecl => field(entity, name).map(ClassMember::Field),
        EntityKind::VarDecl if has_keyword(entity, "constexpr") => {
            constant(entity, name).map(ClassMember::Constant)
        }
        _ => Err(
            "only supported public methods, fields, and static constexpr constants can be selected"
                .into(),
        ),
    }
}

pub(super) fn function(entity: Entity<'_>, name: &str) -> Result<Function, String> {
    function_prefix(entity, name, None)
}

pub(super) fn function_prefix(
    entity: Entity<'_>,
    name: &str,
    prefix: Option<&[Type<'_>]>,
) -> Result<Function, String> {
    if unavailable(entity) {
        return Err(format!("C++ function '{name}' is deleted or unavailable"));
    }
    function_signature(entity, name, prefix)
}

pub(super) fn function_signature(
    entity: Entity<'_>,
    name: &str,
    prefix: Option<&[Type<'_>]>,
) -> Result<Function, String> {
    if entity.is_variadic() {
        return Err(format!("C++ variadic function '{name}' is unsupported"));
    }
    if entity.get_type().and_then(|ty| ty.get_ref_qualifier()) == Some(RefQualifier::RValue) {
        return Err(format!(
            "C++ rvalue-qualified method '{name}' is unsupported"
        ));
    }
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
            entity,
        )
        .map_err(&at_origin)?
    };
    let arguments = entity.get_arguments().unwrap_or_default();
    let parameters = if let Some(types) = prefix {
        types
            .iter()
            .copied()
            .enumerate()
            .map(|(index, canonical)| {
                // Overload identity uses canonical types. The binding retains
                // pointer-sized typedefs from the selected declaration.
                arguments
                    .get(index)
                    .and_then(|argument| pointer_sized_type(argument.get_type()?, *argument))
                    .map_or_else(|| value_type(canonical, entity), Ok)
            })
            .collect::<Result<Vec<_>, _>>()
    } else {
        arguments
            .iter()
            .map(|argument| {
                value_type(
                    argument.get_type().ok_or_else(|| {
                        format!("C++ function '{name}' has an unknown parameter type")
                    })?,
                    *argument,
                )
            })
            .collect::<Result<Vec<_>, _>>()
    }
    .map_err(&at_origin)?;
    let parameter_names = arguments
        .iter()
        .take(parameters.len())
        .map(|argument| argument.get_name().unwrap_or_default())
        .collect();
    let may_throw = !matches!(
        entity.get_exception_specification(),
        Some(ExceptionSpecification::BasicNoexcept | ExceptionSpecification::DynamicNone)
    );
    Ok(Function {
        name: name.into(),
        zeo_alias: None,
        result,
        parameters,
        parameter_names,
        static_method: entity.is_static_method(),
        const_method: entity.is_const_method(),
        may_throw,
        overload: None,
        usr: entity.get_usr().map(|usr| usr.0),
        location: origin,
    })
}

pub(super) fn pointer_sized_type<'tu>(value: Type<'tu>, origin: Entity<'tu>) -> Option<ValueType> {
    use crate::interop::PointerSizedInteger;
    Some(
        match crate::interop::pointer_sized_typedef(value, Some(origin))? {
            PointerSizedInteger::Signed => ValueType::ISize,
            PointerSizedInteger::Unsigned => ValueType::USize,
        },
    )
}

pub(super) fn value_type<'tu>(value: Type<'tu>, origin: Entity<'tu>) -> Result<ValueType, String> {
    if let Some(ty) = pointer_sized_type(value, origin) {
        return Ok(ty);
    }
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
        TypeKind::CharS
        | TypeKind::SChar
        | TypeKind::Short
        | TypeKind::Int
        | TypeKind::Long
        | TypeKind::LongLong => bits
            .map(ValueType::Signed)
            .ok_or_else(|| format!("unknown C++ width for {}", value.get_display_name())),
        TypeKind::CharU
        | TypeKind::UChar
        | TypeKind::UShort
        | TypeKind::UInt
        | TypeKind::ULong
        | TypeKind::ULongLong => bits
            .map(ValueType::Unsigned)
            .ok_or_else(|| format!("unknown C++ width for {}", value.get_display_name())),
        TypeKind::Enum => {
            let underlying = canonical
                .get_declaration()
                .and_then(|entity| entity.get_enum_underlying_type())
                .ok_or_else(|| unsupported_type(value))?;
            let (underlying_signed, underlying_bits) =
                match value_type(underlying.get_canonical_type(), origin)? {
                    ValueType::Signed(bits) => (true, bits),
                    ValueType::Unsigned(bits) => (false, bits),
                    ValueType::Bool => (false, 8),
                    _ => return Err(unsupported_type(value)),
                };
            Ok(ValueType::Enum {
                cpp_type: canonical.get_display_name(),
                underlying_signed,
                underlying_bits,
            })
        }
        TypeKind::Record => record_type(canonical, RecordUse::Value),
        TypeKind::Pointer | TypeKind::LValueReference => {
            let pointee = canonical
                .get_pointee_type()
                .ok_or_else(|| unsupported_type(value))?;
            if !object_pointee(pointee) {
                return Err(unsupported_type(value));
            }
            let is_ref = kind == TypeKind::LValueReference;
            let is_const = pointee.is_const_qualified();
            if is_ref && pointee.get_kind() == TypeKind::Record {
                return record_type(
                    pointee,
                    if is_const {
                        RecordUse::ConstRef
                    } else {
                        RecordUse::MutRef
                    },
                );
            }
            Ok(ValueType::Pointer {
                cpp_type: if is_ref { pointee } else { canonical }.get_display_name(),
                is_ref,
                is_const,
            })
        }
        _ => Err(unsupported_type(value)),
    }
}

fn unsupported_type(value: Type<'_>) -> String {
    format!("unsupported C++ type '{}'", value.get_display_name())
}

fn object_pointee(pointee: Type<'_>) -> bool {
    !pointee.is_volatile_qualified()
        && match pointee.get_kind() {
            TypeKind::FunctionPrototype
            | TypeKind::FunctionNoPrototype
            | TypeKind::MemberPointer
            | TypeKind::ConstantArray
            | TypeKind::IncompleteArray => false,
            TypeKind::Pointer => pointee.get_pointee_type().is_some_and(object_pointee),
            _ => true,
        }
}

fn record_type(ty: Type<'_>, use_kind: RecordUse) -> Result<ValueType, String> {
    if ty.is_volatile_qualified() {
        return Err(unsupported_type(ty));
    }
    let spelling = ty.get_display_name();
    let cpp_type = spelling.strip_prefix("const ").unwrap_or(&spelling);
    if is_std_byte_string(ty, "basic_string", true) {
        return Ok(ValueType::String(use_kind));
    }
    if use_kind != RecordUse::MutRef && is_std_byte_string(ty, "basic_string_view", false) {
        return Ok(ValueType::StringView {
            by_const_ref: use_kind == RecordUse::ConstRef,
        });
    }
    Ok(ValueType::Record {
        cpp_type: cpp_type.to_owned(),
        key: record_key(ty),
        use_kind,
    })
}

pub(super) fn record_key(ty: Type<'_>) -> String {
    ty.get_declaration()
        .and_then(|declaration| declaration.get_usr())
        .map_or_else(
            || {
                let spelling = ty.get_display_name();
                spelling
                    .strip_prefix("const ")
                    .unwrap_or(&spelling)
                    .to_owned()
            },
            |usr| usr.0,
        )
}

fn is_std_byte_string(ty: Type<'_>, name: &str, owning: bool) -> bool {
    let Some(declaration) = ty.get_declaration() else {
        return false;
    };
    if declaration.get_name().as_deref() != Some(name) {
        return false;
    }
    let mut parent = declaration.get_semantic_parent();
    while let Some(namespace) = parent {
        if namespace.get_kind() != EntityKind::Namespace {
            return false;
        }
        if namespace.get_name().as_deref() == Some("std") {
            break;
        }
        if !clang_sys::clang_Cursor_isInlineNamespace::is_loaded()
            || !namespace.is_inline_namespace()
        {
            return false;
        }
        parent = namespace.get_semantic_parent();
    }
    let spelling = ty.get_display_name();
    parent.is_some()
        && spelling.trim_start_matches("const ").starts_with("std::")
        && ty.get_template_argument_types().is_some_and(|args| {
            matches!(
                args.first().copied().flatten().map(|arg| arg.get_kind()),
                Some(TypeKind::CharS | TypeKind::CharU)
            ) && args.get(1).copied().flatten().is_none_or(|arg| {
                let spelling = arg.get_display_name();
                spelling.starts_with("std::") && spelling.ends_with("::char_traits<char>")
            }) && (!owning
                || args.get(2).copied().flatten().is_none_or(|arg| {
                    let spelling = arg.get_display_name();
                    spelling.starts_with("std::") && spelling.ends_with("::allocator<char>")
                }))
        })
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
